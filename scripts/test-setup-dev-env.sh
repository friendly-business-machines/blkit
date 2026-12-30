#!/bin/sh
# Test setup without a network connection, a real installer or a Nix store.
set -eu
cd "$(dirname "$0")/.."
tmp=$(mktemp -d)
tmp=$(cd "$tmp" && pwd -P)
trap 'rm -rf "$tmp"' EXIT
export HOME="$tmp" XDG_DATA_HOME="$tmp/data" XDG_CONFIG_HOME="$tmp/config"
export XDG_STATE_HOME="$tmp/state" OS=Darwin ARCH=arm64
unset NIX_USER_CONF_FILES NIX_CONFIG NIX_REMOTE PRECONFIGURED
# Keep absolute system paths in a disposable checkout, even on Nix hosts.
mkdir -p "$tmp/bin" "$tmp/run"
sed 's|/run/|./run/|g; s|/nix/var/|./nix/var/|g; s| /nix/store| ./nix/store|g' \
    setup-dev-env.sh > "$tmp/setup-dev-env.sh"
cd "$tmp"
touch flake.nix Cargo.toml .pre-commit-config.yaml
chmod +x setup-dev-env.sh
for tool in sh dirname mkdir mktemp mv rm grep; do
    ln -s "$(command -v "$tool")" "$tmp/bin/$tool"
done
cat > "$tmp/bin/uname" <<'SH'
#!/bin/sh
case "$1" in
    -s) echo "${OS:-Darwin}" ;;
    -m) echo "${ARCH:-arm64}" ;;
esac
SH
cat > "$tmp/bin/nix" <<'SH'
#!/bin/sh
case "$1" in
    --version) exit 0 ;;
    config)
        if [ "$3" = store ]; then
            if [ "${NIX_CONFIG:-}" = 'store = daemon' ]; then echo daemon; exit 0; fi
            setting=$(grep '^store = ' "$NIX_USER_CONF_FILES" 2>/dev/null) || setting='store = auto'
            echo "${setting#store = }"
            exit 0
        fi
        if [ -n "${PRECONFIGURED:-}${NIX_CONFIG:-}" ] ||
            grep -Fxq 'extra-experimental-features = nix-command flakes' "${NIX_USER_CONF_FILES:-$XDG_CONFIG_HOME/nix/nix.conf}"; then
            echo 'flakes nix-command'
        else
            exit 1
        fi ;;
    develop)
        case "$*" in
            'develop --no-update-lock-file -c cargo fetch --locked --target host-tuple')
                echo fetch >> "$HOME/calls" ;;
            'develop --no-update-lock-file -c pre-commit install --install-hooks')
                echo install >> "$HOME/calls"
                exit "${INSTALL_STATUS:-0}" ;;
            *) exit 1 ;;
        esac ;;
    *) exit 1 ;;
esac
SH
cat > "$tmp/bin/curl" <<'SH'
#!/bin/sh
echo 'unexpected download' >&2
exit 1
SH
chmod +x "$tmp/bin/uname" "$tmp/bin/nix" "$tmp/bin/curl"

PATH="$tmp/bin" PRECONFIGURED=1 ./setup-dev-env.sh > "$tmp/output"
test ! -e "$XDG_CONFIG_HOME/nix/nix.conf"
grep -Fq 'nix develop' "$tmp/output"
grep -Fq 'codex --no-daemon' "$tmp/output"
grep -Fq './launch-codex.sh' "$tmp/output"
printf 'fetch\ninstall\n' | cmp - "$tmp/calls"
if PATH="$tmp/bin" PRECONFIGURED=1 INSTALL_STATUS=1 ./setup-dev-env.sh > "$tmp/output"; then exit 1; fi
if grep -Fq 'Setup complete' "$tmp/output"; then exit 1; fi

config="$XDG_CONFIG_HOME/nix/nix.conf"
mkdir -p "$XDG_CONFIG_HOME/nix"
printf 'extra-experimental-features = pipe-operators' > "$config"
NIX_CONFIG='experimental-features = flakes nix-command' PATH="$tmp/bin" ./setup-dev-env.sh
PATH="$tmp/bin" ./setup-dev-env.sh
printf '%s\n' 'extra-experimental-features = pipe-operators' \
    'extra-experimental-features = nix-command flakes' | cmp - "$config"
if ARCH=x86_64 PATH="$tmp/bin" ./setup-dev-env.sh 2>"$tmp/error"; then exit 1; fi
grep -Fq 'Apple Silicon' "$tmp/error"

# Fedora Atomic has a symlinked /home, including before the first store exists.
ln -s "$tmp" "$tmp/home-link"
(
    export OS=Linux ARCH=x86_64 HOME="$tmp/home-link" PRECONFIGURED=1
    export NIX_USER_CONF_FILES="$tmp/linux.conf"
    unset XDG_DATA_HOME
    PATH="$tmp/bin" ./setup-dev-env.sh > "$tmp/output"
    grep -Fq 'codex --no-daemon' "$tmp/output"
    grep -Fq './launch-codex.sh' "$tmp/output"
    PATH="$tmp/bin" ./setup-dev-env.sh
    printf 'store = %s/.local/share/nix/root\n' "$tmp" | cmp - "$NIX_USER_CONF_FILES"

    printf 'store = daemon\n' > "$NIX_USER_CONF_FILES"
    PATH="$tmp/bin" ./setup-dev-env.sh
    printf 'store = daemon\n' | cmp - "$NIX_USER_CONF_FILES"

    rm "$NIX_USER_CONF_FILES"
    NIX_REMOTE=daemon PATH="$tmp/bin" ./setup-dev-env.sh
    test ! -e "$NIX_USER_CONF_FILES"
    NIX_CONFIG='store = daemon' PATH="$tmp/bin" ./setup-dev-env.sh
    test ! -e "$NIX_USER_CONF_FILES"
    XDG_DATA_HOME="$tmp/data" PATH="$tmp/bin" ./setup-dev-env.sh
    test ! -e "$NIX_USER_CONF_FILES"
    mkdir -p nix/store
    PATH="$tmp/bin" ./setup-dev-env.sh > "$tmp/output"
    grep -Fq 'codex --no-daemon' "$tmp/output"
    grep -Fq './launch-codex.sh' "$tmp/output"
    test ! -e "$NIX_USER_CONF_FILES"
    rmdir nix/store
)

profile_bin="$tmp/.nix-profile/bin"
mkdir -p "$profile_bin"
mv "$tmp/bin/nix" "$profile_bin/"
NIX_USER_CONF_FILES="$tmp/custom.conf" PATH="$tmp/bin" ./setup-dev-env.sh > "$tmp/output"
grep -Fxq 'extra-experimental-features = nix-command flakes' "$tmp/custom.conf"
grep -Fq 'new terminal' "$tmp/output"

mv "$profile_bin/nix" "$tmp/mock-nix"
cat > "$tmp/bin/curl" <<'SH'
#!/bin/sh
echo "$*" >> "$HOME/downloads"
echo 'mv "$HOME/mock-nix" "$HOME/.nix-profile/bin/nix"'
exit "${DOWNLOAD_STATUS:-0}"
SH
cat > "$tmp/bin/rpm-ostree" <<'SH'
#!/bin/sh
echo "$*" > "$HOME/rpm-args"
SH
chmod +x "$tmp/bin/rpm-ostree"

mkdir -p run/host/usr/bin
touch run/.toolboxenv
ln -s "$tmp/mock-nix" run/host/usr/bin/nix
if echo y | OS=Linux ARCH=x86_64 PATH="$tmp/bin" ./setup-dev-env.sh 2>"$tmp/error"; then exit 1; fi
grep -Fq 'host shell' "$tmp/error"
rm run/.toolboxenv

# A declined prompt and an existing store must both prevent downloads.
if echo n | PATH="$tmp/bin" ./setup-dev-env.sh 2>"$tmp/error"; then exit 1; fi
grep -Fq 'cancelled' "$tmp/error"
mkdir -p "$XDG_DATA_HOME/nix/root/nix/store"
if echo y | PATH="$tmp/bin" ./setup-dev-env.sh 2>"$tmp/error"; then exit 1; fi
grep -Fq 'existing Nix store' "$tmp/error"
rmdir "$XDG_DATA_HOME/nix/root/nix/store"

touch run/ostree-booted
echo y | OS=Linux ARCH=x86_64 PATH="$tmp/bin" ./setup-dev-env.sh > "$tmp/output"
grep -Fxq 'install nix-core' "$tmp/rpm-args"
grep -Fq 'Reboot' "$tmp/output"
test ! -e "$tmp/downloads"

# Never run a partial download. On success continue in the same terminal.
if echo y | DOWNLOAD_STATUS=1 PATH="$tmp/bin" ./setup-dev-env.sh; then exit 1; fi
test -e "$tmp/mock-nix"
echo y | PATH="$tmp/bin" ./setup-dev-env.sh
grep -Fq 'https://nixos.org/nix/install' "$tmp/downloads"
test -x "$profile_bin/nix"
