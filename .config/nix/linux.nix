{ pkgs }:
let
  target = pkgs.stdenv.hostPlatform.rust.rustcTarget;
  linkerVar = "CARGO_TARGET_${pkgs.lib.toUpper (builtins.replaceStrings [ "-" ] [ "_" ] target)}_LINKER";
in
{
  packages = [ ];

  shellHook = ''
    # Rootless Nix hides /nix/store outside its shell. Keep shared binaries
    # on the same glibc and GCC runtime through the store's physical path.
    blkit_root="''${XDG_DATA_HOME:-$HOME/.local/share}/nix/root"
    if [[ /nix/store -ef "$blkit_root/nix/store" ]]; then
      export NIX_DYNAMIC_LINKER="$blkit_root${pkgs.stdenv.cc.bintools.dynamicLinker}"
      export NIX_LDFLAGS="-rpath $blkit_root${pkgs.stdenv.cc.libc}/lib -rpath $blkit_root${pkgs.stdenv.cc.cc.libgcc}/lib $NIX_LDFLAGS"
      # Cargo tracks the linker path when switching between toolchains.
      export ${linkerVar}="''${${linkerVar}:-$NIX_CC/bin/cc}"
    fi
    unset blkit_root

    if [[ -z "''${DOCKER_HOST:-}" && -z "''${DOCKER_CONTEXT:-}" &&
          -n "''${XDG_RUNTIME_DIR:-}" && -S "$XDG_RUNTIME_DIR/podman/podman.sock" ]]; then
      export DOCKER_HOST="unix://$XDG_RUNTIME_DIR/podman/podman.sock"
    fi

    # WSL uses Linux packages. Detect it when entering the shell so the
    # flake can be evaluated on any host without reading host state.
    if [[ -n "''${WSL_DISTRO_NAME:-}" ]] || grep -qi microsoft /proc/sys/kernel/osrelease 2>/dev/null; then
      source ${./wsl.sh}
    fi
  '';
}
