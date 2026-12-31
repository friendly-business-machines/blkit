# Container troubleshooting

For [Podman tests](rust-tooling.md#container-tests), check the socket
selected by `DOCKER_HOST` with `CONTAINER_HOST="$DOCKER_HOST" podman version`.
For a Unix socket, check the API independently with
`curl -fsS --noproxy '*' --max-time 5 --unix-socket "${DOCKER_HOST#unix://}" http://localhost/_ping`.
Confirm the user socket or macOS machine is running. If both CLIs are
installed, set `BLKIT_TEST_CONTAINER_CLI=podman` for a custom Podman socket.

## Busy PostgreSQL or SeaweedFS slots

Run `just container-report` against the same engine and Cargo target as the
tests. Wait for active owners to finish. After an interrupted run, preview
with `just container-clean` and use `just container-clean --apply` to remove
abandoned fixtures. For an unverified owner, check the original worktree
and target. Keep the ownership records until cleanup succeeds. A matching
image alone is insufficient evidence to remove a container.

## Docker devcontainer

Before reporting a Docker blocker or recommending a restart, identify
which connection failed. A failed local connection alone tells you little
about the host daemon.

1. Inspect the selected devcontainer configuration and
   [startup entrypoint](../../.devcontainer/container-startup/entrypoint.sh).
   Check the Docker context, `DOCKER_HOST`, socket permissions and any
   running `socat` proxy. Some configurations mount the host socket directly
   at `/var/run/docker.sock`. Others proxy `/var/run/docker-host.sock`.
2. As `dev`, test the local endpoint with a permitted read-only ping.

   ```sh
   curl -fsS --noproxy '*' --max-time 5 \
     --unix-socket /var/run/docker.sock http://localhost/_ping
   ```

3. If the mounted host socket exists, test it separately. Docker Desktop
   may restrict it to root. A permission failure as `dev` is inconclusive.
   When permitted, also run the elevated check.

   ```sh
   sudo curl -fsS --noproxy '*' --max-time 5 \
     --unix-socket /var/run/docker-host.sock http://localhost/_ping
   ```

4. If the host responds and the proxy is missing, use the existing proxy
   recovery mechanism for that environment. The devcontainer entrypoint
   supervises and restarts its proxy. Avoid a second proxy and preserve
   host permissions. If recovery cannot bind, confirm the local socket
   is neither a mount nor served by a live listener before removing a
   stale container-local socket and retrying recovery. Never remove a
   mounted socket.
5. Confirm with `docker info`. Report the failing boundary, evidence and
   any checks that could not run.
