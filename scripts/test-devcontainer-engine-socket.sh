#!/usr/bin/env bash
set -euo pipefail

# Run against an image built from .devcontainer/Dockerfile on Docker Desktop.
image=${1:?Usage: scripts/test-devcontainer-engine-socket.sh IMAGE}
root=$(cd "$(dirname "$0")/.." && pwd -P)
if command -v cygpath >/dev/null; then
  root=$(cygpath -w "$root")
fi
script="$root/.devcontainer/container-startup/entrypoint.sh"
test -f "$script"
key_dir=$(mktemp -d)
trap 'rm -rf "$key_dir"' EXIT
docker run --rm --entrypoint /bin/bash "$image" -ec \
  'ssh-keygen -q -t ed25519 -N "" -f /tmp/socket-test-key && cat /tmp/socket-test-key.pub' \
  > "$key_dir/id_ed25519.pub"
public_key="$key_dir/id_ed25519.pub"
if command -v cygpath >/dev/null; then
  public_key=$(cygpath -w "$public_key")
fi
MSYS_NO_PATHCONV=1 docker run --rm \
  --mount type=bind,source=/var/run/docker.sock,target=/var/run/docker-host.sock \
  --mount "type=bind,source=$script,target=/tmp/socket-entrypoint.sh,readonly" \
  --mount "type=bind,source=$public_key,target=/run/host-authorized-keys,readonly" \
  --entrypoint /bin/bash "$image" /tmp/socket-entrypoint.sh \
  /bin/bash -c 'test "$(id -un)" = dev && test "$(stat -c %u:%a /var/run/docker.sock)" = 1001:600 && docker version --format "{{.Server.Version}}"'

# Exercise the Podman-style bind mount with a different socket group; usermod
# alone cannot grant an already-running process the new supplementary group.
MSYS_NO_PATHCONV=1 docker run --rm \
  --mount type=bind,source=/var/run/docker.sock,target=/tmp/backend.sock \
  --mount "type=bind,source=$script,target=/tmp/socket-entrypoint.sh,readonly" \
  --mount "type=bind,source=$public_key,target=/run/host-authorized-keys,readonly" \
  --user root --entrypoint /bin/bash "$image" -c '
    groupadd -g 2001 socket-fixture
    socat "UNIX-LISTEN:/var/run/docker.sock,fork,mode=660,group=socket-fixture" "UNIX-CONNECT:/tmp/backend.sock" &
    for _ in {1..50}; do
      [[ -S /var/run/docker.sock ]] && break
      sleep 0.1
    done
    sudo -u dev /bin/bash /tmp/socket-entrypoint.sh docker version --format "{{.Server.Version}}"
  '
