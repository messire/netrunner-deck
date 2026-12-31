#!/usr/bin/env python3
"""A server without System Health, seen as one that has it: for trying the tools of this folder, never for a figure.

  fake.py LISTENS_AT SERVER_SOCKET

Hands every connection on to the server, but answers `deck.health.*` itself, with rows it makes up: one every
5 s (1 s in detail), pages by cursor, now and then a `wait_ms`.
"""
import json
import socket
import sys
import threading
import time

COLS = ["cpu_pm", "mem_avail_mib", "psi_mem_pm", "psi_io_pm", "net_err", "net_drop", "q_bytes", "q_oldest_ms", "own_cpu_pm", "own_rss_kib"]
PAGE = 40


class Node:
    def __init__(self):
        self.lock, self.rows, self.until, self.reads = threading.Lock(), [], 0, 0
        self.run, self.began = f"fake-{int(time.time() * 1000)}", time.monotonic()
        threading.Thread(target=self.measures, daemon=True).start()

    def every(self):
        return 1000 if self.until > time.time() * 1000 else 5000

    def measures(self):
        while True:
            every = self.every()
            with self.lock:
                n = len(self.rows) + 1
                v = [100 + n % 50, 8000, 0, None, 0, 0, 0, 0, 2, 30_000]
                self.rows.append({"seq": n, "at": int(time.time() * 1000), "up": int((time.monotonic() - self.began) * 1000), "span": every, "v": v})
            time.sleep(every / 1000)

    def answer(self, method, p):
        now = int(time.time() * 1000)
        with self.lock:
            last = self.rows[-1] if self.rows else None
            if method == "pulse":
                return {"b": [now - last["at"], 0, 0, last["v"][0], 500, 0, 0, 0, 15_000] if last else [None] * 9}
            if method == "detail":
                self.until = now + 300_000 if p.get("on") else 0
                return {"until": self.until or None}
            self.reads += 1
            if self.reads % 7 == 0:
                return {"wait_ms": 300}
            page = {"v": 1, "run": self.run, "seq": len(self.rows), "now": now, "every_ms": self.every(), "kept_from": None}
            if p.get("have") != "fake":
                page["about"] = {"hash": "fake", "header": COLS, "caps": {"psi_io_pm": "unsupported"}, "fixed": {"cores": 4}}
            if not p.get("step"):
                after = p.get("after", 0) if p.get("run") == self.run else 0
                rows = self.rows[after:after + PAGE]
                cols = p.get("cols") or COLS
                page["of"] = self.run
                page["rows"] = [{**r, "v": [r["v"][COLS.index(c)] if c in COLS else None for c in cols]} for r in rows]
                if after + PAGE < len(self.rows):
                    page["next"] = rows[-1]["seq"]
            return page


def pours(a, b):
    try:
        while data := a.recv(1 << 16):
            b.sendall(data)
        b.shutdown(socket.SHUT_WR)
    except OSError:
        for s in (a, b):
            s.close()


def serves(s, node, server):
    first = b""
    while not first.endswith(b"\n"):
        more = s.recv(1 << 16)
        if not more:
            return s.close()
        first += more
    request = json.loads(first.split(b"\n")[0])
    method = request.get("method", "")
    if method.startswith("deck.health."):
        s.sendall(json.dumps({"id": request.get("id"), "result": node.answer(method[12:], request.get("params") or {})}).encode() + b"\n")
        return s.close()
    to = socket.socket(socket.AF_UNIX)
    to.connect(server)
    to.sendall(first)
    threading.Thread(target=pours, args=(s, to), daemon=True).start()
    pours(to, s)


def main():
    at, server = sys.argv[1:]
    node = Node()
    listens = socket.socket(socket.AF_UNIX)
    listens.bind(at)
    listens.listen(128)
    while True:
        s, _ = listens.accept()
        threading.Thread(target=serves, args=(s, node, server), daemon=True).start()


if __name__ == "__main__":
    main()
