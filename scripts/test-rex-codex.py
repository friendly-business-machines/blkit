"""Exercise the project hook without connecting to Rex or a Codex daemon."""

import json
import os
from pathlib import Path
import shutil
import sqlite3
import subprocess
import tempfile
import unittest


ROOT = Path(__file__).resolve().parents[1]
THREAD = "01234567-89ab-7cde-8123-456789abcdef"


class RexCodexTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name).resolve() / "primary checkout"
        self.home = self.root / ".codex/home"
        self.transcript = self.home / "sessions" / f"rollout-date-{THREAD}.jsonl"
        self.transcript.parent.mkdir(parents=True)
        self.transcript.touch()
        self.work = self.root / ".worktree/feature tree"
        self.git("init", "-q")
        self.git("-c", "user.name=Test", "-c", "user.email=test@example.com",
                 "commit", "--allow-empty", "-qm", "initial")
        self.git("worktree", "add", "-q", "--detach", self.work)
        (self.work / "src").mkdir()
        hook = json.loads((ROOT / ".codex/hooks.json").read_text())
        group = hook["hooks"]["SessionStart"][1]
        self.assertEqual(group["matcher"], "^startup$")
        self.assertTrue(group["hooks"][0]["async"])
        self.command = group["hooks"][0]["command"]
        (self.root / "scripts").mkdir()
        shutil.copy(ROOT / "scripts/rex-codex.py", self.root / "scripts")
        self.calls = self.root / "calls"
        rex = self.root / "rex"
        rex.write_text("""#!/bin/sh
set -eu
case "$*" in
    '--autostart=false window ls -s blkit --json')
        cat "$HOME/windows" ;;
    '--autostart=false window new '*)
        printf '%s\\n' "$@" >> "$HOME/calls" ;;
    *) exit 1 ;;
esac
""")
        rex.chmod(0o755)
        self.windows = self.root / "windows"
        self.windows.write_text(json.dumps({
            "session_id": "session:123", "label": "blkit", "windows": []
        }))
        self.db = sqlite3.connect(self.home / "logs_2.sqlite")
        self.addCleanup(self.db.close)
        self.db.execute("CREATE TABLE logs(thread_id TEXT, feedback_log_body TEXT)")

    def git(self, *args):
        subprocess.run(["git", *args], cwd=self.root, check=True,
                       env=dict(os.environ, HOME=str(self.root)))

    def record(self, client, thread=THREAD, method="thread/start"):
        body = (f'app_server.request{{otel.kind="server" rpc.method="{method}" '
                f'app_server.client_name="{client}" app_server.client_version="dev"}}:init')
        self.db.execute("INSERT INTO logs VALUES (?, ?)", (thread, body))
        self.db.commit()

    def invoke(self, source="startup", thread=THREAD):
        event = {
            "source": source, "session_id": thread, "hook_event_name": "SessionStart",
            "transcript_path": str(self.transcript) if self.transcript else None,
        }
        result = subprocess.run(
            ["sh", "-c", self.command], cwd=self.work / "src", text=True,
            env=dict(os.environ, HOME=str(self.root), PATH=f"{self.root}:{os.environ['PATH']}"),
            input=json.dumps(event), capture_output=True, check=True,
        )
        self.assertEqual(result.stdout, "")

    def test_phone_opens_once_in_original_worktree(self):
        self.record("codex_chatgpt_android_remote")
        self.invoke()
        args = self.calls.read_text().splitlines()
        self.assertEqual(args, [
            "--autostart=false", "window", "new", "-s", "session:123",
            "Codex · 89abcdef", "-c", str(self.work), "--focus=false", "--",
            "./launch-codex.sh", "resume", THREAD,
        ])
        self.windows.write_text(json.dumps({
            "session_id": "session:123", "label": "blkit",
            "windows": [{"label": "Codex · 89abcdef"}],
        }))
        self.invoke()
        self.assertEqual(self.calls.read_text().splitlines(), args)

    def test_local_start_and_mobile_resume_do_nothing(self):
        self.record("codex-tui")
        self.record("codex_chatgpt_android_remote", method="thread/resume")
        self.record("codex_chatgpt_android_remote", thread="another-thread")
        self.invoke()
        self.assertFalse(self.calls.exists())

    def test_ephemeral_phone_thread_does_not_open_a_tab(self):
        self.record("codex_chatgpt_android_remote")
        self.transcript = None
        self.invoke()
        self.assertFalse(self.calls.exists())

    def test_missing_logs_do_not_break_startup(self):
        self.db.close()
        logs = self.home / "logs_2.sqlite"
        logs.unlink()
        self.invoke()
        self.assertFalse(logs.exists())
        self.assertFalse(self.calls.exists())

    def test_skip_non_startup_and_missing_session(self):
        self.record("codex_chatgpt_ios_remote")
        for source in ("resume", "compact", "fork", "clear"):
            self.invoke(source)
        self.invoke(thread="--last")
        self.windows.unlink()
        self.invoke()
        self.assertFalse(self.calls.exists())


if __name__ == "__main__":
    unittest.main()
