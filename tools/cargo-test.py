#!/usr/bin/env python3
"""Bound test builds; never delete shared dependencies or Docker/user data.

Use: python3 tools/cargo-test.py test --all --workspace -- --test-threads=1
The Rust test helper also uses --nested [--clean-generated] for disposable crates.
"""
import contextlib
import json
import os
from pathlib import Path
import shutil
import signal
import subprocess
import sys
import time

ROOT = Path(__file__).resolve().parents[1]
GIB = 1024**3
MAX_TARGET = 20 * GIB
MIN_FREE = 10 * GIB


def allocated_bytes(root):
    """Count allocated files once, without following symlinks outside the target."""
    total, seen = 0, set()
    def fail(error):
        if not isinstance(error, FileNotFoundError):
            raise error

    for directory, _, files in os.walk(root, followlinks=False, onerror=fail):
        for name in files:
            try:
                entry = (Path(directory) / name).lstat()
            except FileNotFoundError:  # Cargo can remove a file during sampling.
                continue
            identity = (entry.st_dev, entry.st_ino)
            if identity not in seen:
                seen.add(identity)
                total += getattr(entry, "st_blocks", (entry.st_size + 511) // 512) * 512
    return total


def check_limits(target_size, free_spaces, max_target=MAX_TARGET, min_free=MIN_FREE):
    if target_size > max_target:
        raise RuntimeError(f"test target exceeds {max_target / GIB:g} GiB; stop and inspect its owned artifacts")
    for path, free in free_spaces:
        if free < min_free:
            raise RuntimeError(f"less than {min_free / GIB:g} GiB free on {path}; refusing further test builds")


def check_disk(target, max_target=MAX_TARGET, min_free=MIN_FREE):
    paths = [target, ROOT]
    # WSL may have much more guest free space than the Windows drive backing Docker.
    if Path('/mnt/c').is_dir():
        paths.append(Path('/mnt/c'))
    check_limits(allocated_bytes(target), [(str(p), shutil.disk_usage(p).free) for p in paths], max_target, min_free)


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


def run(command, target, env, max_target=MAX_TARGET, min_free=MIN_FREE, interval=1):
    target.mkdir(parents=True, exist_ok=True)
    check_disk(target, max_target, min_free)
    def interrupted(_signum, _frame):
        raise KeyboardInterrupt

    previous = signal.signal(signal.SIGTERM, interrupted)
    process = None
    try:
        process = subprocess.Popen(command, env=env, start_new_session=os.name == 'posix')
        while True:
            try:
                status = process.wait(timeout=interval)
                check_disk(target, max_target, min_free)
                return status
            except subprocess.TimeoutExpired:
                check_disk(target, max_target, min_free)
    except BaseException:
        if process is not None:
            stop(process)
        raise
    finally:
        signal.signal(signal.SIGTERM, previous)


@contextlib.contextmanager
def nested_lock(target):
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
                    check_disk(target)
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
                    check_disk(target)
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
    return json.loads(result.stdout) if result.returncode == 0 else None


def clean_generated(manifest, data, target, env):
    # Explicit opt-in only: callers own these throwaway compile/test packages.
    # Cargo clean ignores URL/version qualifiers, so never use this for dependencies
    # or runtime fixtures whose binaries must remain available after `cargo build`.
    if manifest.is_relative_to(ROOT) or not data:
        raise RuntimeError('generated cleanup requires a disposable manifest outside the checkout')
    packages = [p for p in data['packages']
                if Path(p['manifest_path']).resolve().is_relative_to(manifest.parent)]
    if not packages:
        raise RuntimeError('no test-owned packages identified for cleanup')
    for package in packages:
        subprocess.run(['cargo', 'clean', '--offline', '--manifest-path', str(manifest),
                        '--target-dir', str(target), '--package', package['name']],
                       env=env, check=True)


def main(args):
    nested = bool(args and args[0] == '--nested')
    if nested:
        args = args[1:]
    cleanup = bool(args and args[0] == '--clean-generated')
    if cleanup:
        args = args[1:]
    if not args:
        raise RuntimeError('provide Cargo arguments, e.g. test --all --workspace -- --test-threads=1')
    manifest = Path(option(args, '--manifest-path') or 'Cargo.toml').resolve()
    env = os.environ.copy()
    # Generated manifests are independent workspaces: parent profile tables alone
    # do not constrain their debug information or incremental caches.
    env.update(CARGO_INCREMENTAL='0', CARGO_PROFILE_DEV_DEBUG='0', CARGO_PROFILE_TEST_DEBUG='0')
    env.setdefault('CARGO_BUILD_JOBS', '2')
    explicit_target = option(args, '--target-dir') or env.get('CARGO_TARGET_DIR')
    if explicit_target:
        env['CARGO_TARGET_DIR'] = str(Path(explicit_target).resolve())
    # Probe before metadata too: metadata may update locks/download registry data.
    target = Path(env.get('CARGO_TARGET_DIR', ROOT / 'target'))
    target.mkdir(parents=True, exist_ok=True)
    check_disk(target)
    data = metadata(manifest, env)
    if data and not explicit_target:
        target = Path(data['target_directory'])
    env['CARGO_TARGET_DIR'] = str(target)
    context = nested_lock(target) if nested else contextlib.nullcontext()
    with context:
        try:
            return run(['cargo', *args], target, env)
        finally:
            if cleanup and data:
                clean_generated(manifest, data, target, env)


if __name__ == '__main__':
    try:
        sys.exit(main(sys.argv[1:]))
    except (RuntimeError, OSError, subprocess.SubprocessError) as error:
        print(f'blkit test build stopped: {error}', file=sys.stderr)
        sys.exit(1)
