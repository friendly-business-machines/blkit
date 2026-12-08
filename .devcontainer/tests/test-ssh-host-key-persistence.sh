#!/usr/bin/env bash
set -euo pipefail

# Exercise the real entrypoint and sshd without touching the active container or host socket.
image=${1:-blkit-dev}
devcontainer=$(cd "$(dirname "$0")/.." && pwd)
root=$(mktemp -d)
prefix="blkit-ssh-test-$(date +%s)-$$"
container="$prefix"
volumes=("$prefix-a" "$prefix-b" "$prefix-readonly" "$prefix-migration")
cleanup() {
  docker rm -f "$container" >/dev/null 2>&1 || true
  for volume in "${volumes[@]}"; do docker volume rm "$volume" >/dev/null 2>&1 || true; done
  rm -rf "$root"
}
trap cleanup EXIT
for volume in "${volumes[@]}"; do docker volume create "$volume" >/dev/null; done
docker run -d --name "$container" --entrypoint sleep "$image" infinity >/dev/null
docker exec "$container" bash -ec '
  ssh-keygen -q -t ed25519 -N "" -f /tmp/client
  ssh-keygen -q -t ed25519 -N "" -f /tmp/other-client
  ssh-keygen -q -t ed25519 -N "" -f /tmp/unauthorized-client
  cat /tmp/client.pub /tmp/other-client.pub > /tmp/authorized_keys
'
for file in client other-client unauthorized-client authorized_keys; do
  docker cp "$container:/tmp/$file" "$root/$file"
done
docker rm -f "$container" >/dev/null

# Resolve both Compose alternatives through the same model parser (Podman uses a Compose provider).
for engine in docker podman; do
  USERPROFILE="$root" docker compose -f "$devcontainer/compose.remote-$engine-desktop.yaml" config --format json > "$root/compose.json"
  python3 - "$root/compose.json" <<'PY'
import json, sys
config = json.load(open(sys.argv[1]))
mounts = config['services']['ssh-devcontainer']['volumes']
keys = [m for m in mounts if m['target'] == '/var/lib/blkit/ssh-host-keys']
assert len(keys) == 1, 'persistent SSH host-key mount missing'
assert keys[0]['type'] == 'volume' and not keys[0].get('read_only', False)
assert config['volumes'][keys[0]['source']]['name'] == 'blkit-ssh-host-keys'
assert keys[0]['source'] != next(m['source'] for m in mounts if m['target'] == '/workspaces/blkit')
auth = next(m for m in mounts if m['target'] == '/run/host-authorized-keys')
assert auth['type'] == 'bind' and auth['read_only']
assert not any(m['target'] == '/etc/ssh' for m in mounts)
PY
done
printf 'both Compose models use the separate persistent key volume\n'

new_container() {
  docker rm -f "$container" >/dev/null 2>&1 || true
  docker run -d --name "$container" --mount "type=volume,source=$1,target=/var/lib/blkit/ssh-host-keys${2:-}" \
    --entrypoint sleep "$image" infinity >/dev/null
  docker cp "$devcontainer/container-startup/entrypoint.sh" "$container:/tmp/entrypoint.sh"
  docker cp "$devcontainer/sshd_config.d/00-blkit-auth.conf" "$container:/etc/ssh/sshd_config.d/00-blkit-auth.conf"
  docker cp "$root/authorized_keys" "$container:/run/host-authorized-keys"
  # No engine API is needed by this test's command; a dev-owned socket selects the direct-socket path.
  docker exec -u root "$container" python3 -c \
    'import socket, os; s=socket.socket(socket.AF_UNIX); s.bind("/var/run/docker.sock"); os.chown("/var/run/docker.sock",1001,1001); os.chmod("/var/run/docker.sock",0o600)'
}
startup() {
  docker exec "$container" bash /tmp/entrypoint.sh touch /tmp/startup-complete
}
fingerprints() {
  docker exec -u root "$container" bash -ec \
    'for type in rsa ecdsa ed25519; do ssh-keygen -lf /var/lib/blkit/ssh-host-keys/ssh_host_${type}_key; done' | awk '{print $2}'
}
assert_keys_and_auth() {
  docker exec -u root "$container" bash -ec '
    dir=/var/lib/blkit/ssh-host-keys
    test "$(stat -c %u:%g:%a "$dir")" = 0:0:700
    for type in rsa ecdsa ed25519; do
      test "$(stat -c %u:%g:%a "$dir/ssh_host_${type}_key")" = 0:0:600
    done
    sshd -T > /tmp/sshd-effective
    grep -qx "passwordauthentication no" /tmp/sshd-effective
    grep -qx "kbdinteractiveauthentication no" /tmp/sshd-effective
    grep -qx "pubkeyauthentication yes" /tmp/sshd-effective
    grep "^hostkey " /tmp/sshd-effective | sort > /tmp/actual-hostkeys
    printf "hostkey %s/ssh_host_%s_key\n" "$dir" rsa "$dir" ecdsa "$dir" ed25519 | sort > /tmp/expected-hostkeys
    diff -u /tmp/expected-hostkeys /tmp/actual-hostkeys
    test "$(stat -c %U:%G:%a /home/dev/.ssh/authorized_keys)" = dev:dev:600
    ssh-keygen -y -f "$dir/ssh_host_ed25519_key" | sed "s/^/localhost /" > /tmp/known_hosts
  '
  # Pin the independently read server public key, never disable host verification.
  for client in client other-client; do
    docker cp "$root/$client" "$container:/tmp/client"
    docker exec -u root "$container" chown dev:dev /tmp/client
    test "$(docker exec "$container" ssh -F /dev/null -i /tmp/client -o IdentitiesOnly=yes -o BatchMode=yes \
      -o StrictHostKeyChecking=yes -o UserKnownHostsFile=/tmp/known_hosts dev@localhost printf authenticated)" = authenticated
  done
  docker cp "$root/unauthorized-client" "$container:/tmp/client"
  docker exec -u root "$container" chown dev:dev /tmp/client
  if docker exec "$container" ssh -F /dev/null -i /tmp/client -o IdentitiesOnly=yes -o BatchMode=yes \
    -o StrictHostKeyChecking=yes -o UserKnownHostsFile=/tmp/known_hosts dev@localhost true > "$root/denied.log" 2>&1; then
    echo 'unauthorized client accepted' >&2; exit 1
  fi
  grep -q 'Permission denied (publickey)' "$root/denied.log"
}

# Exercise the documented importer itself with overly permissive copied keys.
python3 - "$devcontainer/README.md" "$root/import.sh" <<'PY'
from pathlib import Path
import sys
readme = Path(sys.argv[1]).read_text()
script = readme.split("$importScript = @'\n", 1)[1].split("\n'@", 1)[0]
Path(sys.argv[2]).write_text(script)
PY
bash -n "$root/import.sh"
new_container "${volumes[3]}"
docker exec -u root "$container" bash -ec '
  ssh-keygen -A
  mkdir /tmp/imported-host-keys
  for type in rsa ecdsa ed25519; do
    key=ssh_host_${type}_key
    cp /etc/ssh/$key /etc/ssh/$key.pub /tmp/imported-host-keys/
    chown root:root /tmp/imported-host-keys/$key
    chmod 755 /tmp/imported-host-keys/$key
    test "$(stat -c %u:%g:%a /tmp/imported-host-keys/$key)" = 0:0:755
    ssh-keygen -lf /etc/ssh/$key
  done
' | awk '/SHA256:/ {print $2}' > "$root/legacy-fingerprints"
docker cp "$root/import.sh" "$container:/tmp/imported-host-keys/import.sh"
docker exec -u root "$container" bash -e /tmp/imported-host-keys/import.sh
fingerprints > "$root/imported-fingerprints"
cmp "$root/legacy-fingerprints" "$root/imported-fingerprints"
docker exec -u root "$container" bash -ec '
  test "$(stat -c %u:%g:%a /var/lib/blkit/ssh-host-keys)" = 0:0:700
  for type in rsa ecdsa ed25519; do
    for dir in /tmp/imported-host-keys /var/lib/blkit/ssh-host-keys; do
      test "$(stat -c %u:%g:%a "$dir/ssh_host_${type}_key")" = 0:0:600
    done
  done
'
if docker exec -u root "$container" bash -e /tmp/imported-host-keys/import.sh > "$root/nonempty-import.log" 2>&1; then
  echo 'migration overwrote a nonempty store' >&2; exit 1
fi
grep -q 'Refusing to overwrite a nonempty host-key volume' "$root/nonempty-import.log"
fingerprints > "$root/refused-import-fingerprints"
cmp "$root/legacy-fingerprints" "$root/refused-import-fingerprints"
printf 'documented importer normalizes root-owned 0755 keys, preserves fingerprints, and refuses nonempty stores\n'

new_container "${volumes[0]}"
startup
assert_keys_and_auth
fingerprints > "$root/first"
# Restarting the entrypoint must not replace any keys.
startup
fingerprints > "$root/restarted"
cmp "$root/first" "$root/restarted"
# A new container with the same volume must present the same identity.
new_container "${volumes[0]}"
startup
fingerprints > "$root/recreated"
cmp "$root/first" "$root/recreated"
assert_keys_and_auth
printf 'restart and recreation preserve fingerprints and public-key-only authentication\n'

# A missing key is regenerated, without overwriting the remaining identities.
docker exec -u root "$container" rm /var/lib/blkit/ssh-host-keys/ssh_host_ecdsa_key
docker exec -u root "$container" chmod 777 /var/lib/blkit/ssh-host-keys /var/lib/blkit/ssh-host-keys/ssh_host_rsa_key
new_container "${volumes[0]}"
startup
assert_keys_and_auth
fingerprints > "$root/repaired"
cmp <(sed -n '1p;3p' "$root/first") <(sed -n '1p;3p' "$root/repaired")
if cmp -s <(sed -n '2p' "$root/first") <(sed -n '2p' "$root/repaired"); then
  echo 'missing key was not regenerated' >&2; exit 1
fi
printf 'missing key regenerated; surviving keys and restrictive permissions preserved\n'

new_container "${volumes[1]}"
startup
fingerprints > "$root/separate"
for line in 1 2 3; do
  if cmp -s <(sed -n "${line}p" "$root/first") <(sed -n "${line}p" "$root/separate"); then
    echo 'separate stores share an identity' >&2; exit 1
  fi
done
printf 'separate volume has distinct identities\n'

for state in missing invalid; do
  new_container "${volumes[0]}"
  if [[ "$state" == missing ]]; then
    docker exec -u root "$container" rm /run/host-authorized-keys
  else
    docker exec -u root "$container" bash -c 'echo invalid > /run/host-authorized-keys'
  fi
  if startup > "$root/authorized-$state.log" 2>&1; then
    echo "$state authorized-keys file accepted" >&2; exit 1
  fi
  docker exec -u root "$container" bash -ec 'test ! -e /tmp/startup-complete; test -z "$(pgrep -x sshd)"'
done
printf 'missing and invalid authorized-keys files stop startup\n'

# Corruption must stop startup, even when sshd could use another key.
new_container "${volumes[1]}"
docker exec -u root "$container" bash -c 'echo corrupt > /var/lib/blkit/ssh-host-keys/ssh_host_rsa_key'
new_container "${volumes[1]}"
if startup > "$root/corrupt.log" 2>&1; then echo 'corrupt key accepted' >&2; exit 1; fi
docker exec -u root "$container" bash -ec \
  'test ! -e /tmp/startup-complete; test -z "$(pgrep -x sshd)"; grep -qx corrupt /var/lib/blkit/ssh-host-keys/ssh_host_rsa_key'
new_container "${volumes[2]}" ',readonly'
if startup > "$root/readonly.log" 2>&1; then echo 'read-only empty store accepted' >&2; exit 1; fi
docker exec -u root "$container" bash -ec 'test ! -e /tmp/startup-complete; test -z "$(pgrep -x sshd)"'
printf 'corrupt and read-only stores stop startup without ephemeral fallback\n'
