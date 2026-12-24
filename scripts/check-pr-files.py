#!/usr/bin/env python3
"""Run a check on matching files in GitHub's proposed merge."""

import argparse
import os
import re
import subprocess

from identify.identify import tags_from_path


DEVCONTAINER = ".devcontainer/devcontainer.json"
MARKDOWN_EXCLUSIONS = re.compile(
    r"^(openspec/|\.pi/prompts/opsx-[\w-]+\.md$|"
    r"\.agents/skills/openspec-[\w-]+/SKILL\.md$|\.agents/reviews/rust-skills/)"
)


def changed_files(added_only):
    status = "A" if added_only else "ACMRT"
    result = subprocess.check_output([
        "git", "diff", "--name-only", "-z", f"--diff-filter={status}",
        "HEAD^1", "HEAD", "--",
    ])
    return [os.fsdecode(path) for path in result.split(b"\0") if path]


def matches(group, path):
    tags = tags_from_path(path)
    if "file" not in tags:
        return False
    if group == "added":
        return True
    if group == "markdown":
        return "markdown" in tags and not MARKDOWN_EXCLUSIONS.match(path)
    if group == "json":
        return "json" in tags and path != DEVCONTAINER
    if group == "devcontainer":
        return path == DEVCONTAINER
    if group == "metaschema":
        return path.endswith(".schema.json")
    if group == "openspec":
        return path == "openspec/config.yaml"
    return group in tags


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("group", choices=(
        "added", "devcontainer", "dockerfile", "json", "markdown", "metaschema",
        "openspec", "text", "yaml",
    ))
    parser.add_argument("command", nargs=argparse.REMAINDER)
    args = parser.parse_args()
    if not args.command:
        parser.error("a check command is required")

    files = [path for path in changed_files(args.group == "added") if matches(args.group, path)]
    if not files:
        print(f"No changed files match {args.group}")
        return 0

    # Keep filenames from being interpreted as options by the check command.
    paths = [f"./{path}" if path.startswith("-") else path for path in files]
    return subprocess.call([*args.command, *paths])


if __name__ == "__main__":
    raise SystemExit(main())
