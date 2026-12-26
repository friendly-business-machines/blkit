"""Preview or retire BLKit-owned artifacts in the primary Linux Cargo target."""
import argparse
import contextlib
import os
from pathlib import Path
import re
import stat
import subprocess
import sys
import time

ROOT = Path(__file__).resolve().parents[1]
PACKAGES = {
    'blkit-core': 'crates/blkit-core',
    'blkit-cli': 'crates/blkit-cli',
    'blkit-transpiler': 'crates/blkit-transpiler',
    'blkit-dev-harness': 'tools/dev-harness',
}


def owned(path):
    if path.resolve() != path:
        return False
    try:
        info = path.lstat()
    except FileNotFoundError:
        return False
    return stat.S_ISREG(info.st_mode) and info.st_nlink == 1 and info.st_uid == os.getuid()


def artifact(path, magic):
    if not owned(path):
        return False
    with path.open('rb') as binary:
        return binary.read(len(magic)) == magic


@contextlib.contextmanager
def idle(target):
    """Refuse concurrent Cargo builds and nested fixture runs. Never wait."""
    import fcntl
    with contextlib.ExitStack() as stack:
        debug = target / 'debug'
        locks = [debug / name for name in ('.cargo-build-lock', '.cargo-artifact-lock', '.cargo-lock')]
        nested = target / '.blkit-test-build.lock'
        if nested.exists():
            locks.append(nested)
        for lock in locks:
            if not owned(lock):
                raise RuntimeError(f'unrecognised Cargo lock {lock}')
            handle = stack.enter_context(lock.open('rb'))
            fcntl.flock(handle, fcntl.LOCK_EX | fcntl.LOCK_NB)
        for proc in Path('/proc').glob('[0-9]*'):
            try:
                exe = (proc / 'exe').readlink()
                building = (exe.name in ('cargo', 'rustc', 'cargo-nextest')
                            and (proc / 'cwd').readlink().is_relative_to(target.parent))
            except (FileNotFoundError, PermissionError, ProcessLookupError):
                continue
            if exe.is_relative_to(target) or building:
                raise RuntimeError(f'build or test still running: {exe}')
        yield


def passed_tests(root, log):
    if log is None:
        return set()
    text = log.read_text()
    if ('test result: FAILED' in text or 'blkit test target peak:' not in text or
            not re.search(r'(?m)^cargo-test-exit=0(?: [^\n]*)?\s*\Z', text)):
        raise RuntimeError('expected a completed passing workspace test log')
    passed = set()
    pending = None
    for line in text.splitlines():
        if line.startswith('     Running '):
            match = re.fullmatch(r'     Running tests/(\w+)\.rs \((.+)\)', line)
            pending = root / match[2] if match else None
            if pending and (not pending.is_relative_to(root / 'target/debug/build')
                            or not pending.name.startswith(match[1] + '-')):
                pending = None
        elif pending and line.startswith('test result: ok. '):
            if (re.match(r'test result: ok\. [1-9]\d* passed; 0 failed', line)
                    and owned(pending) and pending.stat().st_mtime_ns <= log.stat().st_mtime_ns):
                passed.add(pending)
            pending = None
    if not passed:
        raise RuntimeError('no current integration tests in log')
    return passed


def removed_tree(root, registered, source, package):
    suffix = f'/{package}/src/lib.rs'
    if not source.endswith(suffix):
        return False
    tree = Path(source.removesuffix(suffix))
    if tree.parent != root / '.worktree' or not re.fullmatch(r'[\w-]+', tree.name):
        return False
    return tree not in registered and not os.path.lexists(tree)


def candidates(root, registered, passed):
    cutoff = time.time() - 86400
    tests = {}
    for crate, package in PACKAGES.items():
        folder = root / 'target/debug/build' / crate
        for dep in folder.glob('*/out/*.d'):
            key = dep.parents[1].name
            if not re.fullmatch('[0-9a-f]{16}', key) or not owned(dep):
                continue
            name = dep.stem.removesuffix('-' + key)
            if dep.stem != f'{name}-{key}' or not re.fullmatch(r'\w+', name):
                continue
            # Only accept rustc dep-info matching the exact output and source.
            for line in dep.read_text(errors='replace').splitlines():
                target, sep, inputs = line.partition(': ')
                if not sep:
                    continue
                source = inputs.split(' ', 1)[0]
                path = Path(target)
                if path.parent != dep.parent:
                    continue
                if name == crate.replace('-', '_') and path.name in (
                        f'lib{dep.stem}.rlib', f'lib{dep.stem}.rmeta'):
                    magic = b'!<arch>\n' if path.suffix == '.rlib' else b'rust\0'
                    if removed_tree(root, registered, source, package) and artifact(path, magic):
                        yield path, source
                elif (path == dep.with_suffix('') and source == f'{package}/tests/{name}.rs'
                      and passed and os.access(path, os.X_OK) and artifact(path, b'\x7fELF')):
                    tests.setdefault((crate, name), set()).add(path)
    for paths in tests.values():
        verified = paths & passed
        if len(verified) != 1:
            continue
        current = verified.pop()
        for path in paths - passed:
            if path.stat().st_mtime < min(cutoff, current.stat().st_mtime):
                yield path, f'replaced by {current.name}'


def clean(root, registered, log, apply):
    target = root / 'target'
    tag = target / 'CACHEDIR.TAG'
    if not owned(tag) or not tag.read_text().startswith('Signature: 8a477f597d28d172789f06886806bc55\n'):
        raise RuntimeError('expected a Cargo-managed target in the primary checkout')
    if log and registered != {root}:
        raise RuntimeError('omit --test-log while another worktree shares the target')
    with idle(target) if apply else contextlib.nullcontext():
        passed = passed_tests(root, log)
        plan = dict(candidates(root, registered, passed))
        total = 0
        for path, reason in sorted(plan.items()):
            size = path.stat().st_blocks * 512
            print(f'{size:12}  {path.relative_to(root)}  {reason}')
            if apply:
                path.unlink()
            total += size
        action = 'retired' if apply else 'would retire'
        print(f'{action} {len(plan)} files ({total / 1024**3:.3f} GiB)')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--apply', action='store_true', help='remove the listed outputs')
    parser.add_argument('--test-log', type=Path, help='passing full Cargo log for retiring older integration tests')
    args = parser.parse_args()
    if not sys.platform.startswith('linux'):
        parser.error('requires a Linux Cargo target')
    if Path(os.environ.get('CARGO_TARGET_DIR', ROOT / 'target')).resolve() != ROOT / 'target':
        parser.error('only the primary checkout target/ is supported')
    data = subprocess.check_output(['git', '-C', ROOT, 'worktree', 'list', '--porcelain', '-z'])
    trees = [Path(os.fsdecode(field[9:])).resolve() for field in data.split(b'\0') if field.startswith(b'worktree ')]
    if not trees or trees[0] != ROOT:
        parser.error('run from the primary checkout')
    clean(ROOT, set(trees), args.test_log, args.apply)


if __name__ == '__main__':
    try:
        main()
    except (OSError, RuntimeError, subprocess.CalledProcessError) as error:
        sys.exit(f'cleanup stopped: {error}')
