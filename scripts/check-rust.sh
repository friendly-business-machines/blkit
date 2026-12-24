#!/bin/sh
# Shared by pre-commit and mise. The devcontainer can run this without mise.
set -eu
cargo fmt --all -- --check
export CARGO_BUILD_JOBS=1
# Check the CLI without the local persistence enabled by the dev harness.
python3 tools/cargo-test.py clippy -p blkit-cli --all-targets --locked -- -D warnings
exec python3 tools/cargo-test.py clippy --workspace --all-targets --all-features --locked -- -D warnings
