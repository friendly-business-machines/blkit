#!/bin/sh
set -eu

# CodeGraph searches parent directories for an index. An uninitialised
# feature worktree under .worktree/ must never query the primary checkout.
case "${1:-}" in
    init|-h|--help|-V|--version) ;;
    *)
        if [ ! -f .codegraph/codegraph.db ]; then
            echo "No CodeGraph index in $PWD. Run mise run codegraph -- init --yes --local-only here." >&2
            exit 1
        fi
        ;;
esac

exec codegraph "$@"
