"""Behavioral checks for the build budget and disposable-package lifecycle."""
import importlib.util
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time
import unittest

SPEC = importlib.util.spec_from_file_location('cargo_test', Path(__file__).with_name('cargo-test.py'))
BUILD = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(BUILD)


class CargoResources(unittest.TestCase):
    def test_sampling_tolerates_removed_directories_but_not_inaccessible_ones(self):
        with tempfile.TemporaryDirectory(prefix='blkit-sampling-test-') as tmp:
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
        BUILD.check_limits(20 * BUILD.GIB, [('host', 10 * BUILD.GIB)])
        with self.assertRaises(RuntimeError):
            BUILD.check_limits(20 * BUILD.GIB + 1, [('host', 100 * BUILD.GIB)])

    @unittest.skipUnless(os.name == 'posix', 'process-group assertion uses /proc')
    def test_budget_stops_build_and_its_grandchild(self):
        with tempfile.TemporaryDirectory(prefix='blkit-budget-test-') as tmp:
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
                          max_target=32768, min_free=0, interval=0.05)
            pid = int((root / 'child.pid').read_text())
            state = Path(f'/proc/{pid}/stat')
            # A killed orphan can briefly remain as an inert zombie until PID 1 reaps it.
            try:
                self.assertTrue(not state.exists() or state.read_text().split()[2] == 'Z')
            finally:
                try:
                    os.kill(pid, 9)
                except ProcessLookupError:
                    pass

    @unittest.skipUnless(os.name == 'posix', 'process-group assertion uses /proc')
    def test_terminating_guard_does_not_orphan_build(self):
        with tempfile.TemporaryDirectory(prefix='blkit-interrupt-test-') as tmp:
            root = Path(tmp)
            child = root / 'child.py'
            child.write_text('import pathlib, os, time\n'
                             f'pathlib.Path({str(root / "child.pid")!r}).write_text(str(os.getpid()))\n'
                             'time.sleep(60)\n')
            runner = root / 'runner.py'
            runner.write_text('import runpy, os, sys\nfrom pathlib import Path\n'
                              f'm = runpy.run_path({str(BUILD.ROOT / "tools/cargo-test.py")!r})\n'
                              f'm["run"]([sys.executable, {str(child)!r}], Path({str(root / "target")!r}), os.environ.copy(), min_free=0)\n')
            guard = subprocess.Popen([sys.executable, str(runner)], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
            try:
                deadline = time.monotonic() + 5
                while not (root / 'child.pid').exists() and time.monotonic() < deadline:
                    time.sleep(0.01)
                self.assertTrue((root / 'child.pid').exists())
                pid = int((root / 'child.pid').read_text())
                guard.terminate()
                guard.wait(timeout=5)
                state = Path(f'/proc/{pid}/stat')
                self.assertTrue(not state.exists() or state.read_text().split()[2] == 'Z', 'build was orphaned')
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
        with tempfile.TemporaryDirectory(prefix='blkit-clean-test-') as tmp:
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
                project = root / f'consumer_{index}'
                name = f'disposable_consumer_{index}'
                self.crate(project, name, source, f'\n[dependencies]\nretained_dependency = {{ path = {json.dumps(str(dependency))} }}\n')
                result = subprocess.run([sys.executable, str(BUILD.ROOT / 'tools/cargo-test.py'),
                                         '--nested', '--clean-generated', 'test', '--offline',
                                         '--manifest-path', str(project / 'Cargo.toml')],
                                        env=env, capture_output=True)
                self.assertEqual(result.returncode == 0, index in [0, 3], result.stderr.decode())
                self.assertTrue((project / 'src/lib.rs').exists(), 'failure/source evidence must survive cleanup')
                artifacts = list((target / 'debug/deps').iterdir())
                self.assertFalse(any(name in path.name for path in artifacts))
                self.assertTrue(any('retained_sibling' in path.name for path in artifacts))
                self.assertTrue(any('retained_dependency' in path.name for path in artifacts))
                self.assertFalse(any(name in path.name for path in (target / 'debug/.fingerprint').iterdir()))
                incremental = target / 'debug/incremental'
                self.assertFalse(incremental.exists() and any(incremental.iterdir()))
            # A build (unlike a disposable test) must retain its executable for later use.
            executable = root / 'executable'
            self.crate(executable, 'retained_executable', 'fn main() { println!("still available"); }', binary=True)
            result = subprocess.run([sys.executable, str(BUILD.ROOT / 'tools/cargo-test.py'),
                                     '--nested', 'build', '--offline', '--manifest-path',
                                     str(executable / 'Cargo.toml')], env=env, capture_output=True)
            self.assertEqual(result.returncode, 0, result.stderr.decode())
            binary = target / 'debug' / ('retained_executable.exe' if os.name == 'nt' else 'retained_executable')
            self.assertEqual(subprocess.check_output([binary]).strip(), b'still available')

    @staticmethod
    def crate(root, name, source, dependencies='', binary=False):
        (root / 'src').mkdir(parents=True)
        (root / 'Cargo.toml').write_text(f'[package]\nname = "{name}"\nversion = "0.0.0"\nedition = "2024"\n{dependencies}')
        (root / 'src' / ('main.rs' if binary else 'lib.rs')).write_text(source)

    def cargo(self, args, env):
        result = subprocess.run(['cargo', *args], env=env, capture_output=True)
        self.assertEqual(result.returncode, 0, result.stderr.decode())


if __name__ == '__main__':
    unittest.main()
