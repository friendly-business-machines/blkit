{ pkgs }:
let
  inherit (pkgs) lib stdenv;
  host = stdenv.hostPlatform;
  target = host.rust.rustcTarget;
  # Avoid pulling in a second Rust and LLVM toolchain for the coverage helper.
  coverage = pkgs.stdenvNoCC.mkDerivation rec {
    pname = "cargo-llvm-cov";
    version = "0.9.4";
    src = pkgs.fetchurl {
      url = "https://github.com/taiki-e/${pname}/releases/download/v${version}/${pname}-${builtins.replaceStrings [ "-gnu" ] [ "-musl" ] target}.tar.gz";
      sha256 = {
        x86_64-linux = "bbb821cd0a04d712d80a667724b86139373fdf534e51cdbf158ece6d90613267";
        aarch64-linux = "b167ba9b715c7d250583b39e7f5c69ede91e68eafe0d40d2b447b13bb4278505";
        aarch64-darwin = "9e913b05b0c9760dd1149be824af3f57aa2f5123d546f6a15f200bd24f48ae21";
      }.${host.system};
    };
    sourceRoot = ".";
    installPhase = "install -Dm755 cargo-llvm-cov $out/bin/cargo-llvm-cov";
  };
  rustDocs = stdenv.mkDerivation rec {
    pname = "rust-docs-mcp";
    version = "1.3.0";
    src = pkgs.fetchurl {
      url = "https://github.com/snowmead/${pname}/releases/download/v${version}/${pname}-${target}";
      sha256 = {
        x86_64-linux = "3829d598fac8b7768527b427c949f59ec994baf25ae6f6905204141552364e6a";
        aarch64-linux = "315a86d1b7fad201c6f59b0a719e4b1744d86dac2fbfd5473a511057cd423ae2";
        aarch64-darwin = "79e367ae0bb3786e64e11b43b6e86da695d3ca82577a5a44e737340f4c21aa4d";
      }.${host.system};
    };
    dontUnpack = true;
    nativeBuildInputs = lib.optional host.isLinux pkgs.autoPatchelfHook;
    buildInputs = lib.optional host.isLinux stdenv.cc.cc.lib;
    installPhase = "install -Dm755 $src $out/bin/rust-docs-mcp";
  };
in
with pkgs;
[
  ast-grep fd ripgrep jq gh gnupg uv nodejs_24 pre-commit hadolint trufflehog
  codex rtk skills rustDocs
  # CodeGraph 1.6.7 refuses Node 25 and later.
  (codegraph.override { nodejs-slim = nodejs_24; })
  cargo-deny cargo-hack coverage cargo-mutants cargo-semver-checks cargo-machete

  # Keep the workflow generator on the version used by the checked-in skills.
  (writeShellScriptBin "openspec" ''
    exec ${nodejs_24}/bin/npm exec --yes --package=@fission-ai/openspec@1.13.2 -- openspec "$@"
  '')
  (writeShellScriptBin "serena" ''
    exec ${uv}/bin/uvx --python ${python313}/bin/python3 --from serena-agent==2.1.0 serena "$@"
  '')
]
