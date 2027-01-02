"""Keep Rex tabs in sync with the saved BLKit Codex chats."""

from contextlib import closing
import fcntl
import json
import os
from pathlib import Path
import signal
import sqlite3
import subprocess
import sys
import time
from uuid import UUID


CODEX_HOME = Path(__file__).resolve().parents[1] / ".codex/home"
REX = ["rex", "--autostart=false"]


def session_info(target="blkit"):
    return json.loads(subprocess.check_output(
        [*REX, "window", "ls", "-s", target, "--json"], timeout=1.5, stderr=subprocess.DEVNULL,
    ))


def sessions():
    data = json.loads(subprocess.check_output([*REX, "ls", "--json"], timeout=1.5))
    for item in data["sessions"]:
        yield session_info(item["session_id"])


def open_tab(session, thread, root):
    label = f"Codex · {thread[-8:]}"
    if session is None:
        # Archiving the last chat can remove the entire Rex session.
        args = ["new", "blkit", "--window", label, "-c", root]
    else:
        if any(w.get("label") == label for w in session["windows"]):
            return session
        args = ["window", "new", "-s", session["session_id"], label, "-c", root, "--focus=false"]

    subprocess.run(
        [*REX, *args, "--", "./launch-codex.sh", "resume", thread],
        stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, check=True, timeout=1.5,
    )
    return session if session is not None else session_info()


def title_thread(token):
    # Codex 0.180 renders thread-id as 29 characters followed by "...".
    # Resolve it against all saved IDs, including active and archived chats.
    if len(token) == 36:
        return token if str(UUID(token)) == token else None
    if len(token) != 32 or not token.endswith("..."):
        return None
    prefix = token[:-3]
    if str(UUID(prefix + "0000000")) != prefix + "0000000":
        return None
    uri = (CODEX_HOME / "state_5.sqlite").as_uri() + "?mode=ro"
    with closing(sqlite3.connect(uri, uri=True, timeout=0.2)) as db:
        matches = db.execute("SELECT id FROM threads WHERE id GLOB ? LIMIT 2",
                             (prefix + "*",)).fetchall()
    return matches[0][0] if len(matches) == 1 else None


def pane_thread(session_id, block):
    call = [*REX, "block", "call", "-s", session_id, "-b", block]
    process = json.loads(subprocess.check_output([*call, "process"], timeout=2))
    child = process.get("child")
    current = process.get("foreground", child)
    if not current or current["name"] != "codex" or current["user_id"] != os.getuid():
        return None
    if Path(current.get("cwd") or "/").is_relative_to(CODEX_HOME.parents[1]):
        title = json.loads(subprocess.check_output([*call, "title"], timeout=2))
        owner = title.get("owner")
        if owner:
            if owner.get("pid") != current["pid"] or owner.get("name") != "codex":
                return None
            token = title["title"].rsplit(" | ", 1)[-1]
            if len(token) == 36 or (len(token) == 32 and token.endswith("...")):
                return title_thread(token)
    # Older tabs have no ID in the title. Only trust a direct resume command.
    if not child or child["name"] != "codex" or child["pid"] != current["pid"]:
        return None
    command = subprocess.check_output(
        ["ps", "-ww", "-p", str(current["pid"]), "-o", "command="], text=True, timeout=2,
    ).strip()
    program, _, thread = command.rpartition(" resume ")
    if program == "codex" or program == child.get("path"):
        return thread
    return None


def saved_threads(thread=None):
    uri = (CODEX_HOME / "state_5.sqlite").as_uri() + "?mode=ro"
    with closing(sqlite3.connect(uri, uri=True, timeout=0.2)) as db:
        db.row_factory = sqlite3.Row
        sql = "SELECT id, archived, rollout_path, cwd FROM threads WHERE thread_source = 'user'"
        rows = db.execute(sql + " AND id = ?", (thread,)) if thread else db.execute(sql)
        return {row["id"]: row for row in rows}


def archived_path(row):
    if row is None or row["archived"] != 1:
        return None
    path = Path(row["rollout_path"]).resolve()
    if (path.parent == CODEX_HOME / "archived_sessions"
            and path.name.endswith(f"-{row['id']}.jsonl") and path.is_file()):
        return path
    return None


def codex_panes(session):
    for window in session["windows"]:
        for layer in window.get("layers", []):
            for pane in layer["blocks"]:
                if pane.get("creator_name", "com.superlogical.terminal") != "com.superlogical.terminal":
                    continue
                block = pane["block_id"]
                try:
                    thread = pane_thread(session["session_id"], block)
                except (subprocess.SubprocessError, ValueError):
                    # Another tab can disappear while Rex is being inspected.
                    continue
                if thread:
                    yield block, thread


def close_archived(session_id, block, thread, path):
    # Recheck both identities after inspecting the other panes. A quick
    # unarchive or a replacement program must leave the pane untouched.
    if pane_thread(session_id, block) == thread and path.is_file():
        subprocess.run([*REX, "block", "close", "-s", session_id, block],
                       check=True, timeout=2)


def after_end(thread):
    # SessionEnd is synchronous, precedes the archive transaction, and also
    # fires for ordinary shutdowns. Only act on a confirmed move for this ID.
    for delay in (0.1, 0.2, 0.4, 0.8, 1.5):
        time.sleep(delay)
        try:
            path = archived_path(saved_threads(thread).get(thread))
        except sqlite3.OperationalError:
            continue
        if path:
            for session in sessions():
                for block, current in codex_panes(session):
                    if current == thread:
                        close_archived(session["session_id"], block, thread, path)
            return


def sync(session, others=()):
    if session is not None and session["label"] != "blkit":
        return
    threads = saved_threads()
    present = set()
    archived = []
    for source in (session, *others):
        if source is None:
            continue
        for block, thread in codex_panes(source):
            present.add(thread)
            path = archived_path(threads.get(thread))
            if path:
                archived.append((source["session_id"], block, thread, path))

    root = CODEX_HOME.parents[1]
    for thread, row in threads.items():
        if row["archived"] != 0 or thread in present or str(UUID(thread)) != thread:
            continue
        path = Path(row["rollout_path"]).resolve()
        if (not path.is_relative_to(CODEX_HOME / "sessions") or not path.is_file()
                or not path.name.endswith(f"-{thread}.jsonl")):
            continue
        cwd = Path(row["cwd"]).resolve()
        worktrees = root / ".worktree"
        launch_dir = root
        if cwd.is_relative_to(worktrees) and cwd != worktrees:
            checkout = worktrees / cwd.relative_to(worktrees).parts[0]
            if (checkout / "launch-codex.sh").is_file():
                launch_dir = checkout
        session = open_tab(session, thread, launch_dir)

    # Open replacements before closing the last pane in a Rex session.
    for session_id, block, thread, path in archived:
        close_archived(session_id, block, thread, path)


def reconcile():
    # Serialise overlapping one-shot runs, then refresh the session under the lock.
    with (CODEX_HOME / "rex-codex.lock").open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        current = list(sessions())
        target = next((item for item in current if item["label"] == "blkit"), None)
        sync(target, others=(item for item in current if item is not target))


def main(event):
    # The phone also creates temporary threads with no resumable transcript.
    if not event.get("transcript_path"):
        return
    thread = event["session_id"]
    transcript = Path(event["transcript_path"]).resolve()
    if not transcript.is_relative_to(CODEX_HOME / "sessions"):
        return
    if str(UUID(thread)) != thread or not transcript.name.endswith(f"-{thread}.jsonl"):
        return

    if event["hook_event_name"] == "SessionEnd":
        # Release all hook pipes so Codex can finish shutting down and
        # commit the archive. No helper runs for the lifetime of a tab.
        subprocess.Popen(
            [sys.executable, Path(__file__).resolve(), "--after-end", thread],
            stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
            start_new_session=True,
        )
        return
    if event["hook_event_name"] != "UserPromptSubmit" or event.get("agent_id"):
        return

    # The first message can precede the transcript and state row. Wait for
    # both before comparing the list, regardless of which client sent it.
    deadline = time.monotonic() + 13
    delay = 0.25
    while True:
        stage = "saved chat"
        try:
            row = saved_threads(thread).get(thread)
            if row is not None and (row["archived"] or transcript.is_file()):
                stage = "Rex tab"
                reconcile()
                return
        except (sqlite3.Error, subprocess.SubprocessError, OSError, json.JSONDecodeError) as error:
            stage += f" ({type(error).__name__})"
        remaining = deadline - time.monotonic()
        if remaining <= 0:
            break
        time.sleep(min(remaining, delay))
        delay = min(1, delay * 2)

    # Keep diagnostics local and omit prompts, command output and paths.
    with (CODEX_HOME / "rex-codex.log").open("a") as log:
        print(time.strftime("%Y-%m-%d %H:%M:%S"), thread, "failed at", stage, file=log)


if __name__ == "__main__":
    try:
        if sys.argv[1:] == ["--sync"]:
            reconcile()
        elif sys.argv[1:2] == ["--after-end"]:
            signal.alarm(7)  # Hard limit including Rex calls.
            after_end(sys.argv[2])
        else:
            main(json.load(sys.stdin))
    except (KeyError, ValueError, OSError, sqlite3.Error, subprocess.SubprocessError):
        # A failed sync must not interrupt the chat.
        if sys.argv[1:] == ["--sync"]:
            sys.exit("Could not sync BLKit chats. Check the Codex database and Rex blkit session.")
