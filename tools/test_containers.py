"""Container policy checks use a fake engine and isolated owner records."""
import fcntl
import io
import subprocess
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import blkit_containers as containers


class Inventory(unittest.TestCase):
    def test_other_worktree_can_finish_between_list_and_inspect(self):
        disappeared = subprocess.CalledProcessError(1, 'inspect')
        with patch.object(containers, 'engine', side_effect=['1'*64, disappeared, '']):
            self.assertEqual(containers.inventory(), {})

    def test_repeated_inspection_failure_stops_cleanup(self):
        failed = subprocess.CalledProcessError(1, 'inspect')
        with patch.object(containers, 'engine', side_effect=['1'*64, failed, '1'*64, failed]):
            with self.assertRaises(subprocess.CalledProcessError):
                containers.inventory()

    def test_removal_uses_exact_id_and_disposable_volumes(self):
        with patch.object(containers, 'engine') as command:
            with self.assertRaises(RuntimeError):
                containers.remove('abc')
            command.assert_not_called()
            containers.remove('b'*64)
            command.assert_called_once_with('rm', '--force', '--volumes', 'b'*64)


class Lifecycle(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.target = Path(temp.name).resolve()
        self.folder = self.target / '.blkit-containers'
        self.folder.mkdir(mode=0o700)
        self.items = {}
        self.removed = []
        for name, callback in [('inventory', lambda: dict(self.items)), ('remove', self.remove)]:
            stub = patch.object(containers, name, side_effect=callback)
            stub.start()
            self.addCleanup(stub.stop)
        output = patch('sys.stderr', new_callable=io.StringIO)
        self.output = output.start()
        self.addCleanup(output.stop)

    def remove(self, key):
        self.removed.append(key)
        del self.items[key]

    def create(self, service='postgres', run='a'*32, *, pid=123):
        key = f'{len(self.items) + 1:064x}'
        token = key[-32:]
        marker = self.folder / f'{run}.{pid}.{token}'
        marker.touch(mode=0o600)
        labels = {f'org.blkit.test.{k}': v for k, v in dict(
            project='blkit', service=service, pid=str(pid), run=run, owner=token, created='12345').items()}
        labels['org.testcontainers.managed-by'] = 'testcontainers'
        self.items[key] = dict(Id=key, Name=f'/blkit-test-v1-{service}-1',
                               Config=dict(Image=containers.IMAGES[service], Labels=labels),
                               State=dict(Status='running'))
        return key, marker

    def test_preview_never_deletes_and_apply_checks_both_services(self):
        pg, _ = self.create()
        sea, _ = self.create('seaweedfs')
        self.items[pg]['State']['Status'] = 'created'
        containers.sweep(self.target)
        self.assertFalse(self.removed)
        self.assertIn('abandoned', self.output.getvalue())
        containers.sweep(self.target, apply=True)
        self.assertEqual(set(self.removed), {pg, sea})
        self.assertFalse(list(self.folder.iterdir()))
        containers.sweep(self.target, apply=True)

    def test_do_not_touch_live_mismatched_or_foreign_containers(self):
        live, lock = self.create()
        wrong, _ = self.create()
        self.items[wrong]['Config']['Image'] = 'other:latest'
        unknown, marker = self.create()
        marker.unlink()
        missing, _ = self.create()
        self.items[missing]['Config']['Labels'].pop('org.blkit.test.created')
        foreign, _ = self.create()
        self.items[foreign]['Name'] = '/unrelated'
        with lock.open() as file:
            fcntl.flock(file, fcntl.LOCK_EX)
            containers.sweep(self.target, apply=True)
        self.assertEqual(set(self.items), {live, wrong, unknown, missing, foreign})
        self.assertTrue(lock.exists())

    def test_run_finally_recovers_on_success_failure_and_interrupt(self):
        for error in [None, RuntimeError('failed'), KeyboardInterrupt()]:
            env = {}
            stale, _ = self.create()
            try:
                with containers.session(self.target, env, preflight=True):
                    self.assertNotIn(stale, self.items)
                    key, _ = self.create('seaweedfs', env['BLKIT_TEST_CONTAINER_RUN'])
                    if error:
                        raise error
            except (RuntimeError, KeyboardInterrupt) as raised:
                self.assertIs(raised, error)
            self.assertNotIn(key, self.items)

    def test_verified_removal_required_and_preserve_receipt_on_failure(self):
        _, marker = self.create()
        with patch.object(containers, 'remove'), self.assertRaises(RuntimeError):
            containers.sweep(self.target, apply=True)
        self.assertTrue(marker.exists())

    def test_final_check_rejects_missing_or_invalid_ownership(self):
        env = {}
        with self.assertRaises(RuntimeError):
            with containers.session(self.target, env, preflight=True):
                _, marker = self.create(run=env['BLKIT_TEST_CONTAINER_RUN'])
                marker.unlink()
        with self.assertRaises(RuntimeError):
            with containers.session(self.target, env, preflight=True):
                key, marker = self.create(run=env['BLKIT_TEST_CONTAINER_RUN'])
                self.items[key]['Name'] = '/unrelated'
        self.assertTrue(marker.exists())
        self.assertFalse(self.removed)

    def test_no_engine_for_container_free_runs_and_no_cross_run_cleanup(self):
        env = {}
        with patch.object(containers, 'inventory') as inventory:
            with containers.session(self.target, env, preflight=False):
                pass
            inventory.assert_not_called()
        with containers.session(self.target, env, preflight=False):
            key, _ = self.create()
            self.create('seaweedfs', env['BLKIT_TEST_CONTAINER_RUN'])
        self.assertEqual(list(self.items), [key])

    def test_symlinked_receipt_is_never_authority(self):
        _, marker = self.create()
        marker.unlink()
        source = self.target/'user-data'
        source.touch()
        marker.symlink_to(source)
        containers.sweep(self.target, apply=True)
        self.assertFalse(self.removed)
        self.assertTrue(source.exists())
