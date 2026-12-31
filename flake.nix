{
  description = "BLKit development and verification";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixpkgs-unstable";
    rust-overlay = {
      url = "github:oxalica/rust-overlay";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs =
    { nixpkgs, rust-overlay, ... }:
    let
      platforms = {
        x86_64-linux = ./.config/nix/linux.nix;
        aarch64-linux = ./.config/nix/linux.nix;
        aarch64-darwin = ./.config/nix/macos.nix;
      };
      shellFor =
        system: platformFile:
        let
          pkgs = import nixpkgs {
            inherit system;
            overlays = [ rust-overlay.overlays.default ]
              ++ nixpkgs.lib.optional (system == "aarch64-darwin") (_: prev: {
                # Skip the broken gfxstream 0.1.2 build in Podman's VM dependencies.
                rutabaga_gfx = prev.rutabaga_gfx.override { withGfxstream = false; };
              });
          };
          platform = import platformFile { inherit pkgs; };
          stable = pkgs.rust-bin.stable."1.100.1".minimal.override {
            extensions = [ "rust-analyzer" "rust-src" "rustfmt" "clippy" "llvm-tools" ];
          };
          rustShell = rust: extra: pkgs.mkShell {
            name = "blkit";
            packages = with pkgs; [
              rust python315 just cargo-nextest git curl (platform.podman or podman)
              pkg-config gnumake cmake perl
            ] ++ platform.packages ++ extra;

            shellHook = ''
              # Keep the shell's pinned Cargo subcommands ahead of Rustup shims.
              blkit_cargo_bin="''${CARGO_HOME:-$HOME/.cargo}/bin"
              if [[ -d "$blkit_cargo_bin" && ":$PATH:" != *":$blkit_cargo_bin:"* ]]; then
                export PATH="$PATH:$blkit_cargo_bin"
              fi
              unset blkit_cargo_bin

              if [[ -t 0 && -z "''${GPG_TTY:-}" ]]; then
                export GPG_TTY="$(tty)"
              fi

              # Reuse the primary checkout's target across Git worktrees.
              blkit_git_dir="$(git rev-parse --path-format=absolute --git-common-dir)"
              export CARGO_TARGET_DIR="''${CARGO_TARGET_DIR:-''${blkit_git_dir%/.git}/target}"
              unset blkit_git_dir
            '' + platform.shellHook;
          };
        in
        {
          default = rustShell stable (import ./.config/nix/developer.nix { inherit pkgs; });
          ci = rustShell stable [ ];
          miri = rustShell (pkgs.rust-bin.nightly."2026-12-20".minimal.override {
            extensions = [ "miri" "rust-src" ];
          }) [ ];
        } // pkgs.lib.optionalAttrs (system == "x86_64-linux") {
          files = pkgs.mkShellNoCC {
            packages = with pkgs; [
              git just trufflehog hadolint markdownlint-cli2 check-jsonschema
              python3Packages.pre-commit-hooks
              (python3.withPackages (ps: [ ps.identify ]))
            ];
          };
        };
    in
    {
      devShells = builtins.mapAttrs shellFor platforms;
    };
}
