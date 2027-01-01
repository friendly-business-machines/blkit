"""Behavioral checks for the build budget and disposable-package lifecycle."""
import importlib.util
import io
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import time
import unittest
from unittest.mock import patch

SPEC = importlib.util.spec_from_file_location('cargo_test', Path(__file__).with_name('cargo-test.py'))
BUILD = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(BUILD)


def native_header(kind):
    if sys.platform == 'darwin':
        # Native arm64 Mach-O header, with the specified file type.
        import struct
        return struct.pack('<8I', 0xfeedfacf, 0x100000c, 0, kind, 0, 0, 0, 0)
    return b'\x7fELF'


class CargoResources(unittest.TestCase):
    def test_timing_reports_only_for_top_level_test_builds(self):
        with self.temporary_directory() as tmp, patch.object(BUILD, 'run', return_value=0) as run:
            with patch.dict(os.environ, CARGO_TARGET_DIR=tmp):
                for args in (['test', '--workspace'], ['nextest', 'run', '--locked']):
                    BUILD.main([*args, '--', 'example'])
                    command = run.call_args.args[0]
                    self.assertIn('--timings', command[:command.index('--')])
                    self.assertEqual(command[-2:], ['--', 'example'])
                    BUILD.main([*args, '--timings'])
                    self.assertEqual(run.call_args.args[0].count('--timings'), 1)
                for args in (['--nested', 'test'], ['nextest', 'list'], ['check']):
                    BUILD.main(args)
                    self.assertNotIn('--timings', run.call_args.args[0])

    def temporary_directory(self, **kwargs):
        target = Path(os.environ.get('CARGO_TARGET_DIR', BUILD.ROOT / 'target')).resolve()
        BUILD.prepare_target(target)
        scratch = target / 'blkit-tmp'
        scratch.mkdir(mode=0o700, parents=True, exist_ok=True)
        return tempfile.TemporaryDirectory(dir=scratch, **kwargs)

    def test_nested_build_does_not_inherit_parent_package_metadata(self):
        with self.temporary_directory() as tmp, patch.object(BUILD, 'run') as run:
            with patch.dict(os.environ, CARGO_MANIFEST_DIR='outer', CARGO_PKG_NAME='outer',
                            CARGO_PKG_VERSION_MINOR='1', CARGO_BUILD_JOBS='1'):
                BUILD.main(['--nested', 'build', '--target-dir', tmp])
            env = run.call_args.args[2]
            self.assertNotIn('CARGO_MANIFEST_DIR', env)
            self.assertNotIn('CARGO_PKG_NAME', env)
            self.assertNotIn('CARGO_PKG_VERSION_MINOR', env)
            self.assertEqual(env['CARGO_BUILD_JOBS'], '1')
            self.assertEqual(env['CARGO_TARGET_DIR'], tmp)

    def test_private_run_cleans_only_its_own_files_and_keeps_failed_runs(self):
        with self.temporary_directory() as tmp:
            scratch = Path(tmp) / 'blkit-tmp'
            scratch.mkdir()
            sibling = scratch / 'another-run'
            sibling.mkdir()
            with patch.object(BUILD, 'run', return_value=0) as run:
                BUILD.main(['test', '--target-dir', tmp])
                current = Path(run.call_args.args[2]['TMPDIR'])
                self.assertEqual(current.parent, scratch)
                self.assertFalse(current.exists())
                self.assertTrue(sibling.is_dir())
            with patch.object(BUILD, 'run', return_value=1) as run, patch('sys.stderr') as stderr:
                BUILD.main(['nextest', 'run', '--target-dir', tmp])
                failed = Path(run.call_args.args[2]['TMPDIR'])
                self.assertTrue(failed.is_dir())
                self.assertIn(str(failed), str(stderr.write.call_args_list))
                with patch.dict(os.environ, TMPDIR=str(failed)):
                    BUILD.main(['--nested', 'build', '--target-dir', tmp])
                    self.assertEqual(Path(run.call_args.args[2]['TMPDIR']), failed)

    def test_cleanup_refuses_manifests_outside_the_selected_target(self):
        with self.temporary_directory() as tmp:
            target = Path(tmp) / 'target'
            foreign = Path(tmp) / 'other'
            self.crate(foreign, 'foreign', '')
            with patch.object(BUILD, 'run') as run, patch.object(BUILD, 'clean_generated') as clean:
                with self.assertRaisesRegex(RuntimeError, 'disposable'):
                    BUILD.main(['--nested', '--clean-generated', 'test', '--target-dir', str(target),
                                '--manifest-path', str(foreign / 'Cargo.toml')])
                run.assert_not_called()
                clean.assert_not_called()

    def test_over_budget_allows_only_release_of_disposable_packages(self):
        with self.temporary_directory() as tmp, patch.object(BUILD, 'allocated_bytes', return_value=2*BUILD.GIB):
            target = Path(tmp) / 'target'
            project = target / 'blkit-tmp' / 'fixture'
            self.crate(project, 'example', '')
            args = ['--target-dir', str(target), '--manifest-path', str(project / 'Cargo.toml')]
            with patch.dict(os.environ, BLKIT_TEST_MAX_TARGET_GIB='1'), patch.object(BUILD, 'clean_generated') as clean:
                with self.assertRaisesRegex(RuntimeError, 'exceeds'):
                    BUILD.main(['--nested', 'build', *args])
                BUILD.main(['--nested', '--release-generated', *args])
                self.assertEqual(clean.call_args.args[1], {'example'})
                with self.assertRaisesRegex(RuntimeError, 'disposable'):
                    BUILD.main(['--nested', '--release-generated', '--target-dir', str(target),
                                '--manifest-path', str(BUILD.ROOT/'Cargo.toml')])
                clean.assert_called_once()

    def test_extension_cleanup_preserves_external_dependency(self):
        with self.temporary_directory() as tmp:
            target = Path(tmp) / 'target'
            BUILD.prepare_target(target)
            fixture = target / 'blkit-tmp' / 'blkit_project_test'
            sibling = Path(tmp) / 'retained'
            self.crate(sibling, 'retained', 'pub fn answer() -> u8 { 42 }')
            self.crate(fixture / 'extra', 'extra', 'pub fn value() -> u8 { 42 }')
            project = fixture / '.blkit'
            self.crate(project, 'fixture_project', 'pub fn check() { assert_eq!(extra::value(), retained::answer()); }',
                       f'\n[dependencies]\nextra = {{path = "../extra"}}\nretained = {{path = {json.dumps(str(sibling))}}}\n')
            env = dict(os.environ, CARGO_TARGET_DIR=str(target))
            args = ['--manifest-path', str(project / 'Cargo.toml')]
            self.cargo(['build', '--offline', *args], env)
            self.assertTrue(any(target.rglob('libextra-*.rlib')))
            result = subprocess.run([sys.executable, str(BUILD.ROOT / 'tools/cargo-test.py'),
                                     '--nested', '--release-generated', *args], env=env, capture_output=True)
            self.assertEqual(result.returncode, 0, result.stderr.decode())
            self.assertFalse(any(target.rglob('libextra-*.rlib')))
            self.assertTrue(any(target.rglob('libretained-*.rlib')))

    def test_preexisting_target_is_never_retagged(self):
        with self.temporary_directory() as tmp:
            target = Path(tmp)
            BUILD.prepare_target(target)
            self.assertFalse((target / 'CACHEDIR.TAG').exists())

    def test_lock_seed_only_applies_to_fresh_unlocked_test_projects(self):
        with self.temporary_directory() as tmp:
            root = Path(tmp)
            scratch = root / 'blkit-tmp'
            for directory in [scratch / 'blkit_generated_1', scratch / 'fixture/consumer',
                              scratch / 'fixture/.blkit/api', root / 'user/.blkit', scratch / 'ordinary']:
                directory.mkdir(parents=True)
                manifest = directory / 'Cargo.toml'
                manifest.touch()
                package = directory.parent if directory.name == 'api' else directory
                lock = package / 'Cargo.lock'
                for args in [['test', '--locked'], ['build', '--frozen'], ['update']]:
                    BUILD.seed_lockfile(manifest, scratch, args)
                    self.assertFalse(lock.exists())
                BUILD.seed_lockfile(manifest, scratch, ['test', '--offline'])
                if not directory.is_relative_to(scratch) or directory.name == 'ordinary':
                    self.assertFalse(lock.exists())
                    continue
                self.assertEqual(lock.read_bytes(), (BUILD.ROOT / 'Cargo.lock').read_bytes())
                lock.write_bytes(b'preserve me')
                BUILD.seed_lockfile(manifest, scratch, ['build'])
                self.assertEqual(lock.read_bytes(), b'preserve me')
                if directory.name == 'api':
                    self.assertFalse((directory / 'Cargo.lock').exists())

    def test_private_scratch_follows_target_and_rejects_symlink(self):
        with self.temporary_directory() as tmp, patch.object(BUILD, 'run') as run:
            target = Path(tmp)
            scratch = target / 'blkit-tmp'
            args = ['build', '--target-dir', tmp]
            BUILD.main(args)
            env = run.call_args.args[2]
            self.assertEqual(Path(env['TMPDIR']), scratch.resolve())
            if os.name == 'posix':
                self.assertEqual(scratch.stat().st_mode & 0o077, 0)
                scratch.rmdir()
                scratch.symlink_to(target)
                with self.assertRaisesRegex(RuntimeError, 'symlink'):
                    BUILD.main(args)
                run.assert_called_once()

    @unittest.skipUnless(sys.platform in ('linux', 'darwin'), 'supported build supervisors')
    def test_outer_monitor_only_covers_its_live_session_and_target(self):
        with self.temporary_directory() as tmp:
            target = Path(tmp)
            probe = ('import os, runpy, sys\nfrom pathlib import Path\n'
                     f'covered = runpy.run_path({str(BUILD.ROOT / "tools/cargo-test.py")!r})["supervised"]\n'
                     'target = Path(sys.argv[1])\n'
                     'assert covered(target)\n'
                     'assert not covered(target / "another")\n'
                     'os.environ["BLKIT_TEST_GUARD"] = "0:" + str(target)\n'
                     'assert not covered(target)\n')
            self.assertEqual(BUILD.run([sys.executable, '-c', probe, tmp], target, os.environ.copy(),
                                       budget=BUILD.DiskBudget()), 0)

    def test_sampling_counts_hard_links_once_and_skips_external_contents(self):
        with self.temporary_directory() as tmp:
            root = Path(tmp)
            target = root / "target"
            target.mkdir()
            original = target / "library"
            original.write_bytes(b"test" * 4096)
            expected = BUILD.allocated_bytes(target)
            self.assertGreater(expected, 0)
            (target / "duplicate").hardlink_to(original)
            self.assertEqual(BUILD.allocated_bytes(target), expected)
            if os.name == 'posix':
                outside = root / "outside"
                outside.mkdir()
                (target / "link").symlink_to(outside)
                before = BUILD.allocated_bytes(target)
                (outside / "large").write_bytes(b"file" * 4096)
                self.assertEqual(BUILD.allocated_bytes(target), before)

    def test_cleanup_requires_owned_manifest_and_metadata_before_build(self):
        with self.temporary_directory() as tmp:
            target = Path(tmp)
            args = ['--nested', '--clean-generated', 'test', '--target-dir', str(target)]
            with patch.object(BUILD, 'run') as run:
                with self.assertRaisesRegex(RuntimeError, 'disposable'):
                    BUILD.main([*args, '--manifest-path', str(BUILD.ROOT / 'Cargo.toml')])
                with self.assertRaisesRegex(RuntimeError, 'metadata'):
                    BUILD.main([*args, '--manifest-path', str(target / 'missing.toml')])
                run.assert_not_called()

    def test_sampling_tolerates_removed_directories_but_not_inaccessible_ones(self):
        with self.temporary_directory(prefix='blkit-sampling-test-') as tmp:
            root = Path(tmp)
            self.assertEqual(BUILD.allocated_bytes(root / 'already-removed'), 0)
            if os.name == 'posix' and os.geteuid() != 0:
                root.chmod(0)
                try:
                    with self.assertRaises(PermissionError):
                        BUILD.allocated_bytes(root)
                finally:
                    root.chmod(0o700)

    def test_host_full_is_rejected_even_when_guest_has_space(self):
        with self.assertRaises(RuntimeError):
            BUILD.check_limits(0, [('guest', 800 * BUILD.GIB), ('host', 4 * BUILD.GIB)])
        BUILD.check_limits(32 * BUILD.GIB, [('host', 10 * BUILD.GIB)])
        with self.assertRaises(RuntimeError):
            BUILD.check_limits(32 * BUILD.GIB + 1, [('host', 100 * BUILD.GIB)])

    def test_target_warning_is_once_per_run_and_peak_is_retained(self):
        with self.temporary_directory() as tmp, patch('sys.stderr', new_callable=io.StringIO) as stderr:
            with patch.dict(os.environ, {}, clear=True), \
                    patch.object(BUILD.shutil, 'disk_usage') as disk, \
                    patch.object(BUILD, 'allocated_bytes', side_effect=[
                        24 * BUILD.GIB - 1, 24 * BUILD.GIB, 28 * BUILD.GIB, 22 * BUILD.GIB]), \
                    patch.object(BUILD.subprocess, 'Popen') as popen:
                disk.return_value.free = 100 * BUILD.GIB
                popen.return_value.wait.side_effect = [subprocess.TimeoutExpired('cargo', 1), 0]
                self.assertEqual(BUILD.main(['build', '--target-dir', tmp]), 0)
                self.assertEqual(stderr.getvalue().count('warning'), 1)
                self.assertIn('24 GiB (24.00 GiB used', stderr.getvalue())
                self.assertIn('peak: 28.00 GiB', stderr.getvalue())

    def test_budget_overrides_apply_before_cargo_and_during_execution(self):
        limits = dict(BLKIT_TEST_WARN_TARGET_GIB='2', BLKIT_TEST_MAX_TARGET_GIB='3',
                      BLKIT_TEST_MIN_FREE_GIB='5')
        with self.temporary_directory() as tmp, patch.dict(os.environ, limits), \
                patch.object(BUILD, 'run') as run, patch.object(BUILD, 'allocated_bytes') as size, \
                patch.object(BUILD.shutil, 'disk_usage') as disk, \
                patch('sys.stderr', new_callable=io.StringIO) as stderr:
            args = ['--nested', 'build', '--target-dir', tmp]
            disk.return_value.free = 5 * BUILD.GIB
            size.return_value = 3 * BUILD.GIB + 1
            with self.assertRaisesRegex(RuntimeError, 'exceeds 3 GiB'):
                BUILD.main(args)
            run.assert_not_called()
            size.return_value = 2 * BUILD.GIB
            BUILD.main(args)
            self.assertIn('2 GiB', stderr.getvalue())
            budget = run.call_args.kwargs['budget']
            disk.return_value.free -= 1
            with self.assertRaisesRegex(RuntimeError, 'less than 5 GiB'):
                budget.check_disk(Path(tmp))
            disk.return_value.free += 1
            size.return_value = 3 * BUILD.GIB + 1
            with self.assertRaisesRegex(RuntimeError, 'exceeds 3 GiB'):
                budget.check_disk(Path(tmp))

    def test_invalid_budgets_do_not_launch_cargo(self):
        with self.temporary_directory() as tmp, patch.object(BUILD, 'run') as run:
            for name, value in [('BLKIT_TEST_MAX_TARGET_GIB', '0'), ('BLKIT_TEST_MIN_FREE_GIB', '-1'),
                                ('BLKIT_TEST_WARN_TARGET_GIB', 'nan'), ('BLKIT_TEST_MAX_TARGET_GIB', '')]:
                with self.subTest(name=name, value=value), patch.dict(os.environ, {name: value}), \
                        self.assertRaisesRegex(RuntimeError, name):
                    BUILD.main(['build', '--target-dir', tmp])
            with patch.dict(os.environ, BLKIT_TEST_MAX_TARGET_GIB='12', BLKIT_TEST_WARN_TARGET_GIB='13'), \
                    self.assertRaisesRegex(RuntimeError, 'BLKIT_TEST_WARN_TARGET_GIB'):
                BUILD.main(['build', '--target-dir', tmp])
            run.assert_not_called()

    def assert_process_stopped(self, pid):
        if sys.platform == 'darwin':
            result = subprocess.run(['/bin/ps', '-p', str(pid), '-o', 'stat='],
                                    capture_output=True, text=True)
            if BUILD.storage.owner_alive(pid):
                self.assertTrue(result.stdout.strip().startswith('Z'), f'process {pid} was orphaned')
            return
        # PID 1 may reap the child before open or between open and read.
        try:
            state = Path(f'/proc/{pid}/stat').read_text()
        except (FileNotFoundError, ProcessLookupError):
            return
        # An unreaped zombie is inert. The parenthesised name can contain spaces.
        self.assertEqual(state.rsplit(')', 1)[1].split()[0], 'Z', f'process {pid} was orphaned')

    @unittest.skipUnless(os.name == 'posix', 'requires process groups')
    def test_budget_stops_build_and_its_grandchild(self):
        with self.temporary_directory(prefix='blkit-budget-test-') as tmp:
            root = Path(tmp)
            target = root / 'target'
            child = root / 'child.py'
            child.write_text('import time, pathlib, os\n'
                             f'pathlib.Path({str(root / "child.pid")!r}).write_text(str(os.getpid()))\n'
                             f'pathlib.Path({str(target / "large")!r}).write_bytes(b"x" * 1048576)\n'
                             'time.sleep(60)\n')
            parent = root / 'parent.py'
            parent.write_text('import subprocess, sys, time\n'
                              f'subprocess.Popen([sys.executable, {str(child)!r}], start_new_session=True)\n'
                              'time.sleep(60)\n')
            with self.assertRaises(RuntimeError):
                BUILD.run([sys.executable, str(parent)], target, os.environ.copy(),
                          budget=BUILD.DiskBudget(max_target=32768, min_free=0), interval=0.05)
            pid = int((root / 'child.pid').read_text())
            try:
                self.assert_process_stopped(pid)
            finally:
                try:
                    os.kill(pid, 9)
                except ProcessLookupError:
                    pass

    @unittest.skipUnless(os.name == 'posix', 'requires process groups')
    def test_terminating_guard_does_not_orphan_build(self):
        with self.temporary_directory(prefix='blkit-interrupt-test-') as tmp:
            root = Path(tmp)
            child = root / 'child.py'
            child.write_text('import pathlib, os, time\n'
                             f'pathlib.Path({str(root / "child.pid")!r}).write_text(str(os.getpid()))\n'
                             'time.sleep(60)\n')
            runner = root / 'runner.py'
            runner.write_text('import runpy, os, sys\nfrom pathlib import Path\n'
                              f'm = runpy.run_path({str(BUILD.ROOT / "tools/cargo-test.py")!r})\n'
                              f'm["run"]([sys.executable, {str(child)!r}], Path({str(root / "target")!r}), os.environ.copy(), budget=m["DiskBudget"](min_free=0))\n')
            guard = subprocess.Popen([sys.executable, str(runner)], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
            try:
                deadline = time.monotonic() + 5
                while not (root / 'child.pid').exists() and time.monotonic() < deadline:
                    time.sleep(0.01)
                self.assertTrue((root / 'child.pid').exists())
                pid = int((root / 'child.pid').read_text())
                guard.terminate()
                guard.wait(timeout=5)
                self.assert_process_stopped(pid)
            finally:
                if guard.poll() is None:
                    guard.kill()
                    guard.wait()
                if (root / 'child.pid').exists():
                    try:
                        os.kill(int((root / 'child.pid').read_text()), 9)
                    except ProcessLookupError:
                        pass

    def test_generated_success_failure_and_dependency_cache_lifetimes(self):
        with self.temporary_directory(prefix='blkit-clean-test-') as tmp:
            root = Path(tmp)
            target = root / 'target'
            dependency = root / 'dependency'
            self.crate(dependency, 'retained_dependency', 'pub fn value() -> u8 { 7 }')
            sibling = root / 'sibling'
            self.crate(sibling, 'retained_sibling', 'pub fn value() -> u8 { 8 }')
            env = os.environ.copy()
            env.update(CARGO_TARGET_DIR=str(target), CARGO_PROFILE_DEV_DEBUG='0',
                       CARGO_PROFILE_TEST_DEBUG='0', CARGO_INCREMENTAL='0')
            self.cargo(['build', '--offline', '--manifest-path', str(sibling / 'Cargo.toml')], env)
            for index, source in enumerate([
                '#[test] fn check() { assert_eq!(retained_dependency::value(), 7); }',
                'fn wrong() -> bool { 7 }',
                '#[test] fn check() { panic!("expected-runtime-failure"); }',
                '#[test] fn check() { assert_eq!(retained_dependency::value(), 7); }',
            ]):
                project = target / 'blkit-tmp' / f'consumer_{index}'
                name = f'disposable_consumer_{index}'
                self.crate(project, name, source, f'\n[dependencies]\nretained_dependency = {{ path = {json.dumps(str(dependency))} }}\n')
                result = subprocess.run([sys.executable, str(BUILD.ROOT / 'tools/cargo-test.py'),
                                         '--nested', '--clean-generated', 'test', '--offline',
                                         '--manifest-path', str(project / 'Cargo.toml')],
                                        env=env, capture_output=True)
                self.assertEqual(result.returncode == 0, index in [0, 3], result.stderr.decode())
                self.assertTrue((project / 'src/lib.rs').exists(), 'failure/source evidence must survive cleanup')
                # Include fingerprints and compilation outputs in both Cargo layouts.
                artifacts = [p for p in (target / 'debug').rglob('*') if p.is_file()]
                self.assertFalse(any(name in path.name for path in artifacts))
                self.assertFalse(any(name in path.parts or any(part.startswith(name + '-') for part in path.parts)
                                     for path in artifacts))
                for retained in ['retained_sibling', 'retained_dependency']:
                    self.assertTrue(any(path.match(f'lib{retained}-*.rlib') for path in artifacts))
                    self.assertTrue(any('fingerprint' in str(path) and retained in str(path) for path in artifacts))
                incremental = target / 'debug/incremental'
                self.assertFalse(incremental.exists() and any(incremental.iterdir()))
            # A build (unlike a disposable test) must retain its executable for later use.
            executable = target / 'blkit-tmp' / 'executable'
            self.crate(executable, 'retained_executable', 'fn main() { println!("still available"); }', binary=True)
            result = subprocess.run([sys.executable, str(BUILD.ROOT / 'tools/cargo-test.py'),
                                     '--nested', 'build', '--offline', '--manifest-path',
                                     str(executable / 'Cargo.toml')], env=env, capture_output=True)
            self.assertEqual(result.returncode, 0, result.stderr.decode())
            binary = target / 'debug' / ('retained_executable.exe' if os.name == 'nt' else 'retained_executable')
            self.assertEqual(subprocess.check_output([binary]).strip(), b'still available')
            result = subprocess.run([sys.executable, str(BUILD.ROOT / 'tools/cargo-test.py'),
                                     '--nested', '--release-generated', '--manifest-path',
                                     str(executable / 'Cargo.toml')], env=env, capture_output=True)
            self.assertEqual(result.returncode, 0, result.stderr.decode())
            self.assertFalse(binary.exists())
            self.assertFalse(any('retained_executable' in str(path) for path in (target / 'debug').rglob('*')
                                 if path.is_file()))
            self.assertTrue(any((target / 'debug').rglob('libretained_dependency-*.rlib')))

    @staticmethod
    def crate(root, name, source, dependencies='', binary=False):
        (root / 'src').mkdir(parents=True)
        (root / 'Cargo.toml').write_text(f'[package]\nname = "{name}"\nversion = "0.0.0"\nedition = "2024"\n{dependencies}')
        (root / 'src' / ('main.rs' if binary else 'lib.rs')).write_text(source)

    def cargo(self, args, env):
        result = subprocess.run(['cargo', *args], env=env, capture_output=True)
        self.assertEqual(result.returncode, 0, result.stderr.decode())


@unittest.skipUnless(sys.platform in ("linux", "darwin"), "supported Cargo target layout")
class DeliveryCleanup(unittest.TestCase):
    def setUp(self):
        spec = importlib.util.spec_from_file_location('cleanup', Path(__file__).with_name('clean-delivery.py'))
        self.cleanup = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(self.cleanup)
        tmp = CargoResources().temporary_directory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name).resolve() / 'blkit'
        self.target = self.root / 'target'
        BUILD.prepare_target(self.target)
        self.debug = self.target / 'debug'
        self.debug.mkdir()
        for name in ('.cargo-lock', '.cargo-build-lock', '.cargo-artifact-lock'):
            (self.debug / name).touch()
        self.tree = self.root / '.worktree' / 'merged'
        self.log = self.root / 'full.log'

    def artifact(self, key, source, name='blkit_core', crate='blkit-core'):
        out = self.debug / 'build' / crate / (key * 16) / 'out'
        out.mkdir(parents=True)
        stem = f'{name}-{key * 16}'
        binary = out / (f'lib{stem}.rlib' if name == 'blkit_core' else stem)
        binary.write_bytes(b'!<arch>\n' if name == 'blkit_core' else native_header(2))
        binary.chmod(0o755)
        (out / f'{stem}.d').write_text(f'{binary}: {source}\n')
        return binary

    def clean(self, *, apply=False, log=None, registered=()):
        with patch('sys.stdout', new_callable=io.StringIO) as output:
            self.cleanup.clean(self.root, {self.root, *registered}, log, apply)
            return output.getvalue()

    def executable_fixture(self, key, *, unit=False, name='engine', **changes):
        if unit:
            path = self.artifact(key, 'crates/blkit-transpiler/src/lib.rs',
                                 name='blkit_transpiler', crate='blkit-transpiler')
        else:
            path = self.artifact(key, f'crates/blkit-core/tests/{name}.rs', name=name)
        directory = path.parent.parent / 'fingerprint'
        directory.mkdir()
        record = directory / ('test-lib-blkit_transpiler.json' if unit
                              else f'test-integration-test-{name}.json')
        record.with_suffix('').write_text('0' * 16)
        data = dict(rustc=1, features='[]', declared_features='[]', target=2, profile=3,
                    path=4, rustflags=[], config=5, compile_kind=0, deps=[[key]], local=[key])
        record.write_text(json.dumps({**data, **changes}))
        return path


    def test_benchmark_distinguishes_live_history_tools_and_dependency_variants(self):
        active = [self.dependency('1'), self.dependency('2')]
        old = self.executable_fixture('3')
        os.link(old, self.debug/'alias')
        self.enable_inventory(active)
        totals = self.cleanup.inventory(self.target)
        before = self.cleanup.benchmark(self.root, self.cleanup.storage.history(self.target), totals)
        self.assertEqual(before['verification_bytes'], sum(p for k, p in totals.items() if k and 'example/' in k))
        self.assertEqual(before['historical_bytes'], totals['blkit-core/'+'3'*16])
        self.assertEqual(before['variants']['example']['units'], 2)
        self.assertEqual(before['target_bytes'], BUILD.allocated_bytes(self.target))
        self.assertIsNone(before['peak_bytes'])
        self.enable_inventory([active[0]])
        after = self.cleanup.benchmark(self.root, self.cleanup.storage.history(self.target), totals, before)
        self.assertEqual(after['delta']['verification_bytes'], -totals['example/'+'2'*16])
        self.assertNotIn('example', after['variants'])
        self.assertEqual(after['delta']['target_bytes'], 0)

    def test_storage_report_counts_links_once_including_files_outside_units(self):
        unit = self.executable_fixture('1')
        os.link(unit, self.debug / 'alias')
        other = self.target / 'log'
        other.write_text('evidence')
        os.link(other, self.target / 'log-copy')
        self.assertEqual(sum(self.cleanup.inventory(self.target).values()), BUILD.allocated_bytes(self.target))

    def test_storage_report_available_during_build_but_cleanup_refused(self):
        with self.cleanup.storage.guard(self.target), patch('sys.stdout', new_callable=io.StringIO) as out:
            self.cleanup.storage_command(self.root, {self.root}, apply=False, report=True)
            self.assertIn('active', out.getvalue())
            with self.assertRaises(RuntimeError):
                self.cleanup.storage_command(self.root, {self.root}, apply=True, report=False)

    def test_storage_blocks_interrupted_or_inconsistent_observations(self):
        old = self.executable_fixture('1')
        current = self.executable_fixture('2')
        os.utime(old, (1, 1))
        self.enable_inventory([current])
        marker = self.target / '.blkit-storage/other.incomplete'
        marker.touch()
        self.assertFalse(self.plan())
        marker.unlink()
        record = self.target / '.blkit-storage/full.json'
        data = json.loads(record.read_text())
        data['seen'] = {}
        record.write_text(json.dumps(data))
        with self.assertRaises(ValueError):
            self.plan()

    def test_storage_plan_requires_verified_same_target_and_protects_recent_runs(self):
        old = self.executable_fixture('1')
        current = self.executable_fixture('2')
        inactive = self.executable_fixture('3', features='["extra"]')
        wrong = self.executable_fixture('4', profile=4)
        for file in (old, inactive, wrong):
            os.utime(file, (1,1))
        self.enable_inventory([current])
        self.assertEqual(list(self.plan()), [old])
        self.assertFalse(self.plan({self.tree}))
        self.enable_inventory([old])
        self.enable_inventory([current])
        self.assertFalse(self.plan())

    def enable_inventory(self, files):
        (self.root/'Cargo.lock').write_text('[[package]]\nname="example"\nversion="1.0.0"\n')
        storage = self.cleanup.storage
        units = [f.parent.parent.relative_to(self.debug/'build').as_posix() for f in files]
        for name in storage.COMMANDS:
            storage.record(self.target, self.root, name, units, 0, 100)

    def plan(self, more=(), **options):
        return self.cleanup.retirement(self.root, {self.root, *more},
                                       self.cleanup.storage.history(self.target), **options)[0]

    def test_merged_tests_need_module_in_verified_full_dep_info(self):
        old = self.executable_fixture('1', name='store', target=8, path=9)
        other = self.executable_fixture('2', name='store', profile=7, target=8, path=9)
        changed = self.executable_fixture('3', name='store', rustflags=['-g'])
        current = self.executable_fixture('4')
        for path in (old, other, changed):
            os.utime(path, (1, 1))
        self.enable_inventory([current])
        module = self.root/'crates/blkit-core/tests/engine/store.rs'
        module.parent.mkdir(parents=True)
        module.touch()
        self.assertFalse(self.plan())
        dep = current.with_suffix('.d')
        dep.write_text(dep.read_text().strip() + ' crates/blkit-core/tests/engine/store.rs\n')
        self.assertEqual(set(self.plan()), {old})
        self.assertEqual(set(self.plan(test_profile=7)), {other})
        original = module.parent.parent/'store.rs'
        original.touch()
        self.assertFalse(self.plan())
        original.unlink()
        self.cleanup.storage.record(self.target, self.root, 'full', ['example/'+'1'*16], 0, 0)
        self.assertFalse(self.plan())

    def test_retire_test_profile_only_with_newer_compatible_full_test(self):
        old = self.executable_fixture('1', profile=7)
        unrelated = self.executable_fixture('2', profile=7, config=8)
        current = self.executable_fixture('3')
        for path in (old, unrelated):
            os.utime(path, (1, 1))
        self.enable_inventory([current])
        self.assertFalse(self.plan())
        self.assertEqual(set(self.plan(test_profile=7)), {old})
        self.assertFalse(self.plan(test_profile=3))
        self.enable_inventory([current, self.executable_fixture('4', unit=True, profile=7)])
        self.assertFalse(self.plan(test_profile=7))

    def test_validation_retirement_only_expires_exclusive_metadata(self):
        metadata, shared, linked, paired = [self.dependency(n, suffix='rmeta') for n in '1234']
        os.link(linked, self.root/'linked')
        paired.with_suffix('.rlib').write_bytes(b'!<arch>\n')
        library = self.dependency('5')
        files = [metadata, shared, linked, paired, library]
        storage = self.cleanup.storage
        with patch.dict(os.environ, CARGO_HOME=str(self.root)):
            self.enable_inventory([shared])
            units = [p.parents[1].relative_to(self.debug/'build').as_posix() for p in files]
            for name in storage.VALIDATION:
                storage.record(self.target, self.root, name, units, 0, 100)
            self.assertFalse(self.plan(validation=True))
            with patch('time.time', return_value=time.time() + 3 * storage.DAY):
                self.assertFalse(self.plan())
                self.assertEqual(set(self.plan(validation=True)), {metadata})
                self.assertFalse(self.plan({self.tree}, validation=True))
                storage.record(self.target, self.root, 'check', units, 0, 0)
                self.assertFalse(self.plan(validation=True))

    def test_hashed_and_unhashed_libraries_never_qualify_as_moved_tests(self):
        old = self.dependency('1', path=9)
        current = self.dependency('2')
        name = 'example-' + '2' * 16
        dep = current.with_name('example.d')
        renamed = current.with_name('lib' + name + '.rlib')
        current.rename(renamed)
        dep.write_text(dep.read_text().replace(str(current), str(renamed)))
        dep.rename(dep.with_name(name + '.d'))
        os.utime(old, (1, 1))
        with patch.dict(os.environ, CARGO_HOME=str(self.root)):
            self.enable_inventory([renamed])
            self.assertFalse(self.plan())

    def test_config_retirement_requires_an_inactive_config_and_exact_replacement(self):
        old = self.executable_fixture('1', config=4)
        current = self.executable_fixture('2')
        for key, change in enumerate([dict(config=3), dict(rustc=9), dict(profile=9),
                                      dict(compile_kind=9), dict(path=9), dict(rustflags=['-g']),
                                      dict(features='["a"]', declared_features='["a"]')], 3):
            other = self.executable_fixture(str(key), **{'config': 4, **change})
            os.utime(other, (1, 1))
        os.utime(old, (1, 1))
        self.enable_inventory([current])
        self.assertFalse(self.plan())
        self.assertEqual(set(self.plan(retire_config=4)), {old})
        self.assertFalse(self.plan({self.tree}, retire_config=4))
        active = self.executable_fixture('a', config=4, unit=True)
        self.enable_inventory([current, active])
        self.assertFalse(self.plan(retire_config=4))
        self.enable_inventory([current, old])
        self.enable_inventory([current])
        self.assertFalse(self.plan(retire_config=4))

    def test_config_retirement_keeps_other_versions_and_linked_files(self):
        old = self.dependency('1', config=4)
        current = self.dependency('2')
        obsolete = self.dependency('3', '0.9.0', config=4)
        for file in (old, obsolete):
            os.utime(file, (1, 1))
        with patch.dict(os.environ, CARGO_HOME=str(self.root)):
            self.enable_inventory([current])
            self.assertEqual(set(self.plan(retire_config=4)), {old})
            os.link(old, self.root/'alias')
            self.assertFalse(self.plan(retire_config=4))

    def test_tool_cleanup_is_separate_scoped_and_preserves_delivery_evidence(self):
        browser = self.target/'delivery.abc123/browser'
        browser.mkdir(parents=True)
        chromium = browser/'chromium'
        obj = self.target/'zig-cache/o'/('a'*32)/'test.o'
        obj.parent.mkdir(parents=True)
        library = browser/('libEGL' + self.cleanup.DYLIB)
        symlink = browser/('libGLESv2' + self.cleanup.DYLIB)
        evidence = [browser/'check.log', browser/'shot.png', browser/'other',
                    self.target/'chromium', library]
        for path in [chromium, obj, *evidence]:
            path.write_bytes(native_header({obj: 1, library: 6}.get(path, 2)))
            os.utime(path, (1, 1))
        os.link(library, browser/'linked')
        symlink.symlink_to(library)
        fresh = browser/('libvulkan.1.dylib' if sys.platform == 'darwin' else 'libvulkan.so.1')
        fresh.write_bytes(native_header(6))
        future = time.time() + 8 * self.cleanup.storage.DAY
        os.utime(fresh, (future, future))
        self.assertNotIn(chromium, self.cleanup.tool_outputs(self.target))
        self.assertFalse(self.plan())
        with patch('sys.stdout', new_callable=io.StringIO) as output, patch('time.time', return_value=future):
            def run(apply):
                self.cleanup.storage_command(self.root, {self.root}, apply=apply,
                                             report=False, tooling=True)
            run(False)
            self.assertIn('chromium', output.getvalue())
            self.assertIn('Tooling browser', output.getvalue())
            self.assertIn('Tooling Zig', output.getvalue())
            self.assertTrue(chromium.exists())
            with self.assertRaisesRegex(RuntimeError, 'worktree'):
                self.cleanup.storage_command(self.root, {self.root, self.tree}, apply=True,
                                             report=False, tooling=True)
            run(True)
        self.assertFalse(chromium.exists())
        self.assertFalse(obj.exists())
        self.assertTrue(all(path.exists() for path in evidence))
        self.assertTrue(symlink.is_symlink())
        self.assertTrue(fresh.exists())

    @patch('time.time', return_value=time.time() + 8 * 86400)
    def test_tool_cleanup_checks_cargo_tag_and_preserves_primary_units(self, _clock):
        main = self.executable_fixture('1')
        os.utime(main, (1, 1))
        for name in ('miri/x86_64-unknown-linux-gnu', 'llvm-cov-target'):
            folder = self.target/name
            copied = folder/main.relative_to(self.target)
            shutil.copytree(self.debug, folder/'debug')
            copied.with_suffix('.d').write_text(f'{copied}: crates/blkit-core/tests/engine.rs\n')
            root = self.target/Path(name).parts[0]
            self.assertNotIn(copied, self.cleanup.tool_outputs(self.target))
            (root/'CACHEDIR.TAG').write_text(self.cleanup.storage.TAG)
            plan = self.cleanup.tool_outputs(self.target)
            self.assertIn(copied, plan)
            self.assertNotIn(main, plan)
            with self.cleanup.idle(folder), self.assertRaises(BlockingIOError):
                self.cleanup.storage_command(self.root, {self.root}, apply=True, report=False, tooling=True)
            self.assertTrue(copied.exists())
            copied.write_bytes(b'unknown')
            os.utime(copied, (1, 1))
            self.assertNotIn(copied, self.cleanup.tool_outputs(self.target))

    def dependency(self, key, version='1.0.0', suffix='rlib', **overrides):
        name = 'example'
        unit = self.debug/'build'/name/(key*16)
        source = self.root/'registry/src/index.crates.io-1234'/f'example-{version}'/'src/lib.rs'
        source.parent.mkdir(parents=True, exist_ok=True)
        source.touch()
        out = unit/'out'
        out.mkdir(parents=True)
        binary = out/f'libexample.{suffix}'
        binary.write_bytes(b'rust\0' if suffix == 'rmeta' else b'!<arch>\n')
        (out/'example.d').write_text(f'{binary}: {source}\n')
        fp = unit/'fingerprint'
        fp.mkdir()
        (fp/'lib-example').write_text('0'*16)
        data = dict(rustc=1, features='[]', declared_features='[]', target=2, profile=3,
                    path=4, rustflags=[], config=5, compile_kind=0, deps=[[key]], local=[key])
        (fp/'lib-example.json').write_text(json.dumps({**data, **overrides}))
        return binary

    def test_native_library_requires_matching_format_and_type(self):
        suffix = 'dylib' if sys.platform == 'darwin' else 'so'
        binary = self.dependency('1', suffix=suffix)
        def files():
            return [p for _, p, _, _ in self.cleanup.outputs(binary.parents[1], self.root/'registry/src')]
        self.assertEqual(files(), [])
        if sys.platform == 'darwin':
            for content in (b'\x7fELF', native_header(2), native_header(6)[:4]):
                binary.write_bytes(content)
                self.assertEqual(files(), [])
        binary.write_bytes(native_header(6))
        self.assertEqual(files(), [binary])

    def test_active_binary_blocks_retirement(self):
        executable = self.debug / 'active test'
        # macOS kills relocated platform binaries. Build a disposable executable.
        subprocess.run(['rustc', '-o', executable, '-'], check=True,
                       input=b'fn main() {std::thread::sleep(std::time::Duration::from_secs(10))}')
        with subprocess.Popen([executable]) as child:
            try:
                self.assertIsNone(child.poll())
                with self.assertRaisesRegex(RuntimeError, 'still running'):
                    self.clean(apply=True)
            finally:
                child.terminate()

    @unittest.skipUnless(sys.platform == 'darwin', 'macOS process inspection')
    def test_uninspectable_or_active_cargo_blocks_cleanup(self):
        listing = f'{os.getpid()} S /some path/bin/cargo\n'.encode()
        with patch.object(subprocess, 'check_output', return_value=listing):
            with self.assertRaisesRegex(RuntimeError, 'still running'):
                self.cleanup.storage.ensure_idle(Path.cwd() / 'target')
            with patch.object(subprocess, 'run', return_value=subprocess.CompletedProcess([], 1, b'')):
                with self.assertRaisesRegex(RuntimeError, 'cannot inspect'):
                    self.clean(apply=True)

    def test_storage_retires_only_verified_outputs_and_obsolete_registry_versions(self):
        old = self.dependency('1')
        obsolete = self.dependency('2','0.9.0',path=7,target=8)
        current = self.dependency('3')
        unknown = self.dependency('4',unexpected=True)
        extras = self.dependency('5',features='["a"]',declared_features='["a"]')
        missing = self.dependency('6')
        missing.with_name('example.d').unlink()
        linked = self.dependency('7')
        os.link(linked,self.root/'keep')
        foreign = self.dependency('8')
        foreign.with_name('example.d').write_text(f'{foreign}: /tmp/not-my-crate.rs\n')
        for file in (old,obsolete,unknown,extras,missing,linked,foreign):
            os.utime(file,(1,1))
        with patch.dict(os.environ,CARGO_HOME=str(self.root)):
            self.assertFalse(self.plan())
            self.enable_inventory([current])
            self.assertEqual(set(self.plan()), {old,obsolete})
            with patch('sys.stdout', new_callable=io.StringIO) as out:
                self.cleanup.storage_command(self.root, {self.root}, apply=False, report=True, details=True)
            self.assertIn('headroom', out.getvalue())
            self.assertIn('profile=3', out.getvalue())
            self.assertTrue(old.exists())
            with patch('sys.stdout',new_callable=io.StringIO):
                self.cleanup.storage_command(self.root,{self.root},apply=True,report=False)
            self.assertFalse(old.exists() or obsolete.exists())
            self.assertTrue(all(p.exists() for p in (current,unknown,extras,linked,missing,foreign)))
            self.assertFalse(self.plan())

    def test_storage_preserves_unrecognised_sources_and_malformed_metadata(self):
        malformed = self.dependency('1', 'malformed')
        corrupt = self.dependency('2', '0.9.0', rustc=True)
        current = self.dependency('3')
        for file in (malformed, corrupt):
            os.utime(file, (1, 1))
        alias = self.root / 'cargo-home'
        alias.symlink_to(self.root)
        with patch.dict(os.environ, CARGO_HOME=str(alias)):
            self.enable_inventory([current])
            self.assertFalse(self.plan())
            old = self.dependency('4', '0.9.0')
            os.utime(old, (1, 1))
            self.assertEqual(list(self.plan()), [old])

    def test_storage_never_trusts_missing_evidence_or_changed_lockfile(self):
        current = self.dependency('1')
        old = self.dependency('2')
        os.utime(old,(1,1))
        with patch.dict(os.environ,CARGO_HOME=str(self.root)):
            self.enable_inventory([current])
            self.assertEqual(list(self.plan()), [old])
            (self.target/'.blkit-storage/full.json').unlink()
            self.assertFalse(self.plan())
            self.enable_inventory([current])
            (self.root/'Cargo.lock').write_text('changed')
            self.assertFalse(self.plan())
            current.unlink()
            self.assertFalse(self.plan())


    def test_log_cleanup_also_protects_recently_used_test_variants(self):
        old = self.executable_fixture('1')
        current = self.executable_fixture('2')
        os.utime(old, (1, 1))
        self.log.write_text(f'     Running tests/engine.rs ({current})\n'
                            'test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out\n'
                            'blkit test target peak: 1.00 GiB\ncargo-test-exit=0\n')
        self.enable_inventory([old])
        self.enable_inventory([current])
        for strict in (True, False):
            with patch('sys.stdout', new_callable=io.StringIO):
                self.cleanup.clean(self.root, {self.root}, self.log, True, superseded_tests=strict)
            self.assertTrue(old.exists())

    def test_shared_target_requires_matching_cargo_records_and_passed_replacement(self):
        # A dependency-only rebuild can supersede a test within minutes.
        binary = self.executable_fixture
        old = binary('1')
        feature = binary('2', features='["extra"]')
        profile = binary('3', profile=42)
        missing = self.artifact('4', 'crates/blkit-core/tests/engine.rs', name='engine')
        broken = binary('5')
        next((broken.parent.parent / 'fingerprint').glob('*.json')).write_text('{')
        unknown = binary('8', unexpected=1)
        changed_flags = binary('9', rustflags=['-Ctarget-cpu=native'])
        current = binary('6')
        newer = binary('7')
        now = current.stat().st_mtime_ns
        for item in [old, feature, profile, missing, broken, unknown, changed_flags]:
            os.utime(item, ns=(now - 1000000000, now - 1000000000))

        def clean(apply=False):
            with patch('sys.stdout', new_callable=io.StringIO) as output:
                self.cleanup.clean(self.root, {self.root, self.tree}, self.log, apply,
                                   superseded_tests=True)
                return output.getvalue()

        self.log.write_text(f'     Running tests/engine.rs ({current})\n'
                            'test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out\n'
                            'blkit test target peak: 1.00 GiB\ncargo-test-exit=0\n')
        complete = self.log.read_text()
        self.log.write_text(complete.replace('0 filtered out', '3 filtered out'))
        with self.assertRaises(RuntimeError):
            clean(True)
        self.log.write_text(complete)
        self.assertIn(old.name, clean())
        self.assertTrue(old.exists())
        import fcntl
        with (self.debug / '.cargo-lock').open('rb') as busy:
            fcntl.flock(busy, fcntl.LOCK_EX)
            with self.assertRaises(BlockingIOError):
                clean(True)
        self.assertTrue(old.exists())
        clean(True)
        self.assertFalse(old.exists())
        preserved = [feature, profile, missing, broken, unknown, changed_flags, newer, current]
        self.assertTrue(all(p.exists() for p in preserved))
        self.assertIn('0 files', clean(True))
        with self.assertRaises(RuntimeError):
            self.cleanup.clean(self.root, {self.root}, None, True, superseded_tests=True)

    def test_only_retire_obsolete_features_after_every_worktree_moves_on(self):
        old = self.executable_fixture('1', features='["a"]', declared_features='["a"]')
        current = self.executable_fixture('2', features='["a","b"]', declared_features='["a","b"]')
        selectable = self.executable_fixture('3', features='["a"]', declared_features='["a","b"]')
        for item in [old, selectable]:
            os.utime(item, (1, 1))
        self.log.write_text(f'     Running tests/engine.rs ({current})\n'
                            'test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out\n'
                            'blkit test target peak: 1.00 GiB\ncargo-test-exit=0\n')

        def retire():
            with patch('sys.stdout', new_callable=io.StringIO):
                self.cleanup.clean(self.root, {self.root, self.tree}, self.log, True,
                                   superseded_tests=True)
        for tree in [self.root, self.tree]:
            manifest = tree / 'crates/blkit-core/Cargo.toml'
            manifest.parent.mkdir(parents=True)
            manifest.write_text('[features]\na = []\n')
            retire()
            self.assertTrue(old.exists())
            manifest.write_text('[features]\na = []\nb = []\n')
        manifest.write_text('invalid')
        retire()
        self.assertTrue(old.exists())
        manifest.write_text('[features]\na = []\nb = []\n')
        retire()
        self.assertFalse(old.exists())
        self.assertTrue(selectable.exists() and current.exists())

    def test_library_test_needs_matching_unit_pass_and_dep_info(self):
        old, other, current = [self.executable_fixture(k, unit=True) for k in '123']
        os.utime(old, (1, 1))
        os.utime(other, (1, 1))
        other.with_suffix('.d').write_text(f'{other}: crates/blkit-transpiler/src/main.rs\n')
        self.log.write_text(f'     Running unittests src/lib.rs ({current})\n'
                            'test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out\n'
                            'blkit test target peak: 1.00 GiB\ncargo-test-exit=0\n')
        with patch('sys.stdout', new_callable=io.StringIO):
            self.cleanup.clean(self.root, {self.root, self.tree}, self.log, True,
                               superseded_tests=True)
        self.assertFalse(old.exists())
        self.assertTrue(other.exists() and current.exists())

    def test_removed_worktree_only_and_idempotent(self):
        source = 'crates/blkit-core/src/lib.rs'
        gone = self.artifact('a', self.tree / source)
        keep = [self.artifact('b', self.root / source), self.artifact('c', source),
                self.artifact('d', self.root / 'unrelated' / source),
                self.artifact('e', self.tree / source, crate='turso_core')]
        unknown = self.artifact('f', self.tree / source)
        unknown.write_text('unknown data')
        keep.append(unknown)
        self.assertIn(gone.name, self.clean())
        self.assertTrue(gone.exists())
        self.clean(apply=True, registered=[self.tree])
        self.assertTrue(gone.exists())
        self.tree.mkdir(parents=True)
        self.clean(apply=True)
        self.assertTrue(gone.exists())
        self.tree.rmdir()
        self.clean(apply=True)
        self.assertFalse(gone.exists())
        self.clean(apply=True)
        self.assertTrue(all(p.exists() for p in keep))

    def test_skip_links_and_refuse_busy_or_untagged_target(self):
        source = self.tree / 'crates/blkit-core/src/lib.rs'
        item = self.artifact('1', source)
        linked = self.artifact('2', source)
        other = self.root / 'unrelated'
        linked.rename(other)
        linked.symlink_to(other)
        alias = self.root / 'alias'
        os.link(item, alias)
        self.clean(apply=True)
        self.assertTrue(linked.is_symlink() and item.exists() and other.exists())
        alias.unlink()
        import fcntl
        with (self.debug / '.cargo-build-lock').open('rb') as active:
            fcntl.flock(active, fcntl.LOCK_EX)
            with self.assertRaises(BlockingIOError):
                self.clean(apply=True)
        (self.target / 'CACHEDIR.TAG').unlink()
        with self.assertRaises((RuntimeError, OSError)):
            self.clean(apply=True)
        self.assertTrue(item.exists())

    def test_replacement_requires_successful_evidence_and_old_binary(self):
        old, recent, current = [self.artifact(k, 'crates/blkit-core/tests/engine.rs', name='engine')
                                for k in '123']
        os.utime(old, (1, 1))
        log = f'     Running tests/engine.rs ({current.relative_to(self.root)})\n'
        self.clean(apply=True)
        self.assertTrue(old.exists())
        complete = log + 'test result: ok. 1 passed; 0 failed\nblkit test target peak: 1.00 GiB\n'
        for bad in [log, complete, complete + 'cargo-test-exit=1\n',
                    log + 'test result: FAILED. 0 passed; 1 failed\n']:
            self.log.write_text(bad)
            with self.assertRaises(RuntimeError):
                self.clean(apply=True, log=self.log)
        self.assertTrue(old.exists())
        self.log.write_text(complete + 'cargo-test-exit=0\n')
        with self.assertRaises(RuntimeError):
            self.clean(apply=True, log=self.log, registered=[self.tree])
        self.assertTrue(old.exists())
        self.clean(apply=True, log=self.log)
        self.assertFalse(old.exists())
        self.assertTrue(current.exists() and recent.exists())


if __name__ == '__main__':
    unittest.main()
