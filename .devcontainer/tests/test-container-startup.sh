#!/usr/bin/env bash
set -euo pipefail

root=$(mktemp -d)
entry_pid=
backend_pid=
cleanup() {
  [[ -z "$entry_pid" ]] || kill "$entry_pid" 2>/dev/null || true
  [[ -z "$backend_pid" ]] || kill "$backend_pid" 2>/dev/null || true
  [[ -z "$entry_pid" ]] || wait "$entry_pid" 2>/dev/null || true
  [[ -z "$backend_pid" ]] || wait "$backend_pid" 2>/dev/null || true
  rm -rf "$root"
}
trap cleanup EXIT

mkdir "$root/bin"
mkdir -p "$root/home/dev/.ssh"
printf 'ssh-ed25519 TESTKEY1 first@example\nssh-ed25519 TESTKEY2 second@example\n' > "$root/host-authorized-keys"
cat > "$root/bin/sudo" <<'SH'
#!/bin/sh
if [ "$1" = install ]; then
  shift
  [ "$1" = -o ] && [ "$2" = dev ] || { echo "install owner must be dev" >&2; exit 1; }
  [ "$3" = -g ] && [ "$4" = dev ] || { echo "install group must be dev" >&2; exit 1; }
  printf 'install owner=%s group=%s mode=%s target=%s\n' "$2" "$4" "$6" "$8" >> "$SSH_TEST_LOG"
  shift 4
  exec /usr/bin/install "$@"
fi
# Real key initialization and sshd are exercised by test-ssh-host-key-persistence.sh.
if [ "$1" = bash ]; then
  cat >/dev/null
  printf 'initialize host keys\n' >> "$SSH_TEST_LOG"
  exit 0
fi
if [ "$1" = socat ]; then
  case "$2" in *user=dev*) ;; *) echo "socket owner must be dev" >&2; exit 1 ;; esac
  set -- "$1" "$(printf '%s' "$2" | sed 's/,user=dev//')" "$3"
fi
exec "$@"
SH
cat > "$root/bin/ssh-keygen" <<'SH'
#!/bin/sh
printf 'ssh-keygen %s\n' "$*" >> "$SSH_TEST_LOG"
[ "$1" != -lf ] || { grep -q '^ssh-ed25519 TESTKEY1 first@example$' "$2" && grep -q '^ssh-ed25519 TESTKEY2 second@example$' "$2"; }
SH
cat > "$root/bin/service" <<'SH'
#!/bin/sh
if [ "$*" = 'ssh start' ]; then
  printf 'ssh-ed25519 TESTKEY1 first@example\nssh-ed25519 TESTKEY2 second@example\n' > "$SSH_EXPECTED_KEYS"
  cmp "$SSH_EXPECTED_KEYS" "$SSH_AUTHORIZED_KEYS"
  test "$(stat -c %a "$SSH_AUTHORIZED_KEYS")" = 600
fi
printf 'service %s\n' "$*" >> "$SSH_TEST_LOG"
SH
chmod +x "$root/bin/sudo" "$root/bin/ssh-keygen" "$root/bin/service"
sed -e "s@/var/run/docker-host.sock@$root/docker-host.sock@g" \
    -e "s@/var/run/docker.sock@$root/docker.sock@g" \
    -e "s@/run/host-authorized-keys@$root/host-authorized-keys@g" \
    -e "s@/home/dev/.ssh/authorized_keys@$root/home/dev/.ssh/authorized_keys@g" \
    "$(dirname "$0")/../container-startup/entrypoint.sh" > "$root/entry.sh"

# A bind()ed socket left behind without a listener reproduces the broken restart.
python3 - "$root/docker.sock" <<'PY'
import socket, sys
s = socket.socket(socket.AF_UNIX)
s.bind(sys.argv[1])
s.close()
PY
python3 -u - "$root/docker-host.sock" <<'PY' &
import socket, sys
s = socket.socket(socket.AF_UNIX)
s.bind(sys.argv[1])
s.listen()
while True:
    connection, _ = s.accept()
    with connection:
        connection.recv(4096)
        connection.sendall(b'HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nOK')
PY
backend_pid=$!
for _ in {1..50}; do
  [[ ! -S "$root/docker-host.sock" ]] || break
  sleep 0.1
done

SSH_TEST_LOG="$root/ssh-startup.log" SSH_AUTHORIZED_KEYS="$root/home/dev/.ssh/authorized_keys" SSH_EXPECTED_KEYS="$root/expected-keys" PATH="$root/bin:$PATH" bash "$root/entry.sh" sleep 60 >"$root/entry.log" 2>&1 &
entry_pid=$!
ping_proxy() {
  [[ $(curl -fsS --max-time 1 --unix-socket "$root/docker.sock" http://localhost/_ping 2>/dev/null) == OK ]]
}
for _ in {1..50}; do
  if ping_proxy; then break; fi
  sleep 0.1
done
if ! ping_proxy; then
  printf 'stale socket was not replaced:\n' >&2
  tail -15 "$root/entry.log" >&2
  exit 1
fi
printf 'ssh-keygen -lf %s\ninstall owner=dev group=dev mode=600 target=%s\ninitialize host keys\nservice ssh start\n' "$root/host-authorized-keys" "$root/home/dev/.ssh/authorized_keys" > "$root/ssh-expected.log"
if ! diff -u "$root/ssh-expected.log" "$root/ssh-startup.log"; then
  printf 'SSH startup was not initialized before the socket proxy:\n' >&2
  tail -15 "$root/entry.log" >&2
  exit 1
fi

old_proxy=$(pgrep -P "$entry_pid" -x socat | head -1)
kill "$old_proxy"
for _ in {1..50}; do
  new_proxy=$(pgrep -P "$entry_pid" -x socat | head -1 || true)
  if [[ -n "$new_proxy" && "$new_proxy" != "$old_proxy" ]] && ping_proxy; then
    printf 'socket proxy recovered after exit\n'
    exit 0
  fi
  sleep 0.1
done
printf 'socket proxy did not restart:\n' >&2
tail -15 "$root/entry.log" >&2
exit 1
