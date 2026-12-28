#!/usr/bin/env bash
# The node-sync bench: deck-server and fake hosts in one network namespace,
# the client in another, a slow lossy link between them, real sshd and ssh.
# Linux and root (WSL is enough). Everything it starts it stops, by PID, and
# everything it writes is in WORK.
#
#   run.sh SERVER_BINARY CLIENT_BINARY MODE SECONDS [hosts.py options…]
#
# RATE (bytes/s), RTT (ms), LOSS and WORK come from the environment. Prints one
# JSON object: what the client measured, the link's counters and the server's.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
server=$1 client=$2 mode=$3 seconds=$4
shift 4
work=${WORK:-$(mktemp -d /tmp/sync-bench.XXXXXX)}
mkdir -p "$work/bin" "$work/home/.ssh" "$work/config" "$work/state"
a=nsb-client b=nsb-server
pids=()

cleanup() {
  trap - EXIT
  local p
  for p in "${pids[@]}"; do kill "$p" 2>/dev/null || true; done
  sleep 0.5
  for ns in $a $b; do
    ip netns pids $ns 2>/dev/null | xargs -r kill -9 2>/dev/null || true
    ip netns del $ns 2>/dev/null || true
  done
  for p in "${pids[@]}"; do kill -9 "$p" 2>/dev/null || true; done
}
trap cleanup EXIT

ulimit -n "$(ulimit -Hn)"
ip netns add $a
ip netns add $b
python3 "$here/link.py" --a $a --b $b --rate "${RATE:-100000}" --rtt "${RTT:-190}" --loss "${LOSS:-0.01}" --stats "$work/link.json" &
pids+=($!)
echo $! >"$work/link.pid"

# A `claude` that does nothing: the bench must never start a real agent.
printf '#!/bin/sh\nexec sleep infinity\n' >"$work/bin/claude"
cp "$server" "$work/bin/deck-server"
chmod +x "$work/bin/"*
env=(env -i HOME="$work/home" PATH="$work/bin:/usr/sbin:/usr/bin:/sbin:/bin" LANG=C.UTF-8
  XDG_CONFIG_HOME="$work/config" XDG_STATE_HOME="$work/state")

(cd "$work" && exec ip netns exec $b "${env[@]}" "$work/bin/deck-server" --foreground >"$work/server.log" 2>&1) &
pids+=($!)
socket="$work/config/deck-server/herdr.sock"
for _ in $(seq 100); do [ -S "$socket" ] && break; sleep 0.1; done
[ -S "$socket" ] || { echo "no server socket" >&2; tail "$work/server.log" >&2; exit 1; }

rm -f "$work/hosts.out"
"${env[@]}" python3 "$here/hosts.py" --socket "$socket" --state "$work/agents.json" --log "$work/facts.jsonl" \
  --claude-dir "$work/home/.claude" --build "${BUILD:-bench-base}" "$@" >"$work/hosts.out" 2>"$work/hosts.err" &
pids+=($!)
echo $! >"$work/hosts.pid"
for _ in $(seq 1200); do grep -q ^ready "$work/hosts.out" && break; sleep 0.1; done
grep -q ^ready "$work/hosts.out" || { echo "the hosts did not link" >&2; tail "$work/hosts.err" >&2; exit 1; }

# sshd with keys of its own; the remote bridge gets the bench's environment.
[ -f "$work/key" ] || ssh-keygen -q -t ed25519 -N '' -f "$work/key"
[ -f "$work/hostkey" ] || ssh-keygen -q -t ed25519 -N '' -f "$work/hostkey"
cp "$work/key.pub" "$work/authorized"
chmod 600 "$work/authorized"
cat >"$work/sshd.conf" <<CONF
Port 2222
ListenAddress 10.77.0.2
HostKey $work/hostkey
AuthorizedKeysFile $work/authorized
StrictModes no
UsePAM no
PermitRootLogin prohibit-password
PidFile none
SetEnv PATH=$work/bin:/usr/bin:/bin XDG_CONFIG_HOME=$work/config XDG_STATE_HOME=$work/state
CONF
mkdir -p /run/sshd
ip netns exec $b /usr/sbin/sshd -D -e -f "$work/sshd.conf" 2>"$work/sshd.log" &
pids+=($!)

# OpenSSH reads the config of the account's home, not of $HOME: a wrapper names ours.
cat >"$work/bin/ssh" <<SSH
#!/bin/sh
exec /usr/bin/ssh -F "$work/ssh.conf" "\$@"
SSH
chmod +x "$work/bin/ssh"
cat >"$work/ssh.conf" <<CONF
Host 10.77.0.2
  Port 2222
  User root
  IdentityFile $work/key
  UserKnownHostsFile $work/known_hosts
CONF
sleep 0.5
srv=${pids[1]} # `exec` all the way: the server itself
mem() { awk '/^VmRSS|^VmHWM|^Threads/{print $1 $2}' "/proc/$srv/status" | tr '\n' ' '; }
before=$(mem)
sleep 1.2
cp "$work/link.json" "$work/link-before.json" 2>/dev/null || echo '{}' >"$work/link-before.json"
ip netns exec $a "${env[@]}" COPY_DIR="$work/copy" "$client" "$mode" "root@10.77.0.2:$socket" "$work/agents.json" "$seconds" \
  >"$work/client.json" 2>"$work/client.err" &
cl=$!
sleep "$(python3 -c "print(min(8, $seconds/2))")"
ssh_now=$(ip netns exec $a ss -Htn state established | wc -l)
wait $cl || { tail "$work/client.err" >&2; exit 1; }
after=$(mem)
sleep 1.2
python3 - "$work" "$ssh_now" "$before" "$after" <<'PY'
import json, sys
work, conns, before, after = sys.argv[1:]
r = json.load(open(work + "/client.json"))
r["tcp_connections"] = int(conns)
r["link_before"] = json.load(open(work + "/link-before.json"))
r["link"] = json.load(open(work + "/link.json"))
r["hosts"] = json.loads(open(work + "/hosts.out").readline()[6:])
r["server"] = {k: dict(x.split(":") for x in v.split()) for k, v in (("before", before), ("after", after))}
print(json.dumps(r, indent=1))
PY
