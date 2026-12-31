"""Report and recover BLKit test containers on the selected engine."""
import argparse
import contextlib
import fcntl
import json
import os
from pathlib import Path
import re
import stat
import subprocess
import sys
import uuid

ROOT = Path(__file__).resolve().parents[1]
CLI = ROOT / 'scripts/test-container.sh'
IMAGES = {'postgres': 'postgres:17.6-alpine', 'seaweedfs': 'chrislusf/seaweedfs:4.48'}
PREFIX = 'org.blkit.test.'
OWNER = re.compile(r'[a-f0-9]{32}\.[1-9][0-9]{0,9}\.[a-f0-9]{32}')
ID = re.compile(r'[a-f0-9]{64}')


def engine(*args):
    return subprocess.check_output([CLI, *args], text=True, timeout=45)


def inventory(*, retry=True):
    ids = engine('ps', '--all', '--quiet', '--no-trunc', '--filter', f'label={PREFIX}project=blkit').split()
    if not all(ID.fullmatch(key) for key in ids):
        raise RuntimeError('unexpected container ID from engine')
    if not ids:
        return {}
    # Never print the inspect response. It contains the test environment.
    try:
        rows = json.loads(engine('inspect', '--type', 'container', *ids))
    except subprocess.CalledProcessError:
        # A live fixture can finish between ps and inspect. Refresh once.
        if retry:
            return inventory(retry=False)
        raise
    items = {row['Id']: row for row in rows}
    if set(items) != set(ids):
        raise RuntimeError('container inventory changed during inspection')
    return items


def remove(key):
    if not ID.fullmatch(key):
        raise RuntimeError('expected a full container ID')
    engine('rm', '--force', '--volumes', key)


def record(labels):
    return '.'.join(labels.get(PREFIX+k, '') for k in ('run', 'pid', 'owner'))


def identity(item):
    config = item.get('Config') or {}
    labels = config.get('Labels') or {}
    service = labels.get(PREFIX+'service')
    if service not in IMAGES:
        return None
    image = config.get('Image', '').removeprefix('docker.io/').removeprefix('library/')
    owner = record(labels)
    if (image != IMAGES[service] or not OWNER.fullmatch(owner)
            or labels.get(PREFIX+'project') != 'blkit'
            or labels.get('org.testcontainers.managed-by') != 'testcontainers'
            or not re.fullmatch('[1-9][0-9]{0,11}', labels.get(PREFIX+'created', ''))
            or item.get('Name', '').lstrip('/') not in {f'blkit-test-v1-{service}-{s}' for s in (1, 2)}):
        return None
    return owner


def registry(target):
    folder = target/'.blkit-containers'
    if folder.resolve() != folder or folder.is_symlink():
        raise RuntimeError('unsafe BLKit container registry')
    if folder.exists():
        info = folder.stat()
        if not stat.S_ISDIR(info.st_mode) or info.st_uid != os.getuid() or info.st_mode & 0o022:
            raise RuntimeError('BLKit container registry must be private to its owner')
    return folder


def claim(stack, marker):
    # Lock the same inode as the Rust process. Never infer death from age
    # or a PID, which could refer to a different host or PID namespace.
    try:
        before = marker.lstat()
        if (not stat.S_ISREG(before.st_mode) or before.st_uid != os.getuid()
                or before.st_nlink != 1 or before.st_size != 0 or before.st_mode & 0o022):
            return 'unverified'
        file = stack.enter_context(os.fdopen(os.open(marker, os.O_RDWR | os.O_NOFOLLOW), 'r+b'))
        fcntl.flock(file, fcntl.LOCK_EX | fcntl.LOCK_NB)
        if not os.path.samestat(os.fstat(file.fileno()), marker.lstat()):
            return 'unverified'
        return 'abandoned'
    except BlockingIOError:
        return 'active'
    except FileNotFoundError:
        return 'unverified'


def sweep(target, *, apply=False, run=None, required=True):
    folder = registry(target)
    with contextlib.ExitStack() as stack:
        owners = {p.name: claim(stack, p) for p in folder.glob('*') if OWNER.fullmatch(p.name)
                  and (run is None or p.name.startswith(run + '.'))}
        if not required and not owners:
            return
        items = inventory()
        removed = set()
        unresolved = set()
        for key, item in items.items():
            labels = (item.get('Config') or {}).get('Labels') or {}
            if run and labels.get(PREFIX+'run') != run:
                continue
            owner = identity(item)
            state = owners.get(owner, 'unverified')
            print(f'{key[:12]} {item["Name"]} {item["State"]["Status"]} {state}'
                  f' run={labels.get(PREFIX+"run")} pid={labels.get(PREFIX+"pid")}'
                  f' created={labels.get(PREFIX+"created")}', file=sys.stderr)
            if state != 'abandoned':
                unresolved.add(record(labels))
            elif apply:
                remove(key)
                removed.add(key)
        if not apply:
            return items
        if removed and removed.intersection(inventory()):
            raise RuntimeError('BLKit container removal could not be verified')
        for name, state in owners.items():
            if state == 'abandoned' and name not in unresolved:
                (folder/name).unlink()
        if run and (unresolved or any(state != 'abandoned' for state in owners.values())):
            raise RuntimeError('test owners are still active or unverified, see just container-report')
        if removed:
            print(f'Removed {len(removed)} abandoned BLKit test containers', file=sys.stderr)
        return items


@contextlib.contextmanager
def session(target, env, *, preflight):
    run = uuid.uuid4().hex
    env['BLKIT_TEST_CONTAINER_RUN'] = run
    if preflight:
        sweep(target, apply=True)
    try:
        yield
    finally:
        sweep(target, apply=True, run=run, required=preflight)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument('--apply', action='store_true', help='remove abandoned BLKit fixtures')
    mode.add_argument('--report', action='store_true', help='include matching images outside our registry')
    args = parser.parse_args()
    target = Path(os.environ.get('CARGO_TARGET_DIR', ROOT/'target')).resolve()
    items = sweep(target, apply=args.apply)
    if not items:
        print('No BLKit-labelled test containers on this engine.')
    if args.report:
        print('Other containers using the test images (never cleaned):')
        for line in engine('ps', '--all', '--format', '{{.ID}} {{.Image}} {{.State}} {{.Ports}}').splitlines():
            if (any(image in line for image in IMAGES.values())
                    and not any(key.startswith(line.split()[0]) for key in items)):
                print(line)


if __name__ == '__main__':
    try:
        main()
    except (OSError, RuntimeError, ValueError, KeyError, subprocess.SubprocessError) as error:
        sys.exit(f'container inspection stopped: {error}')
