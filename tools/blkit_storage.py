"""Build inventory for the shared BLKit target. Never stores Cargo arguments."""
import contextlib
import ctypes
import hashlib
import json
import math
import os
from pathlib import Path
import re
import select
import struct
import subprocess
import sys
import tempfile
import threading
import time
import tomllib

DAY = 86400
KEEP = 7 * DAY
SHORT_KEEP = 2 * DAY
VALIDATION = {'lint', 'features', 'docs'}
GIB = 1024**3
MAX_TARGET = 32 * GIB
UNIT = re.compile(r'[\w.-]+/[a-f0-9]{16}')
TAG = 'Signature: 8a477f597d28d172789f06886806bc55\n'
COMMANDS = {
    'full': 'test --all --workspace -- --test-threads=1',
    'local': 'nextest run --locked --workspace --profile local',
    'generated': 'test --locked -p blkit-transpiler --test generated -- --test-threads=1',
    'fast': ('test --locked -p blkit-transpiler --lib --test language -- --skip '
             'compiler::diagnostic_tests::many_invalid_declarations_bound_chumsky_errors_before_mapping'),
    'lint': 'clippy --workspace --all-targets --all-features --locked -- -D warnings',
    'features': 'hack check --locked -p blkit-core --lib --each-feature --message-format=short',
    'docs': 'doc --workspace --all-features --no-deps --locked',
}


def gib_override(name, default):
    raw = os.environ.get(name)
    if raw is None:
        return default
    try:
        amount = int(raw)
    except ValueError:
        amount = 0
    if amount <= 0 or not raw.isascii() or not raw.isdecimal():
        raise RuntimeError(f'{name} must be a positive whole number of GiB')
    return amount * GIB


def operation(args):
    for name, command in COMMANDS.items():
        if args == command.split():
            return name
    return args[0] if args[0] in ('test', 'check', 'clippy', 'build', 'nextest', 'doc') else 'other'


def directory(target):
    folder = target / '.blkit-storage'
    if folder.resolve() != folder or folder.is_symlink():
        raise RuntimeError('unsafe storage inventory path')
    folder.mkdir(mode=0o700, exist_ok=True)
    if folder.stat().st_uid != os.getuid():
        raise RuntimeError('foreign storage inventory')
    return folder


class Busy(RuntimeError):
    pass


@contextlib.contextmanager
def guard(target):
    """Serialize the monitor, interrupted-run recovery and explicit retirement."""
    import fcntl
    fd = os.open(directory(target) / 'active', os.O_RDWR | os.O_CREAT | os.O_NOFOLLOW, 0o600)
    try:
        try:
            fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError as error:
            raise Busy('another BLKit build or cleanup is active') from error
        yield
    finally:
        os.close(fd)


def write_json(path, value):
    with tempfile.NamedTemporaryFile(dir=path.parent, mode='w', delete=False) as tmp:
        json.dump(value, tmp, separators=(',', ':'))
    os.replace(tmp.name, path)


def history(target):
    folder = directory(target)
    result = {}
    for file in folder.glob('*.json'):
        if file.is_symlink() or not file.is_file() or file.stat().st_uid != os.getuid():
            raise RuntimeError('untrusted build history')
        info = json.loads(file.read_text())
        if (not isinstance(info, dict) or type(info.get('ok')) is not bool
                or not isinstance(info.get('seen'), dict)
                or any(not UNIT.fullmatch(u) or not math.isfinite(t) for u, t in info['seen'].items())):
            raise ValueError('invalid build history')
        for key in ('latest', 'previous'):
            run = info.get(key)
            if run is not None and (not isinstance(run, dict) or not isinstance(run['units'], list)
                                    or not all(UNIT.fullmatch(u) for u in run['units'])
                                    or not math.isfinite(run['time']) or not isinstance(run['lock'], str)
                                    or type(run['growth']) is not int or run['growth'] < 0
                                    or ('peak' in run and (type(run['peak']) is not int
                                                          or run['peak'] < run['growth']))):
                raise ValueError('invalid build history')
        if info['ok'] and (not info.get('latest') or not set(info['latest']['units']) <= info['seen'].keys()):
            raise ValueError('inconsistent build history')
        result[file.stem] = info
    return result


def lock_id(root):
    digest = hashlib.sha256((root / 'Cargo.lock').read_bytes())
    manifest = root / 'Cargo.toml'
    if manifest.exists():
        data = manifest.read_bytes()
        digest.update(data)
        for member in tomllib.loads(data.decode())['workspace']['members']:
            digest.update((root / member / 'Cargo.toml').read_bytes())
    return digest.hexdigest()


def confirmed(root, name, info):
    run = info.get('latest')
    return bool(name in COMMANDS and run and info['ok'] and run['units']
                and 0 <= time.time() - run['time'] < KEEP and run['lock'] == lock_id(root))


def protected(runs):
    keep = set()
    now = time.time()
    for name, info in runs.items():
        lifetime = KEEP if name in COMMANDS else SHORT_KEEP
        # A one-off invocation must not pin its last successful build forever.
        if name in COMMANDS and (latest := info.get('latest')):
            keep.update(latest['units'])
        keep.update(unit for unit, last in info['seen'].items() if now - last < lifetime)
    return keep


def record(target, root, name, units, status, growth, *, start_size=None, possible=()):
    now = time.time()
    info = history(target).get(name, {'seen': {}})
    info['seen'] = {u: t for u, t in info['seen'].items() if now - t < KEEP}
    info['seen'].update(dict.fromkeys(possible, now))
    info['seen'].update(dict.fromkeys(units, now))
    info['ok'] = status == 0 and bool(units)
    if info['ok']:
        info['previous'] = info.get('latest')
        info['latest'] = dict(time=now, lock=lock_id(root), growth=growth, units=sorted(units))
        if start_size is not None:
            info['latest']['peak'] = start_size + growth
    write_json(directory(target) / (name + '.json'), info)


def fingerprints(build):
    return {p.parent.relative_to(build).as_posix(): p for p in build.glob('*/*/fingerprint')
            if UNIT.fullmatch(p.parent.relative_to(build).as_posix()) and not p.is_symlink()}


def observe(fd, folders):
    # IN_OPEN and IN_CLOSE_WRITE on Cargo's per-unit fingerprint files.
    libc = ctypes.CDLL(None, use_errno=True)
    watchers = {}
    for unit, folder in folders.items():
        wd = libc.inotify_add_watch(fd, os.fsencode(folder), 32 | 8 | 0x02000000)
        if wd < 0:
            raise OSError(ctypes.get_errno(), 'cannot watch Cargo fingerprints')
        watchers[wd] = unit
    return watchers


class Usage:
    fd = None
    status = None
    growth = 0

    def __init__(self):
        self.used = set()
        self.possible = set()
        self.reports = None
        self.lost = False
        self.done = threading.Event()

    def finish(self, status, growth):
        self.status = status
        self.growth = growth

    def collect(self):
        # Cargo and the disk guard can open thousands of files during one
        # space sample. Drain independently of the sampling interval.
        poll = select.poll()
        poll.register(self.fd, select.POLLIN)
        while not self.lost:
            finished = self.done.is_set()
            try:
                data = os.read(self.fd, 256 * 1024)
            except BlockingIOError:
                if finished:
                    return
                poll.poll(50)
                continue
            except OSError:
                self.lost = True
                return
            offset = 0
            while offset < len(data):
                wd, mask, _, length = struct.unpack_from('iIII', data, offset)
                offset += 16 + length
                if mask & 0x4000:  # IN_Q_OVERFLOW
                    self.lost = True
                if length and wd in self.watchers:
                    self.used.add(self.watchers[wd])


@contextlib.contextmanager
def linux_monitor(usage, before):
    from concurrent.futures import ThreadPoolExecutor
    try:
        flags = os.O_CLOEXEC | os.O_NONBLOCK
        usage.fd = ctypes.CDLL(None, use_errno=True).inotify_init1(flags)
        if usage.fd < 0:
            usage.fd = None
            raise OSError('cannot initialise inotify')
        usage.watchers = observe(usage.fd, before)
    except OSError as error:
        usage.lost = True
        print(f'storage observation unavailable: {error}', file=sys.stderr)
    with ThreadPoolExecutor(max_workers=1) as pool:
        collector = None if usage.lost else pool.submit(usage.collect)
        try:
            yield usage
        finally:
            usage.done.set()
            if collector:
                try:
                    collector.result()
                except Exception as error:
                    usage.lost = True
                    print(f'storage collector failed: {error}', file=sys.stderr)


@contextlib.contextmanager
def tracking(target, root, args, *, start_size=None):
    if sys.platform == 'darwin':
        from blkit_cargo_messages import merge, supported
        if not supported(args):
            yield None
            return
    usage = Usage()
    build = target / 'debug/build'
    name = operation(args)
    folder = directory(target)
    # A crash (including SIGKILL) must not leave an earlier pass current.
    marker = folder / (name + '.incomplete')
    write_json(marker, {})
    try:
        before = fingerprints(build)
    except OSError as error:
        print(f'storage observation unavailable: {error}', file=sys.stderr)
        yield None
        return
    reports = None
    try:
        if sys.platform == 'darwin':
            reports = tempfile.TemporaryDirectory(dir=folder, prefix='reports-')
            usage.reports = Path(reports.name)
            yield usage
        else:
            with linux_monitor(usage, before):
                yield usage
    finally:
        try:
            after = fingerprints(build)
            created = after.keys() - before.keys()
            if reports:
                merge(usage, after)
                usage.possible.update(created)
            else:
                usage.used.update(created)
            if usage.lost:
                print(f'storage observation incomplete for {name}, retirement deferred', file=sys.stderr)
                usage.possible.update(usage.used)
            used = usage.used & after.keys() if not usage.lost else set()
            record(target, root, name, used, usage.status, usage.growth, start_size=start_size,
                   possible=usage.possible & after.keys())
            if not usage.lost:
                marker.unlink()
        except (OSError, ValueError, TypeError, KeyError) as error:
            print(f'storage observation incomplete: {error}', file=sys.stderr)
        finally:
            if reports:
                reports.cleanup()
            if usage.fd is not None:
                os.close(usage.fd)


def fixture_name(scratch, manifest):
    if (not re.fullmatch(r'run-[\w-]+', scratch.name) or manifest.name != 'Cargo.toml'
            or not manifest.is_relative_to(scratch) or manifest.resolve() != manifest
            or not manifest.is_file() or manifest.stat().st_uid != os.getuid()):
        return None
    name = tomllib.loads(manifest.read_text()).get('package', {}).get('name', '')
    project = manifest.parent
    if project.name == '.blkit':
        project = project.parent
        if project.parent != scratch or not re.fullmatch(r'\w+_\d+_[a-zA-Z0-9]{6}', project.name):
            return None
        if name == project.name or (project.name.startswith('blkit_project_') and
                                    re.fullmatch(r'orders_fixture_\d+_\d+', name)):
            return name
    if (project.parent == scratch and re.fullmatch(r'blkit_generated_\d+_\d+', name)
            and project.name.startswith(name + '_')):
        return name
    return None


def fixture_digest(manifest, name):
    digest = hashlib.sha256(manifest.read_bytes())
    api = manifest.parent / 'api/Cargo.toml'
    if os.path.lexists(api):
        if (api.resolve() != api or api.stat().st_uid != os.getuid()
                or tomllib.loads(api.read_text())['package']['name'] != name + '-api'):
            raise ValueError('unexpected fixture API package')
        digest.update(api.read_bytes())
    return digest.hexdigest()


def register(target, scratch, manifest):
    if scratch.parent != target / 'blkit-tmp' or not manifest.is_relative_to(scratch):
        return
    try:
        name = fixture_name(scratch, manifest)
        if not name or any((target / 'debug/build' / n).exists() for n in (name, name + '-api')):
            return
        marker = manifest.parent / '.blkit-disposable'
        if not marker.exists():
            write_json(marker, dict(name=name, digest=fixture_digest(manifest, name),
                                    owner=os.getppid()))
    except (OSError, ValueError, KeyError, TypeError):
        return  # Cargo will report invalid manifests itself.


def unregister(target, manifest):
    if manifest.is_relative_to(target / 'blkit-tmp'):
        (manifest.parent / '.blkit-disposable').unlink(missing_ok=True)


def owner_alive(pid):
    if sys.platform == 'darwin':
        try:
            os.kill(pid, 0)
        except ProcessLookupError:
            return False
        except (PermissionError, OverflowError):
            pass  # An unknown owner cannot be presumed dead.
        return True
    return Path('/proc', str(pid)).exists()


def pending(target, *, abandoned=False):
    tmp = target / 'blkit-tmp'
    for pattern in ('run-*/*/.blkit/.blkit-disposable', 'run-*/*/.blkit-disposable'):
        for marker in tmp.glob(pattern):
            try:
                if marker.resolve() != marker or not marker.is_file() or marker.stat().st_uid != os.getuid():
                    continue
                manifest = marker.with_name('Cargo.toml')
                scratch = tmp / marker.relative_to(tmp).parts[0]
                name = fixture_name(scratch, manifest)
                data = json.loads(marker.read_text())
                owner = data['owner']
                if (name and data['name'] == name and type(owner) is int and owner > 0
                        and (not abandoned or not owner_alive(owner))
                        and data['digest'] == fixture_digest(manifest, name)):
                    yield manifest, name
            except (OSError, ValueError, KeyError, TypeError):
                continue


def recover(target):
    """Run under guard before a new top-level build, never during nested work."""
    import fcntl
    if not any(pending(target, abandoned=True)):
        return
    fd = os.open(target / '.blkit-test-build.lock', os.O_RDWR | os.O_CREAT | os.O_NOFOLLOW, 0o600)
    with os.fdopen(fd, 'rb'):
        fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
        ensure_idle(target)
        release_abandoned(target)


def darwin_idle(target):
    # comm omits arguments. Inspect working directories only for build tools.
    listing = subprocess.check_output(['/bin/ps', '-axww', '-o', 'pid=,stat=,comm='])
    if not listing.strip():
        raise RuntimeError('cannot inspect active processes')
    for line in listing.splitlines():
        pid, state, command = line.split(None, 2)
        if state.startswith(b'Z'):
            continue
        exe = Path(os.fsdecode(command))
        if exe.is_relative_to(target):
            raise RuntimeError(f'build or test still running: {exe}')
        if exe.name not in ('cargo', 'rustc', 'cargo-nextest'):
            continue
        cwd = subprocess.run(['/usr/sbin/lsof', '-nP', '-a', '-p', pid, '-d', 'cwd', '-Fn'],
                             capture_output=True)
        paths = [Path(os.fsdecode(row[1:])) for row in cwd.stdout.splitlines() if row.startswith(b'n/')]
        if cwd.returncode or len(paths) != 1:
            if owner_alive(int(pid)):
                raise RuntimeError(f'cannot inspect working directory of {exe.name}')
        elif paths[0].resolve().is_relative_to(target.parent):
            raise RuntimeError(f'build or test still running: {exe}')


def ensure_idle(target):
    if sys.platform == 'darwin':
        return darwin_idle(target)
    for proc in Path('/proc').glob('[0-9]*'):
        try:
            exe = (proc / 'exe').readlink()
            building = (exe.name in ('cargo', 'rustc', 'cargo-nextest')
                        and (proc / 'cwd').readlink().is_relative_to(target.parent))
        except (FileNotFoundError, PermissionError, ProcessLookupError):
            continue
        if exe.is_relative_to(target) or building:
            raise RuntimeError(f'build or test still running: {exe}')


def release_abandoned(target):
    for manifest, name in pending(target, abandoned=True):
        tag = target / 'CACHEDIR.TAG'
        build = target / 'debug/build'
        if (tag.resolve() != tag or not tag.read_text().startswith(TAG) or build.resolve() != build
                or any((build / n).is_symlink() for n in (name, name + '-api'))):
            raise RuntimeError('refusing recovery outside Cargo target')
        names = [name]
        api = manifest.parent / 'api/Cargo.toml'
        if api.exists():
            names.append(name + '-api')
        # Package names include a fixture-specific suffix. Preserve scratch, logs,
        # dependencies and all non-dev profiles. Cargo owns the output layout.
        command = ['cargo', 'clean', '--offline', '--quiet', '--profile', 'dev',
                   '--manifest-path', str(manifest), '--target-dir', str(target)]
        for package in names:
            command.extend(['--package', package])
        if subprocess.run(command, capture_output=True, cwd=Path(__file__).resolve().parents[1]).returncode == 0:
            unregister(target, manifest)
            print(f'recovered interrupted fixture {name}', file=sys.stderr)
        else:
            print(f'could not release interrupted fixture {name}', file=sys.stderr)


def preflight(target, args, used, maximum, warning):
    name = operation(args)
    try:
        info = history(target).get(name, {})
        growth = max((r['growth'] for r in (info.get('latest'), info.get('previous')) if r), default=0)
    except (OSError, ValueError, KeyError, TypeError):
        print('storage history unavailable, check just storage-report', file=sys.stderr)
        return
    remaining = maximum - used
    if used >= warning or growth > remaining:
        estimate = f'previous growth {growth/GIB:.2f} GiB' if growth else 'growth unknown'
        print(f'storage: {name}, {remaining/GIB:.2f} GiB headroom, {estimate}. '
              'Inspect with just storage-report.', file=sys.stderr)
