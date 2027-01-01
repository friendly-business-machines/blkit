#!/usr/bin/env python3
"""Bound test builds; never delete shared dependencies or Docker/user data.

Use: python3 tools/cargo-test.py test --all --workspace -- --test-threads=1
The Rust test helper also uses --nested [--clean-generated] for disposable crates.
Use --nested --release-generated --manifest-path PATH after a runtime fixture exits.
"""
import contextlib
import json
import os
from pathlib import Path
import shutil
import signal
import stat
import subprocess
import sys
import tempfile
import time

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / 'tools'))  # Also loaded through runpy by tests.
import blkit_storage as storage
if os.name == 'posix':
    import blkit_containers as containers
GIB = storage.GIB
MAX_TARGET = storage.MAX_TARGET
WARN_TARGET = 24 * GIB
MIN_FREE = 10 * GIB


def prepare_target(target):
    # Cargo 1.100 tags only directories it creates and refuses even package
    # cleanup without this cache signature. Never tag a pre-existing directory.
    try:
        target.mkdir(parents=True)
    except FileExistsError:
        if not target.is_dir():
            raise
    else:
        with (target / 'CACHEDIR.TAG').open('x') as marker:
            marker.write('Signature: 8a477f597d28d172789f06886806bc55\n# blkit Cargo target\n')


def allocated_bytes(root):
    """Count allocated files once, without following symlinks outside the target."""
    total, seen = 0, set()
    pending = [root]
    while pending:
        try:
            entries = os.scandir(pending.pop())
        except FileNotFoundError:
            continue
        with entries:
            for item in entries:
                try:
                    entry = item.stat(follow_symlinks=False)
                except FileNotFoundError:  # Cargo can remove files during sampling.
                    continue
                if stat.S_ISDIR(entry.st_mode):
                    pending.append(item.path)
                    continue
                identity = (entry.st_dev, entry.st_ino)
                if identity not in seen:
                    seen.add(identity)
                    total += getattr(entry, "st_blocks", (entry.st_size + 511) // 512) * 512
    return total


def check_limits(target_size, free_spaces, max_target=MAX_TARGET, min_free=MIN_FREE):
    if target_size > max_target:
        raise RuntimeError(f"test target exceeds {max_target / GIB:g} GiB. Inspect with just storage-report")
    for path, free in free_spaces:
        if free < min_free:
            raise RuntimeError(f"less than {min_free / GIB:g} GiB free on {path}; refusing further test builds")


def supervised(target):
    """Only share the live monitor of the enclosing Cargo session."""
    guard = os.environ.get('BLKIT_TEST_GUARD')
    if not guard or sys.platform not in ('linux', 'darwin'):
        return False
    try:
        # run() starts Cargo in a new session. Its parent is the guard even
        # through multiple generations of libtest and fixture subprocesses.
        sid = os.getsid(0)
        if sys.platform == 'darwin':
            parent = subprocess.check_output(['/bin/ps', '-p', str(sid), '-o', 'ppid='],
                                             text=True).strip()
        else:
            session = Path(f'/proc/{sid}/stat').read_text()
            parent = session.rsplit(')', 1)[1].split()[1]
        return parent.isdecimal() and int(parent) > 0 and guard == f'{parent}:{target}'
    except (OSError, subprocess.CalledProcessError):
        return False


class DiskBudget:
    def __init__(self, max_target=MAX_TARGET, min_free=MIN_FREE, warn_target=WARN_TARGET):
        self.max_target = max_target
        self.min_free = min_free
        self.warn_target = warn_target
        self.peak = 0

    @classmethod
    def from_env(cls):
        maximum = storage.gib_override('BLKIT_TEST_MAX_TARGET_GIB', MAX_TARGET)
        warning = storage.gib_override('BLKIT_TEST_WARN_TARGET_GIB', min(WARN_TARGET, maximum))
        if warning > maximum:
            raise RuntimeError('BLKIT_TEST_WARN_TARGET_GIB cannot exceed BLKIT_TEST_MAX_TARGET_GIB')
        return cls(maximum, storage.gib_override('BLKIT_TEST_MIN_FREE_GIB', MIN_FREE), warning)

    def check_disk(self, target, *, nested=False):
        paths = [target, ROOT]
        # WSL may have much more guest free space than the Windows drive backing Docker.
        if Path('/mnt/c').is_dir():
            paths.append(Path('/mnt/c'))
        # Keep the cheap free-space checks. One active guard scans the shared tree.
        used = 0 if nested and supervised(target) else allocated_bytes(target)
        crossed = self.peak < self.warn_target <= used
        self.peak = max(self.peak, used)
        check_limits(used, [(str(p), shutil.disk_usage(p).free) for p in paths],
                     self.max_target, self.min_free)
        if crossed:
            print(f'warning: test target reached {self.warn_target // GIB} GiB '
                  f'({used / GIB:.2f} GiB used, limit {self.max_target // GIB} GiB)',
                  file=sys.stderr)


def stop(process):
    """Stop the whole build tree, including rustc/linkers, before returning."""
    if os.name == 'posix':
        # Nested guards create their own sessions. Snapshot their groups before
        # terminating parents, otherwise orphaned rustc/linkers could keep writing.
        rows = [tuple(map(int, row.split())) for row in
                subprocess.check_output(['ps', '-eo', 'pid=,ppid=,pgid='], text=True).splitlines()]
        descendants = {process.pid}
        while True:
            children = {pid for pid, parent, _ in rows if parent in descendants}
            if children <= descendants:
                break
            descendants |= children
        groups = {group for pid, _, group in rows if pid in descendants}
        groups.add(process.pid)
        groups.discard(os.getpgrp())
        for group in groups:
            with contextlib.suppress(ProcessLookupError):
                os.killpg(group, signal.SIGTERM)
        try:
            process.wait(timeout=3)
        except subprocess.TimeoutExpired:
            pass
        for group in groups:
            with contextlib.suppress(ProcessLookupError):
                os.killpg(group, signal.SIGKILL)
    else:
        subprocess.run(['taskkill', '/PID', str(process.pid), '/T', '/F'], check=False,
                       stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    process.wait()


def run(command, target, env, *, budget, interval=1, nested=False):
    target.mkdir(parents=True, exist_ok=True)
    budget.check_disk(target, nested=nested)
    if not nested:
        env = dict(env, BLKIT_TEST_GUARD=f'{os.getpid()}:{target}')
    def interrupted(_signum, _frame):
        raise KeyboardInterrupt

    previous = signal.signal(signal.SIGTERM, interrupted)
    process = None
    try:
        messages = None
        if sys.platform == 'darwin' and env.get('BLKIT_CARGO_REPORTS'):
            from blkit_cargo_messages import observe
            messages = observe(command, target, env, nested=nested)
        process = subprocess.Popen(command, env=env, start_new_session=os.name == 'posix',
                                   stdout=subprocess.PIPE if messages else None)
        if messages:
            from threading import Thread
            reader = Thread(target=messages.collect, args=(process.stdout, sys.stdout.buffer), daemon=True)
            reader.start()
        while True:
            try:
                status = process.wait(timeout=interval)
                if messages:
                    reader.join()
                    process.stdout.close()
                    messages.finish(status)
                budget.check_disk(target, nested=nested)
                return status
            except subprocess.TimeoutExpired:
                budget.check_disk(target, nested=nested)
    except BaseException:
        if process is not None:
            stop(process)
        raise
    finally:
        signal.signal(signal.SIGTERM, previous)


@contextlib.contextmanager
def nested_lock(target, budget):
    """Cargo's own lock does not cover test execution or subsequent cleanup."""
    target.mkdir(parents=True, exist_ok=True)
    with (target / '.blkit-test-build.lock').open('a+b') as lock:
        if os.name == 'posix':
            import fcntl
            while True:
                try:
                    fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
                    break
                except BlockingIOError:
                    budget.check_disk(target, nested=True)
                    time.sleep(1)
        else:
            import msvcrt
            lock.seek(0)
            lock.write(b'\0')
            lock.flush()
            while True:
                try:
                    lock.seek(0)
                    msvcrt.locking(lock.fileno(), msvcrt.LK_NBLCK, 1)
                    break
                except OSError:
                    budget.check_disk(target, nested=True)
                    time.sleep(1)
        yield


def option(args, name):
    for index, value in enumerate(args):
        if value == name:
            return args[index + 1]
        if value.startswith(name + '='):
            return value.split('=', 1)[1]
    return None


def metadata(manifest, env):
    result = subprocess.run(['cargo', 'metadata', '--offline', '--no-deps',
                             '--format-version', '1', '--manifest-path', str(manifest)],
                            env=env, capture_output=True)
    if result.returncode:
        raise RuntimeError(f'cargo metadata failed: {result.stderr.decode(errors="replace")}')
    return json.loads(result.stdout)


def disposable_packages(manifest, data, scratch):
    # Cargo cleans by package name, so verify both the requested manifest and
    # every selected member. Never follow a path dependency out of the fixture.
    if not manifest.is_relative_to(scratch) or manifest.parent == scratch:
        raise RuntimeError('generated cleanup requires a disposable manifest in test scratch space')
    packages = set()
    for package in data['packages']:
        member = Path(package['manifest_path']).resolve()
        if not member.is_relative_to(manifest.parent):
            continue
        packages.add(package['name'])
        # A generated .blkit crate may build test-owned sibling extensions.
        fixture = manifest.parent.parent
        if member == manifest and member.parent.name == '.blkit' and fixture.name.startswith('blkit_project_'):
            for dep in package['dependencies']:
                if dep.get('path'):
                    path = Path(dep['path']).resolve()
                    if path.parent == fixture and path.name == dep['name']:
                        packages.add(dep['name'])
    if not packages:
        raise RuntimeError('no test-owned packages identified for cleanup')
    return packages


def clean_generated(manifest, packages, target, env):
    command = ['cargo', 'clean', '--offline', '--manifest-path', str(manifest), '--target-dir', str(target)]
    for name in sorted(packages):
        command.extend(['--package', name])
    subprocess.run(command, env=env, check=True)


def seed_lockfile(manifest, scratch, args):
    """Keep workspace-pinned versions available to offline temporary consumers."""
    if args[0] not in ('build', 'test', 'check', 'tree') or '--locked' in args or '--frozen' in args:
        return
    if not manifest.is_relative_to(scratch) or not manifest.is_file():
        return
    package = manifest.parent
    if package.name == 'api' and package.parent.name == '.blkit':
        package = package.parent
    if package.name not in ('.blkit', 'consumer') and not package.name.startswith(
            ('blkit_generated_', 'blkit-direct-core-')):
        return
    # Exclusive creation preserves existing locks, including version-update tests.
    try:
        with (package / 'Cargo.lock').open('xb') as lock:
            lock.write((ROOT / 'Cargo.lock').read_bytes())
    except FileExistsError:
        pass


def main(args):
    budget = DiskBudget.from_env()
    target = Path(option(args, '--target-dir') or os.environ.get('CARGO_TARGET_DIR', ROOT / 'target')).resolve()
    primary = ROOT.parent.parent if ROOT.parent.name == '.worktree' else ROOT
    tracked = (sys.platform in ('linux', 'darwin') and args and args[0] != '--nested'
               and target == primary / 'target')
    try:
        if tracked:
            prepare_target(target)
            with storage.guard(target):
                storage.recover(target)
                return execute(args, budget, tracked=target)
        return execute(args, budget)
    finally:
        if args[:1] != ['--nested'] and budget.peak:
            print(f'blkit test target peak: {budget.peak / GIB:.2f} GiB', file=sys.stderr)


def execute(args, budget, *, tracked=None):
    nested = bool(args and args[0] == '--nested')
    if nested:
        args = args[1:]
    release = nested and args[:1] == ['--release-generated']
    cleanup = release or args[:1] == ['--clean-generated']
    if cleanup:
        args = args[1:]
    if not args:
        raise RuntimeError('provide Cargo arguments, e.g. test --all --workspace -- --test-threads=1')
    manifest = Path(option(args, '--manifest-path') or 'Cargo.toml').resolve()
    env = os.environ.copy()
    if not nested:
        env.pop('BLKIT_CARGO_REPORTS', None)
    if nested:
        # Cargo supplies each package's own metadata. Leaking the enclosing
        # test's values invalidates build scripts tracking them (e.g. ring).
        env = {key: value for key, value in env.items()
               if not key.startswith(('CARGO_PKG_', 'CARGO_MANIFEST_'))}
    # Generated manifests are independent workspaces: parent profile tables alone
    # do not constrain their debug information or incremental caches.
    env.update(CARGO_INCREMENTAL='0', CARGO_PROFILE_DEV_DEBUG='0', CARGO_PROFILE_TEST_DEBUG='0')
    env.setdefault('CARGO_BUILD_JOBS', '2')
    explicit_target = option(args, '--target-dir') or env.get('CARGO_TARGET_DIR')
    if explicit_target:
        env['CARGO_TARGET_DIR'] = str(Path(explicit_target).resolve())
    # Probe before metadata too: metadata may update locks/download registry data.
    target = Path(env.get('CARGO_TARGET_DIR', ROOT / 'target'))
    prepare_target(target)
    if not release:
        budget.check_disk(target, nested=nested)
    data = metadata(manifest, env) if cleanup or not explicit_target else None
    if not explicit_target:
        target = Path(data['target_directory']).resolve()
        prepare_target(target)
    env['CARGO_TARGET_DIR'] = str(target)
    if target.is_relative_to(ROOT) and not target.is_relative_to(ROOT / 'target'):
        raise RuntimeError('in-checkout Cargo targets must be under target/ to isolate fixture workspaces')
    scratch = target / 'blkit-tmp'
    scratch.mkdir(mode=0o700, parents=True, exist_ok=True)
    if scratch.is_symlink():
        raise RuntimeError('test scratch directory must not be a symlink')
    # A test run owns only its new directory. Nested invocations share it so
    # successful runs also remove sidecars such as local database WAL files.
    inherited = Path(env.get('TMPDIR', scratch)).resolve()
    if nested and inherited.parent == scratch and inherited.name.startswith('run-'):
        scratch = inherited
    packages = disposable_packages(manifest, data, scratch) if cleanup else []
    monitor = contextlib.nullcontext()
    start_size = budget.peak
    if tracked == target:
        storage.preflight(target, args, start_size, budget.max_target, budget.warn_target)
        monitor = storage.tracking(target, ROOT, args, start_size=start_size)
    private = not nested and args[0] in ('test', 'nextest')
    suite = storage.operation(args)
    # Keep a timestamped build report per suite. Generating one for each
    # disposable consumer would flood the shared target with reports.
    if not nested and (args[0] == 'test' or args[:2] == ['nextest', 'run']):
        end = args.index('--') if '--' in args else len(args)
        if not any(arg.split('=', 1)[0] == '--timings' for arg in args[:end]):
            args = [*args[:end], '--timings', *args[end:]]
    if private:
        scratch = Path(tempfile.mkdtemp(prefix='run-', dir=scratch))
    env.update(TMPDIR=str(scratch), TEMP=str(scratch), TMP=str(scratch))
    context = nested_lock(target, budget) if nested else contextlib.nullcontext()
    status = None
    try:
        with context, monitor as usage:
            if usage and usage.reports:
                env['BLKIT_CARGO_REPORTS'] = str(usage.reports)
            if release:
                clean_generated(manifest, packages, target, env)
                storage.unregister(target, manifest)
                return 0
            if nested:
                seed_lockfile(manifest, scratch, args)
                if sys.platform in ('linux', 'darwin') and args[0] in ('build', 'test', 'check'):
                    storage.register(target, scratch, manifest)
            try:
                lifecycle = contextlib.nullcontext()
                if private and os.name == 'posix' and '--no-run' not in args:
                    preflight = suite == 'full' or (
                        suite not in ('local', 'fast', 'generated')
                        and any(containers.registry(target).glob('*.*.*')))
                    lifecycle = containers.session(target, env, preflight=preflight)
                with lifecycle:
                    status = run(['cargo', *args], target, env, budget=budget, nested=nested)
                if usage:
                    usage.finish(status, budget.peak - start_size)
                return status
            finally:
                if cleanup:
                    clean_generated(manifest, packages, target, env)
                    storage.unregister(target, manifest)
    finally:
        if private:
            if status == 0:
                shutil.rmtree(scratch)
            else:
                print(f'test scratch retained at {scratch}', file=sys.stderr)


if __name__ == '__main__':
    try:
        sys.exit(main(sys.argv[1:]))
    except (RuntimeError, OSError, subprocess.SubprocessError) as error:
        print(f'blkit test build stopped: {error}', file=sys.stderr)
        sys.exit(1)
