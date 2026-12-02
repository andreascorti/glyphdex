# Security policy

Glyphdex is source-available software under the FSL-1.1-ALv2 licence (Functional Source License with an Apache 2.0 future licence).

## Reporting a vulnerability

Please report vulnerabilities privately through GitHub: open the **Security** tab of this repository and choose **Report a vulnerability**. Do not open a public issue or discussion for a security problem, and do not post details in a pull request.

Include what you can: the version (Glyphdex menu, About), your macOS version, the steps to reproduce, and what an attacker could gain. A minimal example dex helps. Never attach your real notes.

## What to expect

This is a small project maintained by one person. I will try to acknowledge a report within a few working days and to keep you informed while I investigate. I cannot promise a fix date. Once a fix is released I am glad to credit you, unless you prefer not to be named.

## Supported versions

Only the latest release receives security fixes.

## Scope

Glyphdex runs locally and stores notes as plain files, so the interesting risks are about local data and local processes. Reports in these areas are welcome:

- **AI CLIs.** The optional weekly update can spawn a local AI CLI (claude, kiro, codex). The design in [ADR 0013](docs/adr/0013-ai-writing-with-local-cli-tools.md) requires no tools, no MCP or project config, no shell, no kept history, user-triggered runs with timeout and cancel, and that blocked folders are never sent. A way to break one of these guarantees is in scope.
- **Private notes.** Anything that reads, sends or writes notes or settings outside what the user asked for, including content that leaves the machine, notes written outside the dex, or a note overwritten after it changed on disk.
- **MCP server.** Access beyond the dex that the server was started for, or writes that skip the propose and accept flow.
- **Updater.** Download, signature verification and replacement of the app bundle.
- **Imports and exports.** Path traversal or code execution while importing an Obsidian vault, an Excalidraw drawing or an OKF bundle.

Out of scope: problems that need an attacker who already controls your user account or your dex folder, the behaviour of the third party AI CLIs themselves, and issues in dependencies that do not affect Glyphdex (report those upstream).
