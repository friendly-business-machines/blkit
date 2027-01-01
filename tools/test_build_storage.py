"""Integration tests for BLKit's Cargo inventory and recovery."""
import io
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time
import unittest
from unittest.mock import patch

import blkit_storage as storage


@unittest.skipUnless(sys.platform in ("linux", "darwin"), "supported Cargo layout")
class Tracking(unittest.TestCase):
    def setUp(self):
        parent = Path(os.environ.get('CARGO_TARGET_DIR', Path(__file__).resolve().parents[1] / 'target'))
        tmp = tempfile.TemporaryDirectory(dir=parent if parent.is_dir() else None)
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name).resolve()
        self.target = self.root / 'target'
        self.build = self.target / 'debug/build'
        self.build.mkdir(parents=True)
        (self.root / 'Cargo.lock').write_text('[[package]]\nname="example"\nversion="1.0.0"\n')
        self.units = ['example/' + letter * 16 for letter in 'abc']
        for unit in self.units:
            (self.build / unit / 'fingerprint').mkdir(parents=True)
            (self.build / unit / 'fingerprint/lib-example').write_text('a' * 16)

    @unittest.skipUnless(sys.platform == "linux", "inotify")
    def test_reads_and_new_units_only_and_no_command_secrets(self):
        with storage.tracking(self.target, self.root, ['test','--','secret-value']) as usage:
            (self.build / self.units[0] / 'fingerprint/lib-example').read_bytes()
            new = 'example/' + 'd' * 16
            (self.build / new / 'fingerprint').mkdir(parents=True)
            usage.finish(0, 1024)
        history = storage.history(self.target)
        self.assertEqual(set(history['test']['latest']['units']), {self.units[0], new})
        self.assertNotIn('secret-value', str(history))
        self.assertEqual(history['test']['latest']['growth'], 1024)

    def test_failed_run_never_replaces_success_and_old_observations_expire(self):
        a,b,c = self.units
        for name, code in [(a,0),(b,0),(c,1)]:
            storage.record(self.target, self.root, 'full', [name], code, 10)
        info = storage.history(self.target)['full']
        self.assertEqual(info['latest']['units'], [b])
        self.assertEqual(info['previous']['units'], [a])
        self.assertIn(c, info['seen'])
        self.assertFalse(storage.confirmed(self.root, 'full', info))
        storage.record(self.target, self.root, 'full', [b], 0, 5)
        info = storage.history(self.target)['full']
        self.assertTrue(storage.confirmed(self.root, 'full', info))
        self.assertEqual(storage.protected({'full': info}), {a,b,c})
        with patch.object(time, 'time', return_value=time.time()+10*86400):
            self.assertEqual(storage.protected({'full': info}), {b})
            self.assertFalse(storage.confirmed(self.root, 'full', info))
        (self.root / 'Cargo.lock').write_text('different')
        self.assertFalse(storage.confirmed(self.root, 'full', info))

    def test_expire_previous_runs_and_ad_hoc_history_without_losing_shared_usage(self):
        old, current, ad_hoc = self.units
        storage.record(self.target, self.root, 'full', [old], 0, 0)
        storage.record(self.target, self.root, 'full', [current], 0, 0)
        storage.record(self.target, self.root, 'nextest', [current, ad_hoc], 0, 0)
        runs = storage.history(self.target)
        self.assertEqual(storage.protected(runs), set(self.units))
        with patch('time.time', return_value=time.time() + 3 * storage.DAY):
            self.assertEqual(storage.protected(runs), {old, current})
        with patch('time.time', return_value=time.time() + 8 * storage.DAY):
            self.assertEqual(storage.protected(runs), {current})

    @unittest.skipUnless(sys.platform == 'darwin', 'Cargo message tracking')
    def test_warm_artifacts_nested_builds_and_program_output(self):
        from blkit_cargo_messages import Messages
        with storage.tracking(self.target, self.root, ['test', '--', 'secret']) as usage:
            for i, unit in enumerate(self.units):
                msg = Messages(self.target, usage.reports, nested=i > 0)
                path = self.build / unit / 'out/libexample.rlib'
                line = json.dumps(dict(reason='compiler-artifact', filenames=[str(path)], fresh=True,
                                       target={'name':'example'})).encode() + b'\n'
                start = b'{"reason":"build-started","run_id":"secret"}\n'
                finish = json.dumps(dict(reason='build-finished', success=i != 2)).encode() + b'\n'
                output = io.BytesIO()
                msg.collect(io.BytesIO(start + line + finish + b'program output\n' + line), output)
                msg.finish(0 if i != 2 else 101)
                self.assertEqual(output.getvalue(), b'program output\n' + line)
            extra = 'unrelated/' + 'd' * 16
            (self.build / extra / 'fingerprint').mkdir(parents=True)
            usage.finish(0, 32)
        info = storage.history(self.target)['test']
        self.assertEqual(info['latest']['units'], self.units[:2])
        self.assertEqual(set(info['seen']), {*self.units, extra})
        self.assertNotIn('secret', str(info))
        self.assertNotIn(str(self.root), str(info))

    @unittest.skipUnless(sys.platform == 'darwin', 'Cargo message tracking')
    def test_nested_target_has_its_own_storage(self):
        from blkit_cargo_messages import observe
        with storage.tracking(self.target, self.root, ['test']) as usage:
            command = ['cargo', 'build']
            env = {'BLKIT_CARGO_REPORTS': str(usage.reports)}
            self.assertIsNone(observe(command, self.target / 'fixture', env, nested=True))
            self.assertEqual(command, ['cargo', 'build'])
            self.assertFalse(list(usage.reports.iterdir()))

    @unittest.skipUnless(sys.platform == 'darwin', 'Cargo message tracking')
    def test_nextest_format_and_unhashed_outputs(self):
        from blkit_cargo_messages import observe
        for unit in self.units:
            (self.build / unit / 'fingerprint/lib-example.json').touch()
        with storage.tracking(self.target, self.root, ['nextest', 'run']) as usage:
            command = ['cargo', 'nextest', 'run', '--', '--message-format=short']
            msg = observe(command, self.target, {'BLKIT_CARGO_REPORTS': str(usage.reports)}, nested=False)
            self.assertEqual(command[3:], ['--cargo-message-format=json-render-diagnostics',
                                           '--', '--message-format=short'])
            data = (b'{"reason":"compiler-artifact","filenames":["debug/libexample.rlib"],'
                    b'"target":{"name":"example"}}\n{"reason":"build-finished","success":true}\n')
            msg.collect(io.BytesIO(data), io.BytesIO())
            msg.finish(0)
            usage.finish(0, 0)
        info = storage.history(self.target)['nextest']
        self.assertFalse(info['ok'])
        self.assertEqual(set(info['seen']), set(self.units))

    @unittest.skipUnless(sys.platform == 'darwin', 'Cargo message tracking')
    def test_explicit_json_and_incomplete_build(self):
        from blkit_cargo_messages import observe
        with storage.tracking(self.target, self.root, ['check']) as usage:
            command = ['cargo', 'check', '--message-format', 'json']
            msg = observe(command, self.target, {'BLKIT_CARGO_REPORTS': str(usage.reports)}, nested=False)
            data = b'{"reason":"compiler-message","message":"secret"}\n{"reason":"broken"}\n'
            output = io.BytesIO()
            msg.collect(io.BytesIO(data), output)
            msg.finish(0)
            self.assertEqual(output.getvalue(), data)
            usage.finish(0, 0)
        self.assertTrue((self.target / '.blkit-storage/check.incomplete').exists())
        self.assertNotIn('secret', str(storage.history(self.target)))

    @unittest.skipUnless(sys.platform == 'darwin', 'Cargo message tracking')
    def test_cargo_rejection_before_build_has_no_artifacts(self):
        from blkit_cargo_messages import Messages
        for status in (101, -9, 0):
            with self.subTest(status=status), storage.tracking(self.target, self.root, ['test']) as usage:
                (usage.reports / 'primary').write_text(json.dumps([True, self.units, []]))
                msg = Messages(self.target, usage.reports, nested=True)
                msg.collect(io.BytesIO(), io.BytesIO())
                msg.finish(status)
                usage.finish(0, 0)
            self.assertEqual(storage.history(self.target)['test']['ok'], status == 101)

    @unittest.skipUnless(sys.platform == 'darwin', 'Cargo message tracking')
    def test_interrupted_nested_observation_cannot_certify_a_run(self):
        from blkit_cargo_messages import Messages
        with storage.tracking(self.target, self.root, ['test']) as usage:
            (usage.reports / 'primary').write_text(json.dumps([True, self.units, []]))
            Messages(self.target, usage.reports, nested=True)
            usage.finish(0, 0)
        self.assertFalse(storage.history(self.target)['test']['ok'])
        self.assertTrue((self.target / '.blkit-storage/test.incomplete').exists())

    def test_owner_liveness(self):
        self.assertTrue(storage.owner_alive(os.getpid()))
        with subprocess.Popen([sys.executable, '-c', 'pass']) as child:
            child.wait()
            self.assertFalse(storage.owner_alive(child.pid))

    def test_measure_absolute_peak_separately_from_growth(self):
        with storage.tracking(self.target, self.root, ['test'], start_size=4096) as usage:
            if usage.reports:
                (usage.reports / 'primary').write_text(json.dumps([True, self.units[:1], []]))
            else:
                (self.build / self.units[0] / 'fingerprint/lib-example').read_bytes()
            usage.finish(0, 1024)
        self.assertEqual(storage.history(self.target)['test']['latest']['peak'], 5120)

    @unittest.skipUnless(sys.platform == "linux", "inotify")
    def test_monitor_drains_bursts_while_a_build_is_busy(self):
        files = [self.build / unit / 'fingerprint/lib-example' for unit in self.units]
        with storage.tracking(self.target, self.root, ['test']) as usage:
            for i in range(20000):
                files[i % len(files)].read_bytes()
            usage.finish(0, 0)
        self.assertEqual(storage.history(self.target)['test']['latest']['units'], self.units)
        self.assertFalse((self.target / '.blkit-storage/test.incomplete').exists())

    def test_queue_overflow_blocks_cleanup_even_if_build_succeeds(self):
        with storage.tracking(self.target, self.root, ['test']) as usage:
            usage.lost = True
            usage.finish(0, 0)
        self.assertFalse(storage.history(self.target)['test']['ok'])
        self.assertTrue((self.target / '.blkit-storage/test.incomplete').exists())

    def test_operation_identity_is_conservative(self):
        full = 'test --all --workspace -- --test-threads=1'.split()
        self.assertEqual(storage.operation(full), 'full')
        for command in [full + ['filter'], full + ['--ignored'], full[:-1], ['test','--workspace']]:
            self.assertNotEqual(storage.operation(command), 'full')
        self.assertEqual(storage.operation(['nextest','run','--locked','--workspace','--profile','local']), 'local')
        self.assertEqual(storage.operation(['test','--locked','-p','blkit-transpiler','--test','generated',
                                            '--','--test-threads=1']), 'generated')

    def test_workspace_manifest_change_requires_reverification(self):
        manifest = self.root / 'Cargo.toml'
        manifest.write_text('[workspace]\nmembers=[]\n')
        storage.record(self.target, self.root, 'full', self.units, 0, 1)
        info = storage.history(self.target)['full']
        manifest.write_text('[workspace]\nmembers=[]\nresolver="2"\n')
        self.assertFalse(storage.confirmed(self.root, 'full', info))

    @unittest.skipUnless(sys.platform == "linux", "inotify")
    def test_missing_coverage_and_inotify_failure_block_retirement(self):
        storage.record(self.target, self.root, 'full', self.units, 0, 100)
        with patch.object(storage, 'observe', side_effect=OSError("watch limit")):
            with storage.tracking(self.target, self.root, ['test','--all','--workspace','--','--test-threads=1']) as usage:
                usage.finish(0, 0)
        self.assertFalse(storage.confirmed(self.root, 'full', storage.history(self.target)['full']))

    def test_abandoned_manifest_requires_unchanged_registered_identity(self):
        scratch = self.target/'blkit-tmp/run-abc'
        package = 'remote_worker_1234_Abc123'
        manifest = scratch/package/'.blkit/Cargo.toml'
        manifest.parent.mkdir(parents=True)
        original = f'[package]\nname="{package}"\nversion="0.0.0"\n'
        manifest.write_text(original)
        storage.register(self.target, scratch, manifest)
        self.assertEqual(list(storage.pending(self.target)), [(manifest,package)])
        manifest.write_text(original.replace(package, 'serde'))
        self.assertFalse(list(storage.pending(self.target)))
        storage.register(self.target, scratch, manifest)
        self.assertFalse(list(storage.pending(self.target)))
        manifest.write_text(original)
        storage.unregister(self.target, manifest)
        self.assertFalse(list(storage.pending(self.target)))

    def test_unregistered_or_ambiguous_packages_are_untouched(self):
        for name in ['blkit-core','serde','unrelated','remote_worker_1234_Abc123']:
            scratch = self.target/'blkit-tmp/run-a'
            manifest = scratch/name/'.blkit/Cargo.toml'
            manifest.parent.mkdir(parents=True)
            manifest.write_text(f'[package]\nname="{name}"\nversion="0.0.0"\n')
            (self.build/name).mkdir()
            storage.register(self.target, scratch, manifest)
        self.assertFalse(list(storage.pending(self.target)))


    def test_recovery_releases_only_registered_package_and_keeps_diagnostics(self):
        scratch = self.target / 'blkit-tmp/run-abc'
        name = 'remote_worker_1234_Abc123'
        project = scratch / name / '.blkit'
        manifest = project / 'Cargo.toml'
        (project / 'src').mkdir(parents=True)
        (project / 'src/main.rs').write_text('fn main() {}')
        manifest.write_text(f'[package]\nname="{name}"\nversion="0.0.0"\nedition="2024"\n')
        runner = str(Path(__file__).with_name('cargo-test.py'))
        env = dict(os.environ, CARGO_TARGET_DIR=str(self.target), TMPDIR=str(scratch))
        try:
            # Initialise Cargo's tag for the temporary target.
            (self.target/'CACHEDIR.TAG').write_text(storage.TAG)
            subprocess.run([sys.executable, runner,'--nested','build','--offline','--manifest-path',str(manifest)],
                           env=env,check=True,capture_output=True)
            binary = self.target/'debug'/name
            self.assertTrue(binary.exists())
            self.assertEqual(list(storage.pending(self.target)), [(manifest, name)])
            (scratch/'diagnostics').write_text('retain')
            storage.recover(self.target)
            self.assertTrue(binary.exists(), 'the fixture owner is still alive')
            with patch.object(storage, 'owner_alive', return_value=False):
                storage.recover(self.target)
            self.assertFalse(binary.exists())
            self.assertTrue(manifest.exists())
            self.assertTrue((scratch/'diagnostics').exists())
            self.assertFalse(list(storage.pending(self.target)))
        except subprocess.CalledProcessError as error:
            self.fail(error.stderr.decode())

    def test_cleanup_serializes_with_guard_and_ignores_unsafe_inventory(self):
        with storage.guard(self.target):
            with self.assertRaises(RuntimeError):
                with storage.guard(self.target):
                    self.fail('overlapping cleanup')
        target = self.root/'other'
        target.mkdir()
        (target/'.blkit-storage').symlink_to(self.target)
        with self.assertRaises(RuntimeError):
            storage.history(target)
