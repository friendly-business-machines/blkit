"""Run Serena with isolated settings, without trusting project-supplied LSP commands."""

import os
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory


# Serena ignores project LSP settings on untrusted paths. Give each server a
# private home so it can apply these settings without changing user preferences.
with TemporaryDirectory(prefix="blkit-serena-") as home:
    Path(home, "serena_config.yml").write_text("""\
projects: []
trusted_project_path_patterns: []
base_modes: []
web_dashboard: false
fixed_tools: [get_symbols_overview, find_symbol, find_referencing_symbols, search_for_pattern]
ls_specific_settings:
  rust:
    initializationOptions:
      cargo:
        features: all
        buildScripts: {enable: false}
      checkOnSave: false
      procMacro: {enable: false}
      cachePriming: {enable: false}
      numThreads: 2
""")
    # The default connection prompt asks for an unavailable onboarding tool.
    prompts = Path(home, "prompt_templates")
    prompts.mkdir()
    (prompts / "system_prompt.yml").write_text(
        "prompts:\n  connection_prompt: Read-only Rust navigation for the active worktree.\n"
    )
    result = subprocess.run(
        ["serena", "start-mcp-server", "--context", "codex", "--project-from-cwd"],
        env={**os.environ, "SERENA_HOME": home, "SERENA_USAGE_REPORTING": "false"},
    )
    raise SystemExit(result.returncode)
