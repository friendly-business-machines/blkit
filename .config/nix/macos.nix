{ pkgs, ... }:
{
  # Keep the Darwin compiler wrapper and SDK together for native crates.
  packages = [ pkgs.apple-sdk ];

  # Podman derives its VM socket paths from TMPDIR. Nix creates a different
  # temporary directory for every shell, so use Darwin's per-user directory
  # for this client only.
  podman = pkgs.writeShellScriptBin "podman" ''
    TMPDIR="$(/usr/bin/env -u TMPDIR /usr/bin/getconf DARWIN_USER_TEMP_DIR)" || exit 1
    export TMPDIR
    exec ${pkgs.podman}/bin/podman "$@"
  '';

  shellHook = ''
    if [[ -z "''${DOCKER_HOST:-}" && -z "''${DOCKER_CONTEXT:-}" &&
          -z "''${CONTAINER_HOST:-}" && -z "''${CONTAINER_CONNECTION:-}" &&
          "''${BLKIT_TEST_CONTAINER_CLI:-podman}" == podman ]] &&
       blkit_socket=$(podman machine inspect --format '{{.ConnectionInfo.PodmanSocket.Path}}' 2>/dev/null) &&
       [[ -S "$blkit_socket" ]]; then
      export DOCKER_HOST="unix://$blkit_socket"
    fi
    unset blkit_socket
  '';
}
