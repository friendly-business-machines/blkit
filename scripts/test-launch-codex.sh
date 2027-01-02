#!/bin/sh
# Exercise Codex startup without opening a session or mounting anything.
set -eu
cd "$(dirname "$0")/.."
tmp=$(mktemp -d)
tmp=$(cd "$tmp" && pwd -P)
trap 'rm -rf "$tmp"' EXIT
export HOME="$tmp" XDG_DATA_HOME="$tmp/data"
export CODEX_HOME="$tmp/host-codex"
export NIX_PATH_FOR_TEST="$PATH"
unset IN_NIX_SHELL NIX_REMOTE REX_BLOCK
mkdir "$tmp/bin"
cp .gitignore "$tmp/"
sed 's| /nix/store| ./nix/store|g' launch-codex.sh > "$tmp/launch-codex.sh"
cd "$tmp"
chmod +x launch-codex.sh
touch flake.nix
git init -q
git -c user.name=Test -c user.email=test@example.com commit --allow-empty -qm initial
git worktree add -q --detach 'feature tree'
cp flake.nix launch-codex.sh 'feature tree/'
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
[ "$1 $2 $3" = 'develop --no-update-lock-file -c' ] || exit 1
shift 3
export IN_NIX_SHELL=impure TMPDIR="$HOME/transient" PATH="$PATH:$NIX_PATH_FOR_TEST"
exec "$@"
SH
cat > bin/codex <<'SH'
#!/bin/sh
set -eu
test "$IN_NIX_SHELL" = impure
test "$CODEX_HOME" = "$HOME/.codex/home"
test -d "$CODEX_HOME"
test "$TMPDIR" != "$HOME/transient"
echo "codex${*:+ $*}" >> "$HOME/calls"
case "$*" in
    'login status')
        case "${LOGIN_STATE:-out}" in
            in) echo 'Logged in using ChatGPT' >&2; exit 0 ;;
            out) echo 'Not logged in' >&2; exit 1 ;;
            error) echo 'Error loading configuration' >&2; exit 1 ;;
        esac ;;
    login) exit "${LOGIN_RESULT:-0}" ;;
esac
for arg do
    printf '%s\n' "$arg"
done > "$HOME/args"
SH
cat > bin/bwrap <<'SH'
#!/bin/sh
printf '%s\n' "$@" > "$HOME/mounts"
while [ "$1" != -- ]; do shift; done
shift
exec "$@"
SH
chmod +x bin/uname bin/nix bin/bwrap bin/codex
OS=Darwin PATH="$tmp/bin" ./launch-codex.sh
printf '%s\n' 'codex login status' 'codex login' codex | cmp - calls
cmp /dev/null args
: > calls
LOGIN_STATE=in OS=Darwin PATH="$tmp/bin" ./launch-codex.sh
printf '%s\n' 'codex login status' codex | cmp - calls

# CLI config overrides disable discovery of the shared Codex daemon.
REX_BLOCK=block:manual LOGIN_STATE=in OS=Darwin PATH="$tmp/bin" ./launch-codex.sh
cmp /dev/null args

# A failed login or an unrelated status error must stop startup.
: > calls
if LOGIN_RESULT=1 OS=Darwin PATH="$tmp/bin" ./launch-codex.sh; then exit 1; fi
printf '%s\n' 'codex login status' 'codex login' | cmp - calls
: > calls
if LOGIN_STATE=error OS=Darwin PATH="$tmp/bin" ./launch-codex.sh 2>error; then exit 1; fi
grep -Fxq 'Error loading configuration' error
printf '%s\n' 'codex login status' | cmp - calls

: > calls
printf '%s\n' resume 'two words' > expected
OS=Darwin PATH="$tmp/bin" ./launch-codex.sh resume 'two words'
printf '%s\n' 'codex resume two words' | cmp - calls
cmp expected args
test ! -e mounts
git check-ignore -q .codex/home/auth.json
grep -Fxq 'daemon_auto_start = true' .codex/home/config.toml
settings=.codex/home/app-server-daemon/settings.json
grep -Fq '"autoUpdateEnabled": false' "$settings"
echo '{"remoteControlEnabled": true}' > "$settings"
echo '# keep me' >> .codex/home/config.toml
(
    cd 'feature tree'
    OS=Darwin PATH="$tmp/bin" ./launch-codex.sh --no-daemon
    test ! -e .codex/home
)
grep -Fxq '# keep me' .codex/home/config.toml
grep -Fq '"remoteControlEnabled": true' "$settings"
printf '%s\n' --no-daemon | cmp - args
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
