set positional-arguments
set quiet

default:
    just --list

# Evaluate all supported Nix shells without building or updating flake.lock
check-flake:
    nix flake check --no-update-lock-file --all-systems --no-build

# Check formatting and strict Clippy across all targets and features
lint:
    sh scripts/check-rust.sh

# Check minimal core and the local runtime in isolation
lint-features:
    python3 tools/cargo-test.py clippy -p blkit-core --no-default-features --lib --locked -- -D warnings
    python3 tools/cargo-test.py clippy -p blkit-core --no-default-features --features worker,api-server,local-persistence,attachment-local --lib --locked -- -D warnings

# Check workspace documentation and intra-doc links
lint-docs:
    python3 tools/cargo-test.py doc --workspace --all-features --no-deps --locked

# Check locked dependencies against RustSec, bans and sources
audit:
    cargo deny --workspace --all-features --locked check advisories bans sources --hide-inclusion-graph

# List workspace dependencies by license
licenses:
    cargo deny --workspace --all-features --locked list

# Compile core with each feature, no features and all features
check-features:
    python3 tools/cargo-test.py hack check --locked -p blkit-core --lib --each-feature --message-format=short

# Report library unit test coverage for one package
coverage package:
    python3 tools/cargo-test.py llvm-cov --locked --lib -p "$1"

# Prepare the interpreter sysroot inside nix develop .#miri
miri-setup:
    cargo miri setup

# Interpret selected library tests inside nix develop .#miri
miri package filter:
    python3 tools/cargo-test.py miri test --locked --lib -p "$1" -- "$2"

# Test mutations in a file with optional --test NAME and a regular expression
mutants +args:
    #!/bin/sh
    set -eu
    target=--lib
    if [ "$1" = --test ]; then
        target="--test=${2:?missing test target}"
        shift 2
    fi
    if [ "$#" -lt 1 ] || [ "$#" -gt 2 ]; then
        echo 'usage: just mutants [--test NAME] FILE [PATTERN]' >&2
        exit 2
    fi
    exec python3 tools/cargo-test.py mutants --workspace --jobs 1 --jobserver=false \
      --file "$1" --re "${2:-.}" --cargo-arg=--locked --cargo-arg="$target"

# Run quick transpiler tests without generated consumers or the 100k stress test
test-fast:
    python3 tools/cargo-test.py test --locked -p blkit-transpiler --lib --test language -- --skip compiler::diagnostic_tests::many_invalid_declarations_bound_chumsky_errors_before_mapping

# Preview obsolete BLKit outputs in the shared target, or pass --apply
clean-delivery *args:
    python3 tools/clean-delivery.py "$@"

# Show shared target usage, growth and cleanup eligibility
storage-report *args:
    python3 tools/clean-delivery.py --storage-report "$@"

# Record a JSON storage snapshot or compare with --baseline FILE
storage-benchmark *args:
    python3 tools/clean-delivery.py --benchmark "$@"

# Preview verified superseded outputs, or pass --apply
storage-clean *args:
    python3 tools/clean-delivery.py --storage-clean "$@"

# Preview regenerable tool outputs older than seven days, or pass --apply
tooling-clean *args:
    python3 tools/clean-delivery.py --tooling-clean "$@"

# Run generated consumers in batches or select individual tests by name
test-generated *names:
    python3 tools/cargo-test.py test --locked -p blkit-transpiler --test generated -- --test-threads=1 "$@"

# Run workspace tests without containers or the generated consumer suite
test-local:
    python3 tools/cargo-test.py nextest run --locked --workspace --profile local

# Run the full serial workspace suite with containers
test-full:
    python3 tools/cargo-test.py test --all --workspace -- --test-threads=1

# Inspect disposable containers and their owners on the selected engine
container-report:
    python3 tools/blkit_containers.py --report

# Preview abandoned BLKit test containers, or pass --apply to remove them
container-clean *args:
    python3 tools/blkit_containers.py "$@"

# Repeat an exact workspace test name serially, including container tests
test-stress test count="12":
    #!/bin/sh
    set -eu
    case "$1" in
      ''|-*) echo "provide an exact Rust test name" >&2; exit 2 ;;
    esac
    case "$2" in
      ''|0*|*[!0-9]*) echo "count must be a positive integer" >&2; exit 2 ;;
    esac
    exec python3 tools/cargo-test.py nextest run --locked --workspace \
      --test-threads 1 --retries 0 --no-tests fail --stress-count "$2" -- --exact "$1"

# Refresh Codex OpenSpec skills in .agents/skills
openspec-codex:
    XDG_CONFIG_HOME="$PWD/.config" OPENSPEC_TELEMETRY=0 openspec init --tools codex --no-animation

# Refresh Pi prompts using the shared workflow list
openspec-pi:
    #!/bin/sh
    set -eu
    config=$(mktemp -d)
    trap 'rm -rf -- "$config"' EXIT
    mkdir "$config/openspec"
    jq '.delivery = "commands"' .config/openspec/config.json > "$config/openspec/config.json"
    XDG_CONFIG_HOME="$config" OPENSPEC_TELEMETRY=0 openspec init --tools pi --no-animation

# Serve read-only Rust navigation over stdio
serena:
    python3 tools/serena-mcp.py

# Query the optional local CodeGraph index for this worktree
codegraph *args:
    CODEGRAPH_TELEMETRY=0 CODEGRAPH_NO_UPDATE_CHECK=1 CODEGRAPH_MCP_TOOLS=explore,callers,callees,impact,status sh scripts/codegraph.sh "$@"
