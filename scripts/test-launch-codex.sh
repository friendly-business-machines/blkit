#!/bin/sh
# Exercise Codex startup without opening a session or mounting anything.
set -eu
cd "$(dirname "$0")/.."
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
export HOME="$tmp" XDG_DATA_HOME="$tmp/data"
unset IN_NIX_SHELL NIX_REMOTE
mkdir "$tmp/bin"
sed 's| /nix/store| ./nix/store|g' launch-codex.sh > "$tmp/launch-codex.sh"
cd "$tmp"
chmod +x launch-codex.sh
touch flake.nix
for tool in bash readlink; do
    ln -s "$(command -v "$tool")" "$tmp/bin/$tool"
done
cat > bin/uname <<'SH'
#!/bin/sh
echo "$OS"
SH
cat > bin/nix <<'SH'
#!/bin/sh
if [ "$1" = config ]; then echo "${STORE:-auto}"; exit 0; fi
printf '%s\n' "$@" > "$HOME/args"
SH
cat > bin/bwrap <<'SH'
#!/bin/sh
printf '%s\n' "$@" > "$HOME/mounts"
while [ "$1" != -- ]; do shift; done
shift
exec "$@"
SH
chmod +x bin/uname bin/nix bin/bwrap
printf '%s\n' develop --no-update-lock-file -c codex --no-daemon resume 'two words' > expected
OS=Darwin PATH="$tmp/bin" ./launch-codex.sh resume 'two words'
cmp expected args
test ! -e mounts
mkdir -p nix/store
OS=Linux PATH="$tmp/bin" ./launch-codex.sh resume 'two words'
cmp expected args
test ! -e mounts
rmdir nix/store
mkdir -p "$XDG_DATA_HOME/nix/root/nix/store"
OS=Linux PATH="$tmp/bin" ./launch-codex.sh resume 'two words'
cmp expected args
grep -Fxq "$XDG_DATA_HOME/nix/root/nix/store" mounts
grep -Fxq './nix/store' mounts

# The configured store must take precedence over the default location.
mkdir -p "$tmp/custom/nix/store"
STORE="local://$tmp/custom" OS=Linux PATH="$tmp/bin" ./launch-codex.sh resume 'two words'
cmp expected args
grep -Fxq "$tmp/custom/nix/store" mounts

# A new sandbox cannot be created from an existing rootless chroot.
ln -s "$XDG_DATA_HOME/nix/root/nix/store" nix/store
if IN_NIX_SHELL=impure OS=Linux PATH="$tmp/bin" ./launch-codex.sh 2>error; then exit 1; fi
grep -Fq 'host terminal' error
