"""Open new BLKit mobile Remote Control threads in a background Rex tab."""

from contextlib import closing
import json
from pathlib import Path
import sqlite3
import subprocess
import sys
import time
from uuid import UUID


CODEX_HOME = Path(__file__).resolve().parents[1] / ".codex/home"


def phone_start(thread):
    # Codex 0.180 reports "vscode" for both TUI and phone threads. Only the
    # daemon's thread/start request identifies the client that created it.
    uri = (CODEX_HOME / "logs_2.sqlite").as_uri() + "?mode=ro"
    with closing(sqlite3.connect(uri, uri=True, timeout=0.2)) as db:
        # The daemon batches log writes. Give it time to flush the request.
        for _ in range(10):
            row = db.execute(
                """SELECT substr(feedback_log_body, 1, 512) FROM logs
                   WHERE thread_id = ?
                     AND feedback_log_body GLOB 'app_server.request{*rpc.method="thread/start"*'
                   LIMIT 1""",
                (thread,),
            ).fetchone()
            if row:
                request = row[0].partition("}")[0]
                return any(
                    f'app_server.client_name="codex_chatgpt_{platform}_remote"' in request
                    for platform in ("android", "ios")
                )
            time.sleep(0.2)
    return False


def main(event):
    # The phone also creates temporary threads with no resumable transcript.
    if event["source"] != "startup" or not event.get("transcript_path"):
        return
    thread = event["session_id"]
    transcript = Path(event["transcript_path"]).resolve()
    if not transcript.is_relative_to(CODEX_HOME / "sessions"):
        return
    if str(UUID(thread)) != thread or not phone_start(thread):
        return

    rex = ["rex", "--autostart=false", "window"]
    session = json.loads(subprocess.check_output([*rex, "ls", "-s", "blkit", "--json"]))
    label = f"Codex · {thread[-8:]}"
    if session["label"] != "blkit" or any(w.get("label") == label for w in session["windows"]):
        return

    root = subprocess.check_output(["git", "rev-parse", "--show-toplevel"], text=True).rstrip("\n")
    subprocess.run(
        [*rex, "new", "-s", session["session_id"], label, "-c", root, "--focus=false",
         "--", "./launch-codex.sh", "resume", thread],
        stdout=subprocess.DEVNULL, check=True,
    )


if __name__ == "__main__":
    try:
        main(json.load(sys.stdin))
    except (KeyError, ValueError, OSError, sqlite3.Error, subprocess.CalledProcessError):
        # Rex and the daemon's internal log format are optional for Codex.
        pass
