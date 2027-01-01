"""Observe the pinned Cargo's JSON build stream on macOS, including cache hits."""
import json
import os
from pathlib import Path
import re
import tempfile

from blkit_storage import UNIT, write_json


def supported(args):
    return (args[0] in ('test', 'check', 'clippy', 'doc', 'build', 'run')
            or args[:2] in (['nextest', 'run'], ['hack', 'check']))


def observe(command, target, env, *, nested):
    """Ask Cargo for artifacts while keeping diagnostics on stderr."""
    folder = env.get('BLKIT_CARGO_REPORTS')
    if not folder or command[0] != 'cargo' or not supported(command[1:]):
        return None
    folder = Path(folder)
    if nested and folder.parent != target / '.blkit-storage':
        # A fixture may deliberately use an isolated target and disk guard.
        return None
    if (folder.parent != target / '.blkit-storage' or not folder.name.startswith('reports-')
            or folder.resolve() != folder or folder.stat().st_uid != os.getuid()):
        raise RuntimeError('invalid Cargo observation directory')
    tool = command[1]
    end = command.index('--') if '--' in command else len(command)
    flag = '--cargo-message-format' if tool == 'nextest' else '--message-format'
    option = next((i for i in range(2, end) if command[i].split('=', 1)[0] == flag), None)
    messages = Messages(target, folder, nested=nested, multiple=tool == 'hack')
    if option is None:
        command.insert(end, flag + '=json-render-diagnostics')
    else:
        _, equals, value = command[option].partition('=')
        if not equals and option + 1 < end:
            value = command[option + 1]
        if value.startswith('json'):
            messages.forward = True
        elif value in ('short', 'human'):
            fmt = 'json-render-diagnostics' + (',json-diagnostic-short' if value == 'short' else '')
            count = 1 if equals else 2
            command[option:option + count] = [flag + '=' + fmt]
        else:
            return None  # Leave an unfinished record for an unsupported format.
    return messages


class Messages:
    def __init__(self, target, folder, *, nested, multiple=False):
        self.build = target / 'debug/build'
        self.multiple = multiple
        self.forward = False
        self.units = set()
        self.aliases = set()
        self.result = None
        self.empty = False
        # An interrupted nested build must not silently disappear from history.
        if nested:
            with tempfile.NamedTemporaryFile(dir=folder, delete=False) as pending:
                self.path = Path(pending.name)
        else:
            self.path = folder / 'primary'
            self.path.touch(exist_ok=False)

    def artifact(self, message):
        if message['reason'] == 'build-script-executed':
            outputs = [Path(message['out_dir'])]
        else:
            outputs = [Path(name).parent for name in message['filenames']]
        for out in outputs:
            if out.name == 'out' and out.is_relative_to(self.build):
                key = out.parent.relative_to(self.build).as_posix()
                if not UNIT.fullmatch(key):
                    raise ValueError('unknown Cargo unit')
                self.units.add(key)
                return
        # Cargo promotes some binaries and documentation to unhashed paths.
        # Protect all matching variants without certifying any as replacements.
        name = message['target']['name']
        if not re.fullmatch(r'[\w.-]+', name):
            raise ValueError('unknown Cargo target')
        self.aliases.add(name)

    def collect(self, stream, output):
        finished = False
        success = True
        empty = True
        for line in stream:
            empty = False
            if not line.startswith(b'{"reason":'):
                output.write(line)
                output.flush()
                continue
            try:
                msg = json.loads(line)
                if msg['reason'] in ('compiler-artifact', 'build-script-executed'):
                    self.artifact(msg)
                    finished = False
                elif msg['reason'] == 'build-finished':
                    if type(msg['success']) is not bool:
                        raise ValueError('invalid Cargo build result')
                    success &= msg['success']
                    finished = True
                elif msg['reason'] == 'build-started':
                    finished = False
                elif msg['reason'] != 'compiler-message':
                    raise ValueError('unknown Cargo message')
            except (KeyError, TypeError, ValueError):
                # Keep draining the child even when it emits a malformed record.
                self.path = None
                output.write(line)
                continue
            if self.forward:
                output.write(line)
                output.flush()
            if finished and not self.multiple:
                # Everything after the build belongs to the program or tests.
                while data := stream.read1(65536):
                    output.write(data)
                    output.flush()
                break
        self.empty = empty
        if finished:
            self.result = success

    def finish(self, status):
        # Cargo rejects an outdated --locked manifest before starting a build.
        # Only its normal error exit and an empty stream prove no units ran.
        if self.empty and status == 101:
            self.result = False
        if self.path and self.result is not None:
            write_json(self.path, [self.result and status == 0, sorted(self.units), sorted(self.aliases)])


def merge(usage, fingerprints):
    """Require complete top-level and nested reports, even for warm builds."""
    aliases = set()
    reports = list(usage.reports.iterdir())
    if usage.reports / 'primary' not in reports:
        usage.lost = True
    for path in reports:
        if (path.is_symlink() or not path.is_file() or path.stat().st_uid != os.getuid()
                or path.stat().st_nlink != 1):
            raise ValueError('unsafe Cargo observation')
        if not path.stat().st_size:
            usage.lost = True
            continue
        successful, units, names = json.loads(path.read_text())
        if (type(successful) is not bool or not isinstance(units, list) or not isinstance(names, list)
                or not all(UNIT.fullmatch(key) for key in units)
                or not all(re.fullmatch(r'[\w.-]+', name) for name in names)):
            raise ValueError('invalid observed unit')
        if path.name == 'primary' and not successful and usage.status == 0:
            usage.lost = True
        (usage.used if successful else usage.possible).update(units)
        aliases.update(names)
    if aliases:
        for unit, folder in fingerprints.items():
            if any(stamp.stem.removeprefix('doc-').partition('-')[2] in aliases
                   for stamp in folder.glob('*.json')):
                usage.possible.add(unit)
