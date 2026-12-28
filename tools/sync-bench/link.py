#!/usr/bin/env python3
"""A slow, lossy link between two network namespaces, at IP level (needs root, Linux).

netem is not in every kernel (WSL2's has none), so two TUN devices are joined here:
real kernel TCP and real ssh on both ends, with packets delayed, dropped and paced
in between. Each direction has its own rate, delay, loss and drop-tail queue.

  link.py --a NS_A --b NS_B --rate 100000 --rtt 190 --loss 0.01 [--queue 65536] [--stats FILE]

SIGUSR1 cuts the link (every packet is dropped), SIGUSR2 brings it back.
"""
import argparse, ctypes, fcntl, heapq, json, os, random, select, signal, struct, subprocess, time

TUNSETIFF, IFF_TUN, IFF_NO_PI, CLONE_NEWNET = 0x400454CA, 1, 0x1000, 0x40000000
libc = ctypes.CDLL("libc.so.6", use_errno=True)


def tun_in(ns, name, addr, peer, mtu):
    home = os.open("/proc/self/ns/net", os.O_RDONLY)
    there = os.open("/var/run/netns/" + ns, os.O_RDONLY)
    if libc.setns(there, CLONE_NEWNET):
        raise OSError(ctypes.get_errno(), "setns")
    fd = os.open("/dev/net/tun", os.O_RDWR | os.O_NONBLOCK)
    fcntl.ioctl(fd, TUNSETIFF, struct.pack("16sH", name.encode(), IFF_TUN | IFF_NO_PI))
    for cmd in (["ip", "addr", "add", addr, "peer", peer, "dev", name],
                ["ip", "link", "set", name, "mtu", str(mtu), "up"], ["ip", "link", "set", "lo", "up"]):
        subprocess.check_call(cmd)
    libc.setns(home, CLONE_NEWNET)
    return fd


class Way:
    """One direction: a drop-tail queue drained at `rate`, then `delay`."""

    def __init__(self, args, rng):
        self.rate, self.delay, self.loss, self.limit = args.rate, args.rtt / 2000.0, args.loss, args.queue
        self.rng, self.free_at, self.flying, self.n = rng, 0.0, [], 0
        self.bytes = self.packets = self.lost = self.overflow = 0

    def put(self, now, packet, up):
        waiting = max(0.0, self.free_at - now) * self.rate
        if not up or self.rng.random() < self.loss:
            self.lost += 1
        elif waiting + len(packet) > self.limit:
            self.overflow += 1
        else:
            self.free_at = max(now, self.free_at) + len(packet) / self.rate
            self.n += 1
            heapq.heappush(self.flying, (self.free_at + self.delay, self.n, packet))
            self.bytes += len(packet)
            self.packets += 1

    def due(self, now, fd):
        while self.flying and self.flying[0][0] <= now:
            try:
                os.write(fd, heapq.heappop(self.flying)[2])
            except OSError:
                pass

    def stats(self):
        return {"bytes": self.bytes, "packets": self.packets, "lost": self.lost, "overflow": self.overflow}


def main():
    p = argparse.ArgumentParser()
    p.add_argument("--a", required=True); p.add_argument("--b", required=True)
    p.add_argument("--rate", type=float, default=100_000, help="bytes a second, each way")
    p.add_argument("--rtt", type=float, default=190, help="ms")
    p.add_argument("--loss", type=float, default=0.01)
    p.add_argument("--queue", type=int, default=65536, help="bytes waiting at the narrow end")
    p.add_argument("--mtu", type=int, default=1400)
    p.add_argument("--seed", type=int, default=1)
    p.add_argument("--stats")
    args = p.parse_args()
    a = tun_in(args.a, "slow0", "10.77.0.1", "10.77.0.2", args.mtu)
    b = tun_in(args.b, "slow0", "10.77.0.2", "10.77.0.1", args.mtu)
    rng = random.Random(args.seed)
    ways = {a: (Way(args, rng), b), b: (Way(args, rng), a)}
    state = {"up": True, "run": True}
    signal.signal(signal.SIGUSR1, lambda *_: state.update(up=False))
    signal.signal(signal.SIGUSR2, lambda *_: state.update(up=True))
    signal.signal(signal.SIGTERM, lambda *_: state.update(run=False))
    print("link up", flush=True)
    wrote = 0.0
    while state["run"]:
        now = time.monotonic()
        nexts = [w.flying[0][0] for w, _ in ways.values() if w.flying]
        wait = min([max(0.0, t - now) for t in nexts] + [0.2])
        ready, _, _ = select.select([a, b], [], [], wait)
        now = time.monotonic()
        for fd in ready:
            for _ in range(64):
                try:
                    packet = os.read(fd, 65536)
                except BlockingIOError:
                    break
                ways[fd][0].put(now, packet, state["up"])
        for way, out in ways.values():
            way.due(now, out)
        if args.stats and now - wrote > 0.25:
            wrote = now
            tmp = args.stats + ".tmp"
            with open(tmp, "w") as f:
                json.dump({"t": time.time(), "up": state["up"], "a_to_b": ways[a][0].stats(), "b_to_a": ways[b][0].stats()}, f)
            os.replace(tmp, args.stats)


if __name__ == "__main__":
    main()
