"""Exercise the project hook without connecting to Rex or a Codex daemon."""

import json
import os
from pathlib import Path
import runpy
import shutil
import sqlite3
import subprocess
import tempfile
import threading
import time
import unittest
from unittest.mock import patch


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
        self.hooks = hook["hooks"]
        (self.root / "scripts").mkdir()
        shutil.copy(ROOT / "scripts/rex-codex.py", self.root / "scripts")
        self.calls = self.root / "calls"
        rex = self.root / "rex"
        rex.write_text("""#!/bin/sh
set -eu
case "$*" in
    '--autostart=false ls --json')
        if test -f "$HOME/empty"; then
            echo '{"sessions":[]}'
            exit 0
        fi
        printf '%s\\n' '{"sessions":[{"session_id":"session:123","label":"blkit"}]}' ;;
    '--autostart=false window ls -s blkit --json'|'--autostart=false window ls -s session:123 --json')
        if test -f "$HOME/unavailable"; then
            mv "$HOME/unavailable" "$HOME/retried"
            exit 1
        fi
        cat "$HOME/windows" ;;
    '--autostart=false new blkit '*)
        mv "$HOME/empty" "$HOME/created"
        printf '%s\n' "$@" >> "$HOME/calls" ;;
    '--autostart=false window new '*)
        printf '%s\\n' "$@" >> "$HOME/calls" ;;
    '--autostart=false block call -s session:123 -b block:chat process')
        cat "$HOME/process" ;;
    '--autostart=false block close '*)
        printf '%s\\n' "$@" >> "$HOME/calls" ;;
    *) exit 1 ;;
esac
""")
        rex.chmod(0o755)
        self.windows = self.root / "windows"
        self.windows.write_text(json.dumps({
            "session_id": "session:123", "label": "blkit", "windows": []
        }))

    def git(self, *args):
        subprocess.run(["git", *args], cwd=self.root, check=True,
                       env=dict(os.environ, HOME=str(self.root)))

    def save_current_chat(self):
        db = self.thread_db()
        db.execute("INSERT INTO threads VALUES (?, 'user', 0, ?, ?)",
                   (THREAD, str(self.transcript), str(self.work)))
        db.commit()
        (self.work / "launch-codex.sh").touch()

    def test_next_chat_recreates_blkit_after_its_last_tab_closed(self):
        self.save_current_chat()
        (self.root / "empty").touch()
        self.invoke_message()
        self.assertEqual(self.calls.read_text().splitlines(), [
            "--autostart=false", "new", "blkit", "--window", "Codex · 89abcdef",
            "-c", str(self.work), "--", "./launch-codex.sh", "resume", THREAD,
        ])
        self.assertTrue((self.root / "created").exists())

    def test_phone_opens_once_in_original_worktree(self):
        self.save_current_chat()
        self.invoke_message()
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
        self.invoke_message()
        self.assertEqual(self.calls.read_text().splitlines(), args)

    def thread_db(self):
        db = sqlite3.connect(self.home / "state_5.sqlite")
        self.addCleanup(db.close)
        db.execute("""CREATE TABLE threads (
            id TEXT, thread_source TEXT, archived INTEGER, rollout_path TEXT, cwd TEXT
        )""")
        return db

    def test_end_hook_returns_before_archive_and_closes_only_its_pane(self):
        db = self.thread_db()
        db.execute("INSERT INTO threads VALUES (?, 'user', 0, ?, ?)",
                   (THREAD, str(self.transcript), str(self.work)))
        db.commit()
        self.windows.write_text(json.dumps({
            "session_id": "session:123", "label": "blkit",
            "windows": [{"label": "Codex · 89abcdef", "layers": [
                {"blocks": [{"block_id": "block:chat"}]},
            ]}],
        }))
        (self.root / "process").write_text(json.dumps({
            "child": {"pid": 123, "name": "codex", "user_id": os.getuid()},
        }))
        ps = self.root / "ps"
        ps.write_text(f"#!/bin/sh\necho 'codex resume {THREAD}'\n")
        ps.chmod(0o755)
        event = dict(hook_event_name="SessionEnd", session_id=THREAD,
                     transcript_path=str(self.transcript), reason="other")
        hook = self.hooks["SessionEnd"][0]["hooks"][0]
        subprocess.run(
            ["sh", "-c", hook["command"]], cwd=self.work / "src", text=True,
            env=dict(os.environ, HOME=str(self.root), PATH=f"{self.root}:{os.environ['PATH']}"),
            input=json.dumps(event), capture_output=True, check=True, timeout=hook["timeout"],
        )
        # Codex cannot record the archive until the synchronous hook returns.
        time.sleep(0.25)
        self.assertFalse(self.calls.exists())
        archive = self.home / "archived_sessions"
        archive.mkdir()
        archived = self.transcript.rename(archive / self.transcript.name)
        db.execute("UPDATE threads SET archived=1, rollout_path=?", (str(archived),))
        db.commit()
        for _ in range(80):
            if self.calls.exists():
                break
            time.sleep(0.05)
        self.assertEqual(self.calls.read_text().splitlines(), [
            "--autostart=false", "block", "close", "-s", "session:123", "block:chat",
        ])

    def test_shutdown_without_archive_never_contacts_rex(self):
        after_end = runpy.run_path(str(self.root / "scripts/rex-codex.py"))["after_end"]
        db = self.thread_db()
        db.execute("INSERT INTO threads VALUES (?, 'user', 0, ?, ?)",
                   (THREAD, str(self.transcript), str(self.work)))
        db.commit()
        with patch("time.sleep") as sleep, patch("subprocess.check_output") as command:
            after_end(THREAD)
            self.assertLessEqual(sum(call.args[0] for call in sleep.call_args_list), 4)
            command.assert_not_called()

    def test_sync_closes_only_the_archived_codex_pane(self):
        sync = runpy.run_path(str(self.root / "scripts/rex-codex.py"))["sync"]
        archive = self.home / "archived_sessions"
        archive.mkdir()
        archived = self.transcript.rename(archive / self.transcript.name)
        other = THREAD.replace("01234567", "aaaaaaaa")
        db = self.thread_db()
        db.execute("INSERT INTO threads VALUES (?, 'user', 1, ?, ?)",
                   (THREAD, str(archived), str(self.work)))
        db.commit()
        session = {
            "session_id": "session:123", "label": "blkit",
            "windows": [{"label": "Codex · Phone", "layers": [{"blocks": [
                {"block_id": "block:chat"}, {"block_id": "block:shell"},
                {"block_id": "block:other"},
            ]}]}],
        }
        panes = {"block:chat": THREAD, "block:shell": None, "block:other": other}
        with patch.dict(sync.__globals__, pane_thread=lambda sid, block: panes[block]), \
                patch("subprocess.run") as run:
            sync(session)
            run.assert_called_once()
            self.assertEqual(run.call_args.args[0], [
                "rex", "--autostart=false", "block", "close", "-s", "session:123", "block:chat",
            ])
            run.reset_mock()
            archived.rename(self.transcript)
            sync(session)
            run.assert_not_called()
            db.execute("UPDATE threads SET archived=0, rollout_path=?", (str(self.transcript),))
            db.commit()
            sync(session)
            run.assert_not_called()
            session["windows"].clear()
            (self.work / "launch-codex.sh").touch()
            sync(session)
            run.assert_called_once()
            self.assertEqual(run.call_args.args[0][-7:], [
                "-c", self.work, "--focus=false", "--", "./launch-codex.sh", "resume", THREAD,
            ])

    def test_shell_running_codex_without_a_project_title_is_ignored(self):
        pane_thread = runpy.run_path(str(self.root / "scripts/rex-codex.py"))["pane_thread"]
        codex = dict(name="codex", pid=123, user_id=os.getuid())
        with patch("subprocess.check_output") as command:
            command.return_value = json.dumps(dict(child=dict(codex, name="zsh"), foreground=codex))
            self.assertIsNone(pane_thread("session:123", "block:shell"))
            command.assert_called_once()
            command.side_effect = [json.dumps(dict(child=codex)), f"codex resume {THREAD}"]
            self.assertEqual(pane_thread("session:123", "block:chat"), THREAD)

    def test_existing_direct_resume_with_old_project_title(self):
        pane_thread = runpy.run_path(str(self.root / "scripts/rex-codex.py"))["pane_thread"]
        codex = dict(name="codex", pid=123, user_id=os.getuid(), cwd=str(self.root))
        with patch("subprocess.check_output") as command:
            command.side_effect = [
                json.dumps(dict(child=codex, foreground=codex)),
                json.dumps(dict(title="Old chat | blkit", owner=dict(pid=123, name="codex"))),
                f"codex resume {THREAD}",
            ]
            self.assertEqual(pane_thread("session:123", "block:chat"), THREAD)

    def test_message_restores_missing_chats_without_daemon_logs(self):
        missed = THREAD.replace("89abcdef", "11001100")
        second = self.transcript.with_name(f"rollout-date-{missed}.jsonl")
        second.touch()
        db = self.thread_db()
        db.executemany("INSERT INTO threads VALUES (?, 'user', 0, ?, ?)", [
            (THREAD, str(self.transcript), str(self.root)),
            (missed, str(second), str(self.work)),
        ])
        db.commit()
        self.windows.write_text(json.dumps({
            "session_id": "session:123", "label": "blkit",
            "windows": [{"label": "Codex · 89abcdef"}],
        }))
        self.invoke_message()
        args = self.calls.read_text().splitlines()
        self.assertEqual(args.count(missed), 1)
        self.assertNotIn(THREAD, args)

    def invoke_message(self, **overrides):
        hook = self.hooks["UserPromptSubmit"][0]["hooks"][0]
        self.assertTrue(hook["async"])
        event = dict(hook_event_name="UserPromptSubmit", session_id=THREAD,
                     transcript_path=str(self.transcript), prompt="private text")
        event.update(overrides)
        subprocess.run(
            ["sh", "-c", hook["command"]], cwd=self.work / "src", text=True,
            env=dict(os.environ, HOME=str(self.root), PATH=f"{self.root}:{os.environ['PATH']}"),
            input=json.dumps(event), capture_output=True, check=True, timeout=hook["timeout"],
        )

    def test_project_title_ends_with_thread_id(self):
        import tomllib
        config = tomllib.loads((ROOT / ".codex/config.toml").read_text())
        self.assertEqual(config["tui"]["terminal_title"][-1], "thread-id")

    def test_manual_chat_matches_only_the_live_unambiguous_rex_title(self):
        db = self.thread_db()
        db.execute("INSERT INTO threads VALUES (?, 'user', 0, ?, ?)",
                   (THREAD, str(self.transcript), str(self.root)))
        db.commit()
        script = runpy.run_path(str(self.root / "scripts/rex-codex.py"))
        foreground = dict(name="codex", pid=123, user_id=os.getuid(), cwd=str(self.root))
        shell = dict(foreground, pid=122, name="zsh")
        process = dict(child=shell, foreground=foreground)
        title = dict(title=f"Example | blkit | {THREAD[:29]}...", owner=dict(pid=123, name="codex"))
        session = dict(session_id="session:123", label="blkit", windows=[
            dict(label="Terminal", layers=[dict(blocks=[dict(block_id="block:chat")])])
        ])

        def output(args, **kwargs):
            return json.dumps({"process": process, "title": title}[args[-1]])

        with patch("subprocess.check_output", side_effect=output), patch("subprocess.run") as run:
            self.assertEqual(list(script["codex_panes"](session)), [("block:chat", THREAD)])
            script["sync"](session)
            run.assert_not_called()  # No duplicate tab for a manually launched chat.
            archive = self.home / "archived_sessions"
            archive.mkdir()
            archived = self.transcript.rename(archive / self.transcript.name)
            db.execute("UPDATE threads SET archived=1, rollout_path=?", (str(archived),))
            db.commit()
            session["label"] = "Other"
            with patch.dict(script["after_end"].__globals__, sessions=lambda: [session]):
                script["after_end"](THREAD)
            run.assert_called_once()
            self.assertEqual(run.call_args.args[0], [
                "rex", "--autostart=false", "block", "close", "-s", "session:123", "block:chat",
            ])
            run.reset_mock()
            title["title"] = THREAD.replace("01234567", "aaaaaaaa")
            script["close_archived"]("session:123", "block:chat", THREAD, archived)
            run.assert_not_called()
            title["title"] = f"Example | blkit | {THREAD[:29]}..."
            title["owner"]["pid"] = 999
            self.assertEqual(list(script["codex_panes"](session)), [])
            title["owner"]["pid"] = 123
            process["foreground"] = shell
            self.assertEqual(list(script["codex_panes"](session)), [])
            script["close_archived"]("session:123", "block:chat", THREAD, archived)
            run.assert_not_called()
            process["foreground"] = foreground
            db.execute("INSERT INTO threads VALUES (?, 'user', 0, ?, ?)",
                       (THREAD[:-1] + "0", str(self.transcript), str(self.root)))
            db.commit()
            self.assertEqual(list(script["codex_panes"](session)), [])

    def test_message_catches_up_a_missed_chat_without_opening_the_new_one_twice(self):
        missed = THREAD.replace("89abcdef", "11111111")
        second = self.transcript.with_name(f"rollout-date-{missed}.jsonl")
        second.touch()
        db = self.thread_db()
        db.executemany("INSERT INTO threads VALUES (?, ?, 0, ?, ?)", [
            (THREAD, "user", str(self.transcript), str(self.work)),
            (missed, "user", str(second), str(self.work)),
            (THREAD.replace("89abcdef", "22222222"), "guardian_review", str(second), str(self.work)),
        ])
        db.commit()
        self.invoke_message()
        args = self.calls.read_text().splitlines()
        self.assertEqual(args.count(THREAD), 1)
        self.assertEqual(args.count(missed), 1)
        self.assertEqual(args.count("new"), 2)

    def test_delayed_transcript_and_transient_rex_failure(self):
        self.save_current_chat()
        self.transcript.unlink()
        (self.root / "unavailable").touch()
        timer = threading.Timer(0.4, self.transcript.touch)
        timer.start()
        self.addCleanup(timer.join)
        self.invoke_message()
        self.assertTrue((self.root / "retried").exists())
        self.assertEqual(self.calls.read_text().splitlines().count(THREAD), 1)

    def test_open_resume_and_ephemeral_chats_do_not_launch_tabs(self):
        self.save_current_chat()
        for source in ("startup", "resume", "compact", "fork", "clear"):
            self.invoke_message(hook_event_name="SessionStart", source=source)
        self.invoke_message(session_id="--last")
        self.invoke_message(transcript_path=None)
        self.invoke_message(agent_id="subagent")
        self.invoke_message(transcript_path=str(self.root / self.transcript.name))
        self.assertFalse(self.calls.exists())

    def test_missing_state_does_not_break_chat_or_log_prompt(self):
        self.invoke_message()
        self.assertFalse((self.home / "state_5.sqlite").exists())
        self.assertFalse(self.calls.exists())
        log = (self.home / "rex-codex.log").read_text()
        self.assertIn(f"{THREAD} failed at saved chat", log)
        self.assertNotIn("private text", log)

    def test_missing_session_does_not_break_chat(self):
        self.save_current_chat()
        self.windows.unlink()
        self.invoke_message()
        self.assertFalse(self.calls.exists())
        self.assertIn(f"{THREAD} failed at Rex tab", (self.home / "rex-codex.log").read_text())


if __name__ == "__main__":
    unittest.main()
