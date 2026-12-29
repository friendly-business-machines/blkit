#!/bin/sh
# The PostgreSQL fixtures and the delivery preflight must use the same engine.
set -eu

cli=${BLKIT_TEST_CONTAINER_CLI:-}
if [ -z "$cli" ]; then
  case ${DOCKER_HOST:-} in
    */podman*.sock) preferred=podman; fallback=docker ;;
    *) preferred=docker; fallback=podman ;;
  esac
  for candidate in "$preferred" "$fallback"; do
    if command -v "$candidate" >/dev/null 2>&1; then
      cli=$candidate
      break
    fi
  done
fi

# Testcontainers reads DOCKER_HOST. Keep the child on that endpoint even
# when the user has a different default connection or Docker context.
case "$cli" in
  podman)
    if [ -n "${DOCKER_HOST:-}" ]; then
      unset CONTAINER_CONNECTION
      export CONTAINER_HOST="$DOCKER_HOST"
    fi
    ;;
  docker)
    if [ -n "${DOCKER_HOST:-}" ]; then
      unset DOCKER_CONTEXT
    fi
    ;;
  '') echo 'Install podman or docker to run container tests.' >&2; exit 127 ;;
  *) echo 'BLKIT_TEST_CONTAINER_CLI must be podman or docker.' >&2; exit 2 ;;
esac

exec "$cli" "$@"
