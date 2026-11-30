# ADR 0013: AI writing through the user's own command-line tools

Status: accepted

## Context

The weekly update should say what was achieved and why it matters, which needs the content of the notes, not counts or titles. Only a language model can write that. The facts part (tasks done, next week, at risk) stays deterministic in `glyphdex_core::report`.

Glyphdex must keep no API key and call no service of its own: it is a local app. Many users already have an AI command-line tool installed and signed in, often with an enterprise account: Claude Code (`claude`), Kiro (`kiro-cli`) and Codex (`codex`, signed in with a ChatGPT account or an API key). Those tools run their models in the cloud, so the note text leaves the Mac through the tool and the user's account. A model that runs on the Mac itself (Ollama, LM Studio) is the only way to keep the text local, and can be added as another provider later.

## Decision

The app starts the tool the user chose and uses its answer. The connector is the crate `glyphdex-ai`.

- **Opt in.** Settings, "AI writing": Off (the default) or one of the supported tools found on this Mac, with the path that will run. Off means Glyphdex sends nothing.
- **Every run is confirmed.** "Write with <tool>" on the Weekly update page (in the left rail; Home links to it) shows which notes will be sent and the tool's path, then waits for Send. Nothing runs on launch or in the background.
- **What is sent:** the deterministic facts of the week and the text of the notes edited that week without their frontmatter, at most 4,000 characters per note and 40,000 in all. Notes holding the week's tasks go first. Folders hidden from agents (the same setting as for MCP) are left out of the facts and the notes.
- **The answer becomes the week's report.** It is saved to `.glyphdex/reports/<week>-written.md` when it arrives and shown in place of the facts, which stay one click away. Edit, Save and Copy work on it, and Rewrite asks the tool again (after the same confirmation).
- **Direct-download build only.** The App Store sandbox does not let the app start other programs. A local model over HTTP on `127.0.0.1` would work in both builds.

### Security

The account the tool uses decides how the provider handles the data, and opting in decides whether data is sent at all. Neither covers what the tool does on this Mac during a call, so every call is locked down:

1. **No tools for the model.** Claude Code runs with `--tools ""`. Kiro runs with `--trust-tools=` and an agent whose tool list is empty. Note text is untrusted input; with no tools, a note that carries instructions can only change the text the user reads before copying. **Codex is the exception and has a weaker guarantee:** `codex exec` has no flag that removes its built-in tools, so the model keeps its shell. It runs with `--sandbox read-only`, in the empty folder, with no user config. The sandbox stops it from writing files or using the network from a command, but it can still read files on the Mac that the user can read. A note that carries instructions could therefore try to make Codex read a file and put its content in the text the user reads before copying. Nothing is sent anywhere by Glyphdex, and the user reads the text before it is used, but the guarantee is "cannot change the Mac", not "cannot look at it". Choose Codex only if that is acceptable; Claude Code and Kiro remain the choices with no tools.
2. **No MCP servers and no project config.** Each call runs in a new empty temporary folder, deleted afterwards, so no `CLAUDE.md`, `.kiro/` or MCP file of the dex or any project is loaded. Codex gets `--ignore-user-config`, so none of its configured MCP servers load, and `--ignore-rules`. Claude Code also gets `--strict-mcp-config` with an empty server list and `--setting-sources ""`, so user hooks and settings do not apply. Kiro gets its own agent in that folder with no MCP servers and `includeMcpJson: false`. In particular, Glyphdex's own MCP server, which has write tools, is never loaded.
3. **No shell.** The tool is started by its absolute path, symlinks resolved, with the prompt on stdin. Note text can never become a command or an argument.
4. **No history kept.** Claude Code runs with `--no-session-persistence`. Codex runs with `--ephemeral`. Kiro records sessions per folder, so the sessions of the temporary folder are deleted after the call.
5. **Bounded.** A 4 minute timeout and a Cancel button kill the process. Our own delimiters inside note text are neutralised, so a note cannot close the data block of the prompt.

The tool is found in the usual install folders (`~/.local/bin`, `/opt/homebrew/bin`, `/usr/local/bin` and others) before `PATH`, because an app opened from the Finder does not get the shell's `PATH`.

## Consequences

- No key, no network code and no provider SDK in Glyphdex. A new tool is one more `Provider` with its lock-down arguments and a test for them.
- The quality of the update depends on the tool and model the user has. The facts in the prompt stay exact, and the user edits the answer before sending it.
- The flags are those of Claude Code 2.1, kiro-cli 3.6 and the Codex CLI `exec` command as documented in November 2026. The Codex flags were not run against an installed Codex when they were added; the ignored live test in `glyphdex-ai` does that.
- If Codex gains a flag to disable its built-in tools, it should be added and this exception removed. A tool that renames a flag fails loudly (the call errors and the message is shown); it does not run with fewer restrictions.
- Whether a company allows notes in a given tool is a policy question for the user. The app makes the choice visible and explicit; it cannot answer it.
