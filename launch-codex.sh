#!/usr/bin/env bash
# Start the pinned Codex CLI from the host terminal at the checkout root.
set -euo pipefail

fail() {
    echo "BLKit: $*" >&2
    exit 1
}

[[ -f flake.nix ]] || fail 'Run ./launch-codex.sh from the checkout root.'
command -v nix >/dev/null || fail 'Run ./setup-dev-env.sh and open a new terminal first.'
[[ -z ${IN_NIX_SHELL:-} ]] || fail 'Exit the Nix shell and run ./launch-codex.sh in the host terminal.'

# Use the pinned Git to find the primary checkout from any worktree.
# The daemon can outlive the temporary directory created by nix develop.
set -- nix develop --no-update-lock-file -c env TMPDIR="${TMPDIR:-/tmp}" bash -euc '
    git_dir=$(git rev-parse --path-format=absolute --git-common-dir)
    export CODEX_HOME="${git_dir%/.git}/.codex/home"
    daemon="$CODEX_HOME/app-server-daemon"
    mkdir -p -m 700 "$CODEX_HOME" "$daemon"

    # Seed defaults once. Codex saves login preferences and /rc settings here.
    if [[ ! -e $CODEX_HOME/config.toml ]]; then
        printf "%s\n" "[features]" "daemon_auto_start = true" > "$CODEX_HOME/config.toml"
    fi
    if [[ ! -e $daemon/settings.json ]]; then
        echo "{\"updater\": {\"autoUpdateEnabled\": false}}" > "$daemon/settings.json"
    fi

    # Authenticate before the interactive CLI chooses its server.
    # Codex also exits 1 for configuration and credential store errors.
    if (( $# == 0 )); then
        login_status=$(codex login status 2>&1) || {
            rc=$?
            if [[ $rc != 1 || $login_status != "Not logged in" ]]; then
                printf "%s\n" "$login_status" >&2
                exit "$rc"
            fi
            codex login
        }
    fi
    exec codex "$@"
' "$0" "$@"
if [[ $(uname -s) != Linux || -d /nix/store ]]; then
    exec "$@"
fi

# Without /nix/store, Nix uses chroot, where Linux refuses the new user
# namespace required by the Codex sandbox. Mount the same store first.
command -v bwrap >/dev/null || fail 'Install bubblewrap for rootless Nix.'
store=$(nix config show store)
case "$store" in
    auto) root=${XDG_DATA_HOME:-$HOME/.local/share}/nix/root ;;
    local:///*) root=${store#local://} ;;
    *) fail "Expected a local rootless Nix store, found $store." ;;
esac
[[ -d $root/nix/store ]] || fail 'Run ./setup-dev-env.sh to populate the Nix store.'

# Preserve the host layout, including Fedora Atomic's /home symlink.
mounts=()
for path in /*; do
    case "$path" in
        /nix) ;;
        /proc) mounts+=(--proc /proc) ;;
        /dev) mounts+=(--dev-bind /dev /dev) ;;
        /etc|/sys|/usr) mounts+=(--ro-bind "$path" "$path") ;;
        *)
            if [[ -L $path ]]; then
                mounts+=(--symlink "$(readlink "$path")" "$path")
            elif [[ -d $path ]]; then
                mounts+=(--bind "$path" "$path")
            fi ;;
    esac
done
exec bwrap "${mounts[@]}" --ro-bind "$root/nix/store" /nix/store \
    --chdir "$PWD" -- "$@"
