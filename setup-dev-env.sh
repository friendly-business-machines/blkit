#!/bin/sh
# Run once from the checkout root before using nix develop.
set -eu

fail() {
    echo "BLKit: $*" >&2
    exit 1
}

[ "$#" -eq 0 ] && [ -f flake.nix ] && [ -f Cargo.toml ] && [ -f .pre-commit-config.yaml ] ||
    fail 'Run ./setup-dev-env.sh from the checkout root.'

os=$(uname -s)
case "$os-$(uname -m)" in
    Darwin-arm64|Linux-x86_64|Linux-aarch64) ;;
    Darwin-*) fail 'BLKit requires Apple Silicon and a native arm64 terminal on macOS.' ;;
    *) fail 'Use Apple Silicon, x86-64 Linux or ARM64 Linux (including WSL 2).' ;;
esac

# The installer can update the profile before a new terminal picks it up.
find_nix() {
    command -v nix >/dev/null 2>&1 && return 0
    for bin in "$HOME/.nix-profile/bin" \
        "${XDG_STATE_HOME:-$HOME/.local/state}/nix/profiles/profile/bin" \
        /nix/var/nix/profiles/default/bin; do
        if [ -x "$bin/nix" ]; then
            export PATH="$bin:$PATH"
            echo "After setup, open a new terminal or add $bin to your PATH."
            return 0
        fi
    done
    return 1
}

confirm_install() {
    printf 'Install Nix using %s? This may require administrator access. [y/N] ' "$1"
    read -r answer || exit 1
    case "$answer" in
        y|Y|yes|YES) ;;
        *) fail 'Nix installation cancelled.' ;;
    esac
}

if ! find_nix; then
    if [ "$os" = Linux ] && [ -e /run/.toolboxenv ] && [ -x /run/host/usr/bin/nix ]; then
        fail 'Nix is installed on the host. Run ./setup-dev-env.sh in the host shell or install nix-core in this toolbox.'
    fi
    if [ -d /nix/store ] || [ -d "${XDG_DATA_HOME:-$HOME/.local/share}/nix/root/nix/store" ]; then
        fail 'Found an existing Nix store. Restore nix on PATH and rerun ./setup-dev-env.sh.'
    fi
    if [ "$os" = Linux ] && [ -e /run/ostree-booted ] && command -v rpm-ostree >/dev/null; then
        confirm_install 'rpm-ostree install nix-core'
        rpm-ostree install nix-core
        echo 'Reboot into the new deployment, then run ./setup-dev-env.sh again.'
        exit 0
    fi
    command -v curl >/dev/null || fail 'Install curl, then rerun ./setup-dev-env.sh.'
    confirm_install 'the official installer at https://nixos.org/nix/install'
    installer=$(mktemp)
    trap 'rm -f "$installer"' EXIT
    curl --proto '=https' --tlsv1.2 -fsSL https://nixos.org/nix/install > "$installer"
    sh "$installer"
    find_nix || fail 'Open a new terminal and rerun ./setup-dev-env.sh to finish configuring Nix.'
fi

nix --version
config=${NIX_USER_CONF_FILES-"${XDG_CONFIG_HOME:-$HOME/.config}/nix/nix.conf"}
append_setting() {
    case "$config" in
        ''|*:*) fail "Set '$1' in your custom NIX_USER_CONF_FILES configuration, then rerun ./setup-dev-env.sh." ;;
    esac
    if ! grep -Fqx "$1" "$config" 2>/dev/null; then
        mkdir -p "$(dirname "$config")"
        echo "Adding '$1' to $config"
        # Separate the setting even if the last line has no newline.
        if [ -s "$config" ]; then printf '\n' >> "$config"; fi
        printf '%s\n' "$1" >> "$config"
    fi
}

# Check persistent settings independently of any temporary shell overrides.
features_enabled() (
    unset NIX_CONFIG
    features=$(nix config show experimental-features 2>/dev/null) || exit 1
    case " $features " in *' nix-command '*) ;; *) exit 1 ;; esac
    case " $features " in *' flakes '*) ;; *) exit 1 ;; esac
)

if ! features_enabled; then
    append_setting 'extra-experimental-features = nix-command flakes'
    features_enabled || fail "Check experimental-features in $config and rerun ./setup-dev-env.sh."
fi

# Respect both persistent and temporary store selections.
uses_auto_store() (
    [ -z "${NIX_REMOTE:-}" ] || exit 1
    if [ -n "${NIX_CONFIG:-}" ]; then
        [ "$(nix config show store)" = auto ] || exit 1
        unset NIX_CONFIG
    fi
    [ "$(nix config show store)" = auto ]
)

# Rootless Nix rejects symlinks in the store path, including Fedora Atomic's
# /home. Resolve the default root before the first Nix build creates the store.
if [ "$os" = Linux ] && [ ! -d /nix/store ] && uses_auto_store; then
    data=${XDG_DATA_HOME:-$HOME/.local/share}
    root=${data%/}/nix/root
    mkdir -p "$root"
    physical_root=$(cd "$root" && pwd -P)
    if [ "$root" != "$physical_root" ]; then
        append_setting "store = $physical_root"
    fi
fi

nix develop --no-update-lock-file -c cargo fetch --locked --target host-tuple
nix develop --no-update-lock-file -c pre-commit install --install-hooks
echo 'Setup complete. Run nix develop to enter the development shell.'
echo 'For Codex, run ./launch-codex.sh from the host terminal. It uses .codex/home/ for the BLKit daemon inside Nix.'
if [ "$os" = Linux ] && [ ! -d /nix/store ] && ! command -v bwrap >/dev/null; then
    echo 'Install bubblewrap before using ./launch-codex.sh with rootless Nix.'
fi
