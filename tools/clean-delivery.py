"""Preview or retire BLKit-owned artifacts in the primary Cargo target."""
import argparse
import contextlib
import json
import os
from pathlib import Path
import re
import stat
import struct
import subprocess
import sys
import time
import tomllib

import blkit_storage as storage

ROOT = Path(__file__).resolve().parents[1]
PACKAGES = {
    'blkit-core': 'crates/blkit-core',
    'blkit-cli': 'crates/blkit-cli',
    'blkit-transpiler': 'crates/blkit-transpiler',
    'blkit-dev-harness': 'tools/dev-harness',
    'blkit-test-containers': 'tools/test-containers',
}


def owned(path):
    if path.resolve() != path:
        return False
    try:
        info = path.lstat()
    except FileNotFoundError:
        return False
    return stat.S_ISREG(info.st_mode) and info.st_nlink == 1 and info.st_uid == os.getuid()


DYLIB = '.dylib' if sys.platform == 'darwin' else '.so'


def matches(path, magic):
    with path.open('rb') as binary:
        if isinstance(magic, bytes):
            return binary.read(len(magic)) == magic
        if sys.platform == 'darwin':
            # The pinned Darwin target emits thin little-endian arm64 images.
            header = binary.read(32)
            if len(header) != 32:
                return False
            tag, cpu, _, kind = struct.unpack_from('<4I', header)
            return (tag == 0xfeedfacf and cpu == 0x100000c
                    and kind == {'object': 1, 'executable': 2, 'library': 6}[magic])
        return binary.read(4) == b'\x7fELF'


def artifact(path, magic):
    return owned(path) and matches(path, magic)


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
        storage.ensure_idle(target)
        yield


def passed_tests(root, log, *, unfiltered=False):
    if log is None:
        return {}
    text = log.read_text()
    if ('test result: FAILED' in text or 'blkit test target peak:' not in text or
            not re.search(r'(?m)^cargo-test-exit=0(?: [^\n]*)?\s*\Z', text)):
        raise RuntimeError('expected a completed passing workspace test log')
    passed = {}
    pending = None
    for line in text.splitlines():
        if line.startswith('     Running '):
            pending = None
            match = re.fullmatch(r'     Running (tests/(\w+)\.rs|unittests src/lib\.rs) \((.+)\)', line)
            if not match:
                continue
            path = root / match[3]
            if not path.is_relative_to(root / 'target/debug/build'):
                continue
            if match[2] and path.name.startswith(match[2] + '-'):
                pending, kind = path, 'integration-test'
            elif not match[2] and unfiltered:
                pending, kind = path, 'lib'
        elif pending and line.startswith('test result: ok. '):
            if (re.match(r'test result: ok\. [1-9]\d* passed; 0 failed', line)
                    and (not unfiltered or '; 0 filtered out' in line)
                    and owned(pending) and pending.stat().st_mtime_ns <= log.stat().st_mtime_ns):
                passed[pending] = kind
            pending = None
    if not passed:
        raise RuntimeError('no current tests in log')
    return passed


def removed_tree(root, registered, source, package):
    suffix = f'/{package}/src/lib.rs'
    if not source.endswith(suffix):
        return False
    tree = Path(source.removesuffix(suffix))
    if tree.parent != root / '.worktree' or not re.fullmatch(r'[\w-]+', tree.name):
        return False
    return tree not in registered and not os.path.lexists(tree)


def test_configuration(path, kind):
    """Compare compiler inputs, allowing only dependency and dep-info changes."""
    name = path.name.rsplit('-', 1)[0]
    stamp = path.parent.parent / 'fingerprint' / f'test-{kind}-{name}'
    return configuration(stamp)


def configuration(stamp):
    record = stamp.with_suffix('.json')
    if not owned(stamp) or not owned(record):
        return None
    try:
        if not re.fullmatch('[0-9a-f]{16}', stamp.read_text()):
            return None
        data = json.loads(record.read_text())
    except (ValueError, OSError):
        return None
    required = {'rustc', 'features', 'declared_features', 'target', 'profile', 'path',
                'rustflags', 'config', 'compile_kind', 'deps', 'local'}
    if not isinstance(data, dict) or data.keys() != required:
        return None
    if (any(type(data[k]) is not int for k in ('rustc', 'target', 'profile', 'path', 'config', 'compile_kind'))
            or any(not isinstance(data[k], list) for k in ('rustflags', 'deps', 'local'))
            or any(not isinstance(flag, str) for flag in data['rustflags'])):
        return None
    for key in ('features', 'declared_features'):
        try:
            items = json.loads(data[key])
        except (ValueError, TypeError):
            return None
        if not isinstance(items, list) or not all(isinstance(s, str) for s in items):
            return None
        data[key] = set(items)
    if not data['features'] <= data['declared_features']:
        return None
    return {k: v for k, v in data.items() if k not in ('deps', 'local')}


def superseded(old, current, registered, package):
    if old is None or current is None:
        return False
    if old == current:
        return True
    # A newly declared feature changes every fingerprint for this package.
    # Only accept a strict extension confirmed by every registered worktree.
    if any(old[k] != current[k] for k in old if k not in ('features', 'declared_features')):
        return False
    after = current['declared_features']
    if not (old['declared_features'] < after and old['features'] <= current['features']):
        return False
    try:
        for tree in registered:
            manifest = tree / package / 'Cargo.toml'
            if not owned(manifest):
                return False
            features = tomllib.loads(manifest.read_text()).get('features')
            if not isinstance(features, dict) or after != features.keys():
                return False
    except (ValueError, TypeError, OSError):
        return False
    return True


def candidates(root, registered, passed, *, superseded_tests=False):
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
                    if (not superseded_tests and removed_tree(root, registered, source, package)
                            and artifact(path, magic)):
                        yield path, source
                elif (passed and path == dep.with_suffix('') and os.access(path, os.X_OK)
                      and artifact(path, 'executable')):
                    if source == f'{package}/tests/{name}.rs':
                        tests.setdefault((package, name, 'integration-test'), set()).add(path)
                    elif (superseded_tests and source == f'{package}/src/lib.rs'
                          and name == crate.replace('-', '_')):
                        tests.setdefault((package, name, 'lib'), set()).add(path)
    for (package, _, kind), paths in tests.items():
        verified = {p for p in paths if passed.get(p) == kind}
        if len(verified) != 1:
            continue
        current = verified.pop()
        config = test_configuration(current, kind) if superseded_tests else None
        for path in paths - passed.keys():
            if path.stat().st_mtime_ns >= current.stat().st_mtime_ns:
                continue
            if superseded_tests:
                if not superseded(test_configuration(path, kind), config, registered, package):
                    continue
            elif path.stat().st_mtime >= cutoff:
                continue
            yield path, f'replaced by {current.name}'


def clean(root, registered, log, apply, *, superseded_tests=False):
    target = root / 'target'
    tag = target / 'CACHEDIR.TAG'
    if not owned(tag) or not tag.read_text().startswith('Signature: 8a477f597d28d172789f06886806bc55\n'):
        raise RuntimeError('expected a Cargo-managed target in the primary checkout')
    if superseded_tests and not log:
        raise RuntimeError('--superseded-tests requires --test-log')
    if log and registered != {root} and not superseded_tests:
        raise RuntimeError('omit --test-log while another worktree shares the target')
    with storage.guard(target), idle(target) if apply else contextlib.nullcontext():
        protected = storage.protected(storage.history(target))
        passed = passed_tests(root, log, unfiltered=superseded_tests)
        plan = {p: reason for p, reason in candidates(root, registered, passed, superseded_tests=superseded_tests)
                if p.parents[1].relative_to(target / 'debug/build').as_posix() not in protected}
        total = 0
        for path, reason in sorted(plan.items()):
            size = path.stat().st_blocks * 512
            print(f'{size:12}  {path.relative_to(root)}  {reason}')
            if apply:
                path.unlink()
            total += size
        action = 'retired' if apply else 'would retire'
        print(f'{action} {len(plan)} files ({total / 1024**3:.3f} GiB)')



def outputs(unit, registry):
    """Recognise only rustc outputs with a matching Cargo unit and source."""
    crate, key = unit.parts[-2:]
    records = list((unit/'fingerprint').glob('*.json'))
    if len(records) != 1 or not re.fullmatch('[0-9a-f]{16}', key):
        return
    record = records[0]
    kind = re.fullmatch(r'(lib|bin|test-lib|test-bin|test-integration-test|test-example)-([\w-]+)',
                        record.stem)
    if not kind or not (config := configuration(record.with_suffix(''))):
        return
    role, name = kind.groups()
    stem = name.replace('-', '_')
    package = PACKAGES.get(crate)
    if (not package and role != 'lib') or (package and role in ('lib', 'test-lib')
                                          and stem != crate.replace('-', '_')):
        return
    for dep in (unit/'out').glob('*.d'):
        if dep.stem not in (stem, f'{stem}-{key}') or not owned(dep):
            continue
        for line in dep.read_text(errors='replace').splitlines():
            target, sep, inputs = line.partition(': ')
            if not sep:
                continue
            path = Path(target)
            if path.parent != dep.parent:
                continue
            magic = {'.rlib': b'!<arch>\n', '.a': b'!<arch>\n', '.rmeta': b'rust\0',
                     DYLIB: 'library', '': 'executable'}.get(path.suffix)
            if (not magic or path.stem != ('lib' if path.suffix else '') + dep.stem
                    or (role == 'lib' and not path.suffix)
                    or (role != 'lib' and path.suffix not in ('', '.rmeta'))
                    or path.resolve() != path or not path.is_file() or path.stat().st_uid != os.getuid()):
                continue
            source = Path(inputs.split(' ', 1)[0])
            version = None
            if package:
                expected = {'lib': 'src/lib.rs', 'test-lib': 'src/lib.rs',
                            'test-integration-test': f'tests/{name}.rs',
                            'test-example': f'examples/{name}.rs'}.get(role)
                if role in ('bin', 'test-bin'):
                    expected = 'src/main.rs' if crate == 'blkit-cli' else f'src/bin/{name}.rs'
                if source != Path(package)/expected:
                    continue
            else:
                if not source.is_absolute() or '..' in source.parts or not source.is_file():
                    continue
                # Cargo dep-info can use a home directory alias (e.g. /home on Fedora).
                if not source.is_relative_to(registry):
                    if not source.is_relative_to(registry.resolve()):
                        continue
                    parts = source.relative_to(registry.resolve()).parts
                else:
                    parts = source.relative_to(registry).parts
                if (len(parts) < 3 or not re.fullmatch(r'index\.crates\.io-[0-9a-f]+', parts[0])
                        or not re.fullmatch(re.escape(crate) + r'-\d+\.\d+\.\d+(?:[-+][\w.+-]+)?', parts[1])
                        or source.resolve() != registry.resolve().joinpath(*parts)):
                    continue
                version = parts[1]
            if not matches(path, magic):
                continue
            identity = (crate, role, name, path.suffix)
            yield identity, path, version, config


def unit_configuration(unit):
    for stamp in (unit/'fingerprint').glob('*.json'):
        if config := configuration(stamp.with_suffix('')):
            return config


def validation_outputs(target, runs, registry, locked):
    """Opt-in expiry of check-only metadata. Never retire a linked library."""
    cutoff = time.time() - storage.SHORT_KEEP
    used = set()
    checked = {}
    for name, info in runs.items():
        if name in storage.VALIDATION:
            run = info['latest']
            for key in run['units']:
                checked[key] = max(checked.get(key, 0), run['time'])
        else:
            for slot in ('latest', 'previous'):
                if run := info.get(slot):
                    used.update(run['units'])
        used.update(key for key, stamp in info['seen'].items()
                    if name not in storage.VALIDATION or stamp >= cutoff)
    plan = {}
    for key in checked.keys() - used:
        unit = target/'debug/build'/key
        if checked[key] >= cutoff or any(p.suffix not in ('.rmeta', '.d') for p in (unit/'out').glob('*')):
            continue
        for identity, path, version, _ in outputs(unit, registry):
            if (identity[1] == 'lib' and path.suffix == '.rmeta' and owned(path)
                    and (not version or version in locked)
                    and max(path.stat().st_mtime, path.stat().st_ctime) <= checked[key]):
                plan[path] = 'validation-only metadata unused for two days'
    return plan


def replacement_candidates(root, identity, replacements):
    """Match exact targets first, then test modules compiled into a suite."""
    for candidate in replacements.get(identity, ()):
        yield candidate, False
    crate, role, name, suffix = identity
    if role != 'test-integration-test' or suffix:
        return
    tests = Path(PACKAGES[crate])/'tests'
    if os.path.lexists(root/tests/f'{name}.rs'):
        return
    for (package, kind, suite, ext), candidates in replacements.items():
        if (package, kind, ext) != (crate, role, suffix) or suite == name:
            continue
        module = tests/suite/f'{name}.rs'
        if not owned(root/module):
            continue
        for candidate in candidates:
            binary = candidate[-1]
            dep = binary.with_suffix('.d')
            if not owned(dep):
                continue
            for line in dep.read_text(errors='replace').splitlines():
                output, _, inputs = line.partition(': ')
                if (output == str(binary) and inputs.startswith(f'{tests}/{suite}.rs ')
                        and str(module) in inputs.split()):
                    yield candidate, True
                    break


def retirement(root, registered, runs, *, retire_config=None, test_profile=None, validation=False):
    """Absence from a run never authorises removal on its own."""
    target = root/'target'
    if registered != {root}:
        return {}, 'another worktree is registered'
    incomplete = sorted(p.stem for p in storage.directory(target).glob('*.incomplete'))
    if incomplete:
        return {}, 'incomplete observations for ' + ', '.join(incomplete)
    missing = [op for op in storage.COMMANDS if not storage.confirmed(root, op, runs.get(op, {}))]
    if missing:
        return {}, 'need recent passing runs for ' + ', '.join(missing)
    locked = {item['name'] + '-' + item['version']
              for item in tomllib.loads((root/'Cargo.lock').read_text())['package']}
    registry = Path(os.environ.get('CARGO_HOME', Path.home()/'.cargo')).absolute()/'registry/src'
    if validation:
        return validation_outputs(target, runs, registry, locked), None
    protected = storage.protected(runs)
    verified = {}
    for op in storage.COMMANDS:
        run = runs[op]['latest']
        for unit in run['units']:
            verified[unit] = max(verified.get(unit, 0), run['time'])
    if retire_config is not None or test_profile is not None:
        for key in verified:
            config = unit_configuration(target/'debug/build'/key)
            if config and config['config'] == retire_config:
                return {}, f'configuration {retire_config} is still in use by {key}'
            if config and config['profile'] == test_profile:
                return {}, f'profile {test_profile} is still in use by {key}'
    replacements = {}
    old = []
    cutoff = time.time() - storage.DAY
    for unit in sorted((target/'debug/build').glob('*/*')):
        key = '/'.join(unit.parts[-2:])
        if key not in verified and key in protected:
            continue
        for identity, path, version, config in outputs(unit, registry):
            modified = path.stat().st_mtime
            if key in verified:
                if (modified <= verified[key] and (not version or version in locked)):
                    replacements.setdefault(identity, []).append((key, config, verified[key], version, path))
            elif (modified < cutoff and owned(path)
                  and (retire_config is None or config['config'] == retire_config)):
                old.append((identity, path, version, config, modified))
    plan = {}
    full = runs['full']['latest']
    passed = set(full['units'])
    for identity, path, version, config, modified in old:
        if test_profile is not None and (config['profile'] != test_profile or identity[3]
                                         or not identity[1].startswith('test-')):
            continue
        for candidate, moved in replacement_candidates(root, identity, replacements):
            replacement, other, checked, current_version, binary = candidate
            if checked <= modified:
                continue
            if moved or test_profile is not None:
                if (retire_config is not None or replacement not in passed
                        or not modified < binary.stat().st_mtime <= full['time']):
                    continue
                allowed = {'target', 'path'} if moved else set()
                if test_profile is not None:
                    allowed.add('profile')
                if any(config[k] != other[k] for k in config if k not in allowed):
                    continue
                reason = f'test superseded by {binary.name}'
            elif retire_config is not None:
                # A migration may change only Cargo's configuration hash.
                if (version != current_version or other['config'] == retire_config
                        or config != {**other, 'config': retire_config}):
                    continue
                reason = f'configuration {retire_config} replaced by {other["config"]}'
            elif version and version not in locked:
                # Across versions the crate target, features and path may all change.
                if any(config[k] != other[k] for k in ('rustc','profile','rustflags','config','compile_kind')):
                    continue
                reason = 'obsolete ' + version
            elif version != current_version:
                continue
            elif config == other or (not version and superseded(config, other, registered, PACKAGES[identity[0]])):
                reason = 'superseded'
            else:
                continue
            plan[path] = f'{reason}, verified {replacement}'
            break
    return plan, None


TOOL_DIRS = {'llvm-cov-target': 'coverage', 'miri': 'Miri', 'semver-checks': 'semver',
             'zig-cache': 'Zig'}


def tool_name(relative):
    parts = relative.parts
    if not parts:
        return None
    if len(parts) >= 2 and parts[1] == 'browser' and re.fullmatch(r'delivery\.[\w-]+', parts[0]):
        return 'browser'
    return TOOL_DIRS.get(parts[0])


def tool_outputs(target, *, locks=None):
    """Only regenerable files, never entire delivery or tool directories."""
    cutoff = time.time() - storage.KEEP

    def expired(path):
        # Downloads may preserve a much older modification time.
        info = path.stat()
        return max(info.st_mtime, info.st_ctime) < cutoff

    plan = {}
    registry = Path(os.environ.get('CARGO_HOME', Path.home()/'.cargo')).absolute()/'registry/src'
    for name in ('llvm-cov-target', 'miri'):
        folder = target/name
        if not artifact(folder/'CACHEDIR.TAG', storage.TAG.encode()):
            continue
        builds = [folder/'debug/build']
        if name == 'miri':
            builds.extend(folder.glob('*-*-*/debug/build'))
        for build in builds:
            if not build.is_dir() or build.resolve() != build:
                continue
            if locks is not None:
                # Direct Cargo builds in these directories have their own locks.
                locks.enter_context(idle(build.parent.parent))
            for unit in build.glob('*/*'):
                for _, path, _, _ in outputs(unit, registry):
                    if owned(path) and expired(path):
                        plan[path] = TOOL_DIRS[name] + ' build output'
    for path in (target/'zig-cache/o').glob('*/*.o'):
        if (re.fullmatch('[0-9a-f]{32}', path.parent.name)
                and artifact(path, 'object') and expired(path)):
            plan[path] = 'legacy Zig object'
    for folder in target.glob('delivery.*/browser'):
        if tool_name(folder.relative_to(target)) != 'browser':
            continue
        libraries = ('libEGL', 'libGLESv2', 'libvk_swiftshader')
        vulkan = 'libvulkan.1.dylib' if sys.platform == 'darwin' else 'libvulkan.so.1'
        for name in ('chromium', vulkan, *(lib + DYLIB for lib in libraries)):
            path = folder/name
            if artifact(path, 'executable' if name == 'chromium' else 'library') and expired(path):
                plan[path] = 'browser runtime'
    return plan


def inventory(target):
    """Account for hard-linked final binaries in their Cargo units first."""
    totals = {}
    links = {}
    build = target/'debug/build'
    for base, dirs, files in os.walk(target):
        here = Path(base)
        if here.is_relative_to(build) and len(here.relative_to(build).parts) >= 2:
            unit = '/'.join(here.relative_to(build).parts[:2])
        else:
            unit = tool_name(here.relative_to(target))
        for name in files:
            try:
                item = (here/name).lstat()
            except FileNotFoundError:
                continue
            identity = (item.st_dev, item.st_ino)
            if item.st_nlink > 1:
                if identity not in links or (unit and storage.UNIT.fullmatch(unit)):
                    links[identity] = (unit, item.st_blocks * 512)
                continue
            totals[unit] = totals.get(unit, 0) + item.st_blocks * 512
    for unit, size in links.values():
        totals[unit] = totals.get(unit, 0) + size
    return totals


def benchmark(root, runs, totals, baseline=None):
    """Count each Cargo unit once, including units shared by several suites."""
    active = set()
    suites = {}
    for name in storage.COMMANDS:
        info = runs.get(name, {})
        if run := info.get('latest'):
            active.update(run['units'])
            suites[name] = dict(bytes=sum(totals.get(u, 0) for u in run['units']),
                                peak_bytes=run.get('peak'), time=run['time'],
                                confirmed=storage.confirmed(root, name, info))
    variants = {}
    historical = 0
    for key, size in totals.items():
        if not key or not storage.UNIT.fullmatch(key):
            continue
        if key not in active:
            historical += size
            continue
        crate = key.split('/')[0]
        directory = root/'target/debug/build'/key
        if crate in PACKAGES or not any((directory/'fingerprint').glob('lib-*.json')):
            continue
        if not any(p.suffix in ('.rlib', '.rmeta', DYLIB) for p in (directory/'out').glob('lib*')):
            continue
        row = variants.setdefault(crate, dict(units=0, bytes=0))
        row['units'] += 1
        row['bytes'] += size
    peaks = [s['peak_bytes'] for s in suites.values() if s['peak_bytes'] is not None]
    result = dict(version=1, time=time.time(), target_bytes=sum(totals.values()),
                  verification_bytes=sum(totals.get(u, 0) for u in active),
                  historical_bytes=historical, peak_bytes=max(peaks, default=None),
                  suites=suites, variants={k: v for k, v in variants.items() if v['units'] > 1})
    if baseline is not None:
        if baseline.get('version') != 1:
            raise ValueError('unsupported storage benchmark version')
        result['delta'] = {k: result[k] - baseline[k] for k in
                           ('target_bytes', 'verification_bytes', 'historical_bytes', 'peak_bytes')
                           if result[k] is not None and baseline[k] is not None}
    return result


def storage_command(root, registered, *, apply, report, details=False, retire_config=None, tooling=False,
                    measure=False, baseline=None, test_profile=None, validation=False):
    target = root/'target'
    tag = target/'CACHEDIR.TAG'
    if report and not target.exists():
        print('No shared target yet')
        return
    if not owned(tag) or not tag.read_text().startswith(storage.TAG):
        raise RuntimeError('expected a Cargo-managed target in the primary checkout')
    maximum = storage.gib_override('BLKIT_TEST_MAX_TARGET_GIB', storage.MAX_TARGET)
    with contextlib.ExitStack() as stack:
        try:
            stack.enter_context(storage.guard(target))
        except storage.Busy:
            if not report:
                raise
            # Reading fingerprints would taint the active build's observations.
            used = sum(inventory(target).values())
            print(f'Shared target             {used / storage.GIB:7.3f} GiB')
            print(f'Available headroom        {(maximum-used) / storage.GIB:7.3f} GiB')
            print('Retirement deferred while a build or cleanup is active')
            return
        if apply:
            stack.enter_context(idle(target))
        runs = storage.history(target)
        if measure:
            snapshot = benchmark(root, runs, inventory(target), baseline)
            snapshot['revision'] = subprocess.check_output(['git', '-C', root, 'rev-parse', 'HEAD'],
                                                            text=True).strip()
            snapshot['dirty'] = bool(subprocess.check_output(['git', '-C', root, 'status', '--porcelain']))
            snapshot['incomplete'] = sorted(p.stem for p in storage.directory(target).glob('*.incomplete'))
            print(json.dumps(snapshot, indent=2, sort_keys=True))
            return
        if tooling:
            if registered != {root}:
                raise RuntimeError('another worktree is registered')
            plan, blocked = tool_outputs(target, locks=stack if apply else None), None
        else:
            plan, blocked = retirement(root, registered, runs, retire_config=retire_config,
                                       test_profile=test_profile, validation=validation)
        total = sum(path.stat().st_blocks * 512 for path in plan)
        totals = inventory(target)
        used = sum(totals.values())
        kept = storage.protected(runs)
        recent = sum(size for unit, size in totals.items() if unit in kept)
        if validation:
            recent -= total
        configs = {}
        latest = {unit for name in storage.COMMANDS if (run := runs.get(name, {}).get('latest'))
                  for unit in run['units']}
        observed = set()
        for unit, size in sorted(totals.items(), key=lambda row: -row[1]):
            if not unit or not storage.UNIT.fullmatch(unit):
                continue
            config = unit_configuration(target/'debug/build'/unit)
            if config:
                key = config['config']
                configs[key] = configs.get(key, 0) + size
                if unit in latest:
                    observed.add(key)
            if details:
                touches = {op: time.strftime('%Y-%m-%d %H:%M', time.localtime(info['seen'][unit]))
                           for op, info in runs.items() if unit in info['seen']}
                label = (f'config={key} profile={config["profile"]} features={sorted(config["features"])}'
                         if config else 'unknown configuration')
                print(f'{size:12} {unit} {label} {touches}')
        print(f'Shared target             {used / storage.GIB:7.3f} GiB')
        print(f'Available headroom        {(maximum-used) / storage.GIB:7.3f} GiB')
        print(f'Protected observations    {recent / storage.GIB:7.3f} GiB')
        print(f'Other retained files      {(used-recent-total) / storage.GIB:7.3f} GiB')
        print(f'Eligible for retirement   {total / storage.GIB:7.3f} GiB')
        print(f'After cleanup             {(used-total) / storage.GIB:7.3f} GiB')
        for key, size in sorted(configs.items()):
            marker = ' (in latest runs)' if key in observed else ''
            print(f'Cargo config {key}: {size/storage.GIB:.3f} GiB{marker}')
        for name in (*TOOL_DIRS.values(), 'browser'):
            if name in totals:
                print(f'Tooling {name:16} {totals[name]/storage.GIB:7.3f} GiB')
        for op, info in sorted(runs.items()):
            if run := info.get('latest'):
                size = sum(totals.get(u, 0) for u in run['units'])
                print(f'{op:12} {len(run["units"]):5} units, {size / storage.GIB:.3f} GiB retained, '
                      f'{run["growth"] / storage.GIB:.3f} GiB peak growth')
        if blocked:
            print('Retirement deferred: ' + blocked)
        for _, name in storage.pending(target):
            print('Pending fixture recovery: ' + name)
        if not report:
            for path, reason in sorted(plan.items()):
                print(f'{path.relative_to(root)}  {reason}')
                if apply:
                    if not owned(path):
                        raise RuntimeError(f'output ownership changed during cleanup: {path}')
                    path.unlink()
            print(f'{"retired" if apply else "would retire"} {len(plan)} files ({total/storage.GIB:.3f} GiB)')



def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--apply', action='store_true', help='remove the listed outputs')
    parser.add_argument('--test-log', type=Path, help='passing Cargo workspace log (full run unless --superseded-tests)')
    parser.add_argument('--superseded-tests', action='store_true',
                        help='only older matching test configurations, including recent and shared builds')
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument('--storage-report', action='store_true')
    mode.add_argument('--storage-clean', action='store_true')
    mode.add_argument('--benchmark', action='store_true')
    parser.add_argument('--baseline', type=Path, help='earlier JSON benchmark to compare')
    mode.add_argument('--tooling-clean', action='store_true', help='only inactive tool outputs over seven days old')
    selection = parser.add_mutually_exclusive_group()
    selection.add_argument('--retire-config', type=int, metavar='ID', help='only equivalent replacements for this inactive Cargo config')
    selection.add_argument('--retire-test-profile', type=int, metavar='ID', help='only replaced tests from this inactive profile')
    selection.add_argument('--validation', action='store_true', help='only validation metadata older than two days')
    parser.add_argument('--details', action='store_true', help='list observed units and timestamps')
    args = parser.parse_args()
    if args.baseline and not args.benchmark:
        parser.error('--baseline requires --benchmark')
    if args.benchmark and (args.apply or args.details or args.test_log or args.superseded_tests):
        parser.error('benchmarks are read-only and use the guarded history')
    if sys.platform not in ('linux', 'darwin'):
        parser.error('requires a Linux or macOS Cargo target')
    if Path(os.environ.get('CARGO_TARGET_DIR', ROOT / 'target')).resolve() != ROOT / 'target':
        parser.error('only the primary checkout target/ is supported')
    data = subprocess.check_output(['git', '-C', ROOT, 'worktree', 'list', '--porcelain', '-z'])
    trees = [Path(os.fsdecode(field[9:])).resolve() for field in data.split(b'\0') if field.startswith(b'worktree ')]
    if not trees or trees[0] != ROOT:
        parser.error('run from the primary checkout')
    if ((args.retire_config is not None or args.retire_test_profile is not None or args.validation)
            and not (args.storage_report or args.storage_clean)):
        parser.error('retirement options require --storage-report or --storage-clean')
    if args.storage_report or args.storage_clean or args.tooling_clean or args.benchmark:
        if args.test_log or args.superseded_tests or (args.storage_report and args.apply):
            parser.error('storage reporting and retirement use the guarded build history')
        storage_command(ROOT, set(trees), apply=args.apply, report=args.storage_report, details=args.details,
                        retire_config=args.retire_config, tooling=args.tooling_clean,
                        test_profile=args.retire_test_profile, validation=args.validation,
                        measure=args.benchmark, baseline=json.loads(args.baseline.read_text()) if args.baseline else None)
    else:
        clean(ROOT, set(trees), args.test_log, args.apply, superseded_tests=args.superseded_tests)


if __name__ == '__main__':
    try:
        main()
    except (OSError, RuntimeError, ValueError, TypeError, KeyError, subprocess.CalledProcessError) as error:
        sys.exit(f'cleanup stopped: {error}')
