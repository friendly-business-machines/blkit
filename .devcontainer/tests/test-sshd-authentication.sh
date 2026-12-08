#!/usr/bin/env bash
set -euo pipefail

image=${1:-blkit-dev}
config=$(docker run --rm --entrypoint bash "$image" -ec \
  'ssh-keygen -q -t ed25519 -N "" -f /tmp/sshd-test-host-key; exec sshd -T -h /tmp/sshd-test-host-key')
grep -qx 'passwordauthentication no' <<<"$config"
grep -qx 'kbdinteractiveauthentication no' <<<"$config"
