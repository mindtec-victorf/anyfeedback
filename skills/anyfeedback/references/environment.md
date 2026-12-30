# The CLI, WSL and other agents

`$RF` is the CLI set up in [SKILL.md](../SKILL.md).

`RF` runs the native `anyfeedback` binary that is installed (on Windows by the setup `.exe` of the latest [release](https://github.com/mindtec-victorf/anyfeedback/releases/latest), which the person downloads and opens; on macOS and Linux by `install.sh`, from the plugin folder): the one of this system or, inside WSL, the Windows one, so a WSL agent needs only the setup on Windows. Without a binary it is the Python CLI, which shares the same state but has no flows, parts or `edit`: ask the person to install the binary.

A failure prints `{"error":"<code>","message":"..."}` instead of the result, with the message also on stderr as `anyfeedback: ...`: exit status 1 with `error` `failed` or `http_<status>`, or 2 with `usage` for a wrong verb or option. Inside WSL the launcher tries the Windows program again, up to 3 times, only when it wrote nothing and WSL failed to start it (`accept4 failed`), then prints `wsl_transport`; it hands WSL paths given to `--flow`, `--state`, `--file`, `--pages`, `--path`, `--out` and `--css-dir` to Windows converted. The local server starts by itself on first use and keeps its state in `~/.anyfeedback/` (`ANYFEEDBACK_HOME` overrides). Set `ANYFEEDBACK_LANG=pt-BR` for the canvas text in Portuguese.

The single verbs (`claim`, `status`, `publish`, `reply`, `resolve`) exist for anything `start` and `finish` do not cover.

## Other agents (Codex, Cursor, any agent with a shell)

The engine is the CLI; nothing in it is specific to Claude Code. For another agent:

1. Print the portable guide and add it to the instructions file that agent reads (`AGENTS.md` for Codex and Cursor):
   ```bash
   $RF agent-guide >> AGENTS.md
   ```
2. That agent picks its own chat id (for example `codex-customers`) and loops on `wait --chat <id>` (the guide names the full command), a blocking call that returns as soon as comments arrive. It needs no background watcher and no SessionStart hook.
