"""One deck-server and one Deck on a slow link, for bench.py and faults.py.

Everything is `tools/sync-bench`'s: its link, its hosts, its client; here is what
`run.sh` does there, for several of them beside each other and with a look at each
process. Everything a `Stack` starts it stops; what a killed run left behind
is cleaned by the next one (`Machine`). Linux and root.
"""
import contextlib
import ctypes
import fcntl
import json
import os
import queue
import resource
import shutil
import signal
import socket as sockets
import subprocess
import sys
import threading
import time
import types

HERE = os.path.dirname(os.path.abspath(__file__))
SYNC = os.path.join(os.path.dirname(HERE), "sync-bench")
sys.path.insert(0, SYNC)
sys.dont_write_bytecode = True
import hosts  # noqa: E402
import link  # noqa: E402

PREFIX = "deck-hb"
LOCK = "/run/deck-health-bench.lock"
CGROUPS = "/sys/fs/cgroup"
ZRAM = "/sys/block/zram0"
SMALL, BIG = "00000000-0000-4000-8000-000000000001", "00000000-0000-4000-8000-000000000002"
libc = ctypes.CDLL("libc.so.6", use_errno=True)


def dies_with_us():
    """In a new child: SIGKILL when whoever started it is gone, however that came."""
    libc.prctl(1, signal.SIGKILL)


def text(path, otherwise=""):
    try:
        with open(path) as f:
            return f.read()
    except OSError:
        return otherwise


def put(path, value):
    with open(path, "w") as f:
        f.write(str(value))


def program(path, lines):
    """Written by a child: were it open for writing here, a process that another thread starts just then would
    have it open, too, and nobody could run it (ETXTBSY)."""
    subprocess.run(["sh", "-c", 'cat >"$0" && chmod 755 "$0"', path], input=lines, text=True, check=True)


COPYING = threading.Lock()


def one_copy(server, work):
    """The server's program, once for all stacks (a debug build has hundreds of MB): a build may replace it meanwhile."""
    own = os.path.join(work, f"deck-server-{os.stat(server).st_mtime_ns}")
    with COPYING:
        if not os.path.exists(own):
            free = shutil.disk_usage(work).free
            if free < os.path.getsize(server) + (1 << 30):
                raise RuntimeError(f"only {free >> 20} MiB are free in {work}")
            subprocess.run(["cp", server, own], check=True)
    return own


def wait(what, seconds, why, every=0.05):
    until = time.monotonic() + seconds
    while time.monotonic() < until:
        got = what()
        if got:
            return got
        time.sleep(every)
    raise RuntimeError(why)


# ---- what a run leaves behind ----------------------------------------------------------


def kill_all_in(pids_of):
    """Kills until there is nobody: a process may start another one meanwhile."""
    for _ in range(100):
        pids = [int(p) for p in pids_of()]
        if not pids:
            return
        for pid in pids:
            with contextlib.suppress(ProcessLookupError):
                os.kill(pid, signal.SIGKILL)
        time.sleep(0.05)
    raise RuntimeError(f"still alive: {pids}")


def drop_namespace(name):
    kill_all_in(lambda: subprocess.run(["ip", "netns", "pids", name], capture_output=True, text=True).stdout.split())
    subprocess.run(["ip", "netns", "del", name], capture_output=True)


def drop_cgroup(path):
    if os.path.isdir(path):
        kill_all_in(lambda: text(path + "/cgroup.procs").split())
        wait(lambda: not text(path + "/cgroup.procs").split(), 5, path + " is in use")
        os.rmdir(path)


def our_swap():
    """The swap of `faults.py`: zram0, and only when this file says that it is ours."""
    return os.path.join("/run", PREFIX + "-swap")


def drop_swap():
    if os.path.exists(our_swap()):
        subprocess.run(["swapoff", "/dev/zram0"], capture_output=True)
        put(ZRAM + "/reset", 1)
        os.unlink(our_swap())


def clean():
    for line in subprocess.run(["ip", "netns", "list"], capture_output=True, text=True).stdout.splitlines():
        if line.startswith(PREFIX + "-"):
            drop_namespace(line.split()[0])
    for kind in ("memory", "blkio"):
        for name in os.listdir(f"{CGROUPS}/{kind}") if os.path.isdir(f"{CGROUPS}/{kind}") else ():
            if name.startswith(PREFIX):
                drop_cgroup(f"{CGROUPS}/{kind}/{name}")
    drop_swap()


@contextlib.contextmanager
def machine():
    """This computer for one run: nobody else's, clean before and after."""
    lacks = [p for p in ("ip", "ssh", "ssh-keygen", "/usr/sbin/sshd") if not shutil.which(p)]
    if os.geteuid() != 0 or lacks or not os.path.exists("/dev/net/tun"):
        raise SystemExit(f"needs root, /dev/net/tun and {' '.join(lacks) or 'nothing else'} (iproute2, openssh-server)")
    with open(LOCK, "w") as held:
        try:
            fcntl.flock(held, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            raise SystemExit("another health-bench runs on this machine")

        def ends(number, _):
            raise SystemExit(128 + number)

        for number in (signal.SIGTERM, signal.SIGHUP):
            signal.signal(number, ends)
        _, hard = resource.getrlimit(resource.RLIMIT_NOFILE)
        resource.setrlimit(resource.RLIMIT_NOFILE, (hard, hard))
        os.makedirs("/run/sshd", exist_ok=True)
        clean()
        try:
            yield
        finally:
            clean()


# ---- a look at processes ---------------------------------------------------------------


def cpu_s(pid):
    """CPU of a process with its ended threads, to a nanosecond (`/proc` has ticks of 10 ms)."""
    try:
        return time.clock_gettime((~pid << 3) | 2)
    except OSError:
        return None


def rss_kib(pid):
    for line in text(f"/proc/{pid}/status").splitlines():
        if line.startswith("VmRSS"):
            return int(line.split()[1])
    return None


def write_bytes(pid):
    for line in text(f"/proc/{pid}/io").splitlines():
        if line.startswith("write_bytes"):
            return int(line.split()[1])
    return None


class Files:
    """Bytes written under a folder, by its files: what grew, and whole files that are new or were written again."""

    def __init__(self, folder):
        self.folder, self.seen, self.written, self.steps = folder, {}, 0, []
        self.look()
        self.written = 0
        self.steps.clear()

    def look(self):
        new, now = 0, {}
        for root, _, names in os.walk(self.folder):
            for name in names:
                path = os.path.join(root, name)
                try:
                    s = os.stat(path)
                except FileNotFoundError:
                    continue
                # (Renamed: the same file.)
                now[s.st_ino] = (s.st_size, s.st_mtime_ns)
                size, at = self.seen.get(s.st_ino, (0, None))
                if at != s.st_mtime_ns:
                    new += s.st_size - size if s.st_size > size else s.st_size
        self.seen = now
        if new:
            self.written += new
            self.steps.append((time.time(), new))
        return self.written


class Sampler(threading.Thread):
    """Once a second: memory, the link's bytes and the files of a stack."""

    def __init__(self, stack):
        super().__init__(daemon=True)
        self.stack, self.over, self.rows = stack, threading.Event(), []
        self.files = Files(stack.health_dir)

    def run(self):
        while not self.over.wait(1):
            s = self.stack
            bridges = s.bridges()
            self.rows.append({
                "t": time.time(), "rss_kib": rss_kib(s.server_pid), "bridges_kib": sum(rss_kib(p) or 0 for p in bridges),
                "link": link_bytes(s.link_stats()), "disk": self.files.look(),
            })

    def end(self):
        self.over.set()
        self.join()
        self.files.look()
        return self.rows


def link_bytes(stats):
    return [stats.get(way, {}).get("bytes", 0) for way in ("a_to_b", "b_to_a")]


# ---- a server and a Deck ---------------------------------------------------------------


def build_of(server):
    """The build id hosts have to have: another one is asked to replace itself."""
    said = subprocess.run([server, "--version"], capture_output=True, text=True, env={"PATH": "/usr/bin:/bin", "HOME": "/nonexistent"}).stdout
    return said.splitlines()[0].split()[2]


class Stack:
    """`health`: what stands in the server's `health.json`."""

    def __init__(self, slot, work, server, client, agents=0, rate=0.0, health=None, link_at=None, env=None, fake=False):
        self.dir = os.path.join(work, str(slot))
        self.server_bin, self.client_bin = server, client
        self.agents, self.rate, self.health, self.env, self.fake = agents, rate, health, env or {}, fake
        self.at = {"rate": 100_000, "rtt": 190, "loss": 0.01, "queue": 65536, "seed": 1, **(link_at or {})}
        self.ns = {end: f"{PREFIX}-{slot}-{end}" for end in ("client", "server")}
        self.cgroup = f"{CGROUPS}/blkio/{PREFIX}-{slot}"
        self.procs = {}
        self.lines = queue.Queue()
        self.kept = []

    # ---- processes

    def spawn(self, name, argv, ns=None, env=None, **how):
        if ns:
            argv = ["ip", "netns", "exec", self.ns[ns], *argv]
        self.procs[name] = subprocess.Popen(argv, env=env, preexec_fn=dies_with_us, **how)
        return self.procs[name]

    def log(self, name):
        return open(f"{self.dir}/{name}.log", "ab")

    def end(self, name, seconds=15):
        """An orderly end, then the other one."""
        p = self.procs.pop(name, None)
        if p is None:
            return
        if p.poll() is None:
            p.terminate()
            try:
                p.wait(seconds)
            except subprocess.TimeoutExpired:
                p.kill()
        p.wait()

    def __enter__(self):
        try:
            self.start()
        except BaseException:
            self.stop()
            raise
        return self

    def __exit__(self, *_):
        self.stop()

    def start(self):
        d = self.dir
        shutil.rmtree(d, ignore_errors=True)
        for folder in ("bin", "home", "config", "state", "copy"):
            os.makedirs(f"{d}/{folder}")
        program(f"{d}/bin/claude", "#!/bin/sh\nexec sleep infinity\n")
        program(f"{d}/bin/ssh", f'#!/bin/sh\nexec /usr/bin/ssh -F "{d}/ssh.conf" "$@"\n')
        os.link(one_copy(self.server_bin, os.path.dirname(d)), f"{d}/bin/deck-server")
        self.clean_env = {"HOME": f"{d}/home", "PATH": f"{d}/bin:/usr/sbin:/usr/bin:/sbin:/bin", "LANG": "C.UTF-8",
                          "XDG_CONFIG_HOME": f"{d}/config", "XDG_STATE_HOME": f"{d}/state", **self.env}
        said = subprocess.run([f"{d}/bin/deck-server", "--version"], env=self.clean_env, capture_output=True, text=True, check=True).stdout
        self.build = said.splitlines()[0].split()[2]
        self.socket = next(line[12:] for line in said.splitlines() if line.startswith("api socket: "))
        folder = os.path.dirname(self.socket)
        self.health_dir = folder + "/health"
        os.makedirs(folder, exist_ok=True)
        if self.health is not None:
            put(folder + "/health.json", json.dumps(self.health))
        for size, session in ((1, SMALL), (6_000_000, BIG)):
            hosts.transcripts(f"{d}/home/.claude", [types.SimpleNamespace(session=session)], size)

        for ns in self.ns.values():
            subprocess.run(["ip", "netns", "add", ns], check=True)
        at = self.at
        self.spawn("link", [sys.executable, "-B", f"{SYNC}/link.py", "--a", self.ns["client"], "--b", self.ns["server"], "--rate", str(at["rate"]),
                            "--rtt", str(at["rtt"]), "--loss", str(at["loss"]), "--queue", str(at["queue"]), "--seed", str(at["seed"]),
                            "--stats", f"{d}/link.json", "--control", f"{d}/control.json"], stdout=self.log("link"), stderr=self.log("link"))
        wait(self.link_stats, 10, "no link: " + text(f"{d}/link.log"))
        self.start_server()
        self.start_hosts("hosts", self.agents, self.rate)
        self.start_sshd()

    def start_server(self):
        with contextlib.suppress(FileNotFoundError):
            os.unlink(self.socket)
        self.server_from = time.time()
        p = self.spawn("server", [f"{self.dir}/bin/deck-server", "--foreground"], "server", self.clean_env, cwd=self.dir,
                       stdin=subprocess.DEVNULL, stdout=self.log("server"), stderr=self.log("server"))
        # (`ip netns exec` becomes it: the pid is the server's own.)
        self.server_pid = p.pid
        wait(lambda: self.answers(self.socket), 20, f"no server: see {self.dir}/server.log")
        self.reach = self.socket
        if self.fake:
            self.reach = f"{self.dir}/fake.sock"
            self.spawn("fake", [sys.executable, "-B", f"{HERE}/fake.py", self.reach, self.socket], "server", stdout=self.log("fake"), stderr=self.log("fake"))
            wait(lambda: self.answers(self.reach), 10, f"no fake: see {self.dir}/fake.log")

    def answers(self, path):
        try:
            return "result" in self.ask("ping", {}, path, 2)
        except (OSError, ValueError):
            return False

    def start_hosts(self, name, agents, rate=0.0, *more):
        out, err = f"{self.dir}/{name}.out", self.log(name)
        with open(out, "w") as f:
            self.spawn(name, [sys.executable, "-B", f"{SYNC}/hosts.py", "--socket", self.socket, "--state", f"{self.dir}/{name}.json",
                              "--log", f"{self.dir}/{name}.facts", "--build", self.build, "--agents", str(agents),
                              *(["--rate", str(rate)] if rate and agents else []), *more], env=self.clean_env, stdout=f, stderr=err)
        wait(lambda: text(out).startswith("ready"), 120, f"the hosts did not link: see {self.dir}/{name}.log")

    def start_sshd(self):
        d = self.dir
        for key in ("key", "hostkey"):
            subprocess.run(["ssh-keygen", "-q", "-t", "ed25519", "-N", "", "-f", f"{d}/{key}"], check=True)
        shutil.copy(f"{d}/key.pub", f"{d}/authorized")
        os.chmod(f"{d}/authorized", 0o600)
        put(f"{d}/sshd.conf", f"""Port 2222
ListenAddress {link.B}
HostKey {d}/hostkey
AuthorizedKeysFile {d}/authorized
StrictModes no
UsePAM no
PermitRootLogin prohibit-password
PidFile none
SetEnv PATH={d}/bin:/usr/bin:/bin XDG_CONFIG_HOME={d}/config XDG_STATE_HOME={d}/state
""")
        put(f"{d}/ssh.conf", f"Host {link.B}\n  Port 2222\n  User root\n  IdentityFile {d}/key\n  UserKnownHostsFile {d}/known_hosts\n")
        self.spawn("sshd", ["/usr/sbin/sshd", "-D", "-e", "-f", f"{d}/sshd.conf"], "server", stderr=self.log("sshd"))
        listens = lambda: "Server listening" in text(f"{d}/sshd.log")
        wait(listens, 10, f"no sshd: see {d}/sshd.log")

    def start_client(self, mode, seconds, **conf):
        """`conf`: `Conf` of `sync-bench/client/src/after/monitor.rs`."""
        conf = {"mode": mode, "probe_ms": 250, "ping_ms": 500, "small": SMALL, "big": BIG, **conf}
        env = {**self.clean_env, "HEALTH": json.dumps(conf), "COPY_DIR": f"{self.dir}/copy", "LINK_STATS": f"{self.dir}/link.json"}
        self.lines = queue.Queue()
        self.kept = []
        p = self.spawn("client", [self.client_bin, "health", f"root@{link.B}:{self.reach}", f"{self.dir}/hosts.json", str(seconds)], "client",
                       env, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=self.log("client"), text=True)

        def reads(lines, kept):
            for line in p.stdout:
                try:
                    said = json.loads(line)
                except ValueError:
                    continue
                kept.append(said)
                lines.put(said)
            lines.put(None)

        threading.Thread(target=reads, args=(self.lines, self.kept), daemon=True).start()

    def hears(self, what, seconds):
        """The client's next line of that kind; `report` is its last one."""
        until = time.monotonic() + seconds
        while True:
            try:
                said = self.lines.get(timeout=max(0.01, until - time.monotonic()))
            except queue.Empty:
                raise RuntimeError(f"the client did not say `{what}` in {seconds} s: see {self.dir}/client.log")
            if said is None:
                raise RuntimeError(f"the client ended before `{what}`: {text(self.dir + '/client.log')[-600:]}")
            if said.get("at") == what or (what == "report" and "health_mode" in said):
                return said

    def end_client(self):
        """Ends it early; its report."""
        p = self.procs["client"]
        p.stdin.write("end\n")
        p.stdin.flush()
        report = self.hears("report", 60)
        self.end("client", 20)
        return report

    def stop(self):
        for name in ("client", *[n for n in self.procs if n.startswith("hosts")], "sshd", "fake", "server", "link"):
            self.end(name)
        for name in list(self.procs):
            self.end(name)
        for ns in self.ns.values():
            drop_namespace(ns)
        if os.path.isdir(self.cgroup):
            drop_cgroup(self.cgroup)

    # ---- what it has

    def link_stats(self):
        try:
            return json.loads(text(f"{self.dir}/link.json"))
        except ValueError:
            return {}

    def link_to(self, **to):
        """Other figures of the link from now on: `rate`, `rtt`, `loss`, `strays_a` (Deck's end), `strays_b` (the server's)."""
        self.now_at = {**getattr(self, "now_at", {}), **to}
        put(f"{self.dir}/control.tmp", json.dumps(self.now_at))
        os.replace(f"{self.dir}/control.tmp", f"{self.dir}/control.json")

    def cut(self, is_cut):
        self.procs["link"].send_signal(signal.SIGUSR1 if is_cut else signal.SIGUSR2)

    def bridges(self):
        """The bridges of this Deck: what sshd started and is deck-server."""
        pids = subprocess.run(["ip", "netns", "pids", self.ns["server"]], capture_output=True, text=True).stdout.split()
        return [int(p) for p in pids if int(p) != self.server_pid and text(f"/proc/{p}/cmdline").split("\0")[1:2] == ["bridge"]]

    def cpu(self):
        return {"server": {self.server_pid: cpu_s(self.server_pid)}, "bridge": {p: cpu_s(p) for p in self.bridges()}}

    def ask(self, method, params, path=None, seconds=15):
        """One call on the server's own machine, not over the link."""
        with sockets.socket(sockets.AF_UNIX) as s:
            s.settimeout(seconds)
            s.connect(path or self.socket)
            s.sendall(json.dumps({"id": "bench", "method": method, "params": params}).encode() + b"\n")
            got = b""
            while not got.endswith(b"\n"):
                more = s.recv(1 << 16)
                if not more:
                    break
                got += more
        return json.loads(got)

    def knows_health(self):
        """Whether this server has `deck.health.*`, and whether it measures."""
        reply = self.ask("deck.health.read", {"step": 0}, self.reach)
        if "error" in reply:
            return False
        return True
