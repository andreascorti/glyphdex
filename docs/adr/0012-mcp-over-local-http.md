# ADR 0012: MCP over local HTTP, hosted by the app

Status: accepted

## Context

`glyphdex-mcp` speaks MCP over stdio: the assistant starts the binary and talks to it through pipes. That needs a path to the binary in the assistant's config, and the process needs its own access to the dex.

This breaks for a Mac App Store build. The app is sandboxed and reaches the dex through a permission only the app holds. A binary started by another program from inside the bundle does not have it. The path inside the bundle is also not something a user should type into a config.

## Decision

The app hosts the MCP server over HTTP on `127.0.0.1`, next to the dex access and file watcher it already has. The stdio binary stays for direct downloads and headless use. Both serve the same tools: the server code is the library `glyphdex_mcp`, and the binary and the app are two front ends.

- **Transport:** one endpoint, `POST /mcp`, one JSON-RPC message in, one JSON body out (`202` for a notification). Stateless: no sessions, no event stream, so `GET` answers `405`, which the MCP spec allows for a server that never pushes. Tools only, as today.
- **Off by default.** Settings has a section "MCP server (HTTP)": On or Off, port (default 47615), Read and write or Read only, "Copy config" and "New token".
- **Config the user pastes:** `{"mcpServers": {"glyphdex": {"type": "http", "url": "http://127.0.0.1:47615/mcp", "headers": {"Authorization": "Bearer <token>"}}}}`. No path, and it keeps working after an update.
- **Same rules as stdio:** folders agents must not read, OKF type rules and provenance apply to the HTTP server too. Changing them restarts the server.
- **The server stops with the app,** and when the dex changes it restarts on the new dex.

### Security

A port on loopback is reachable by every local process and by web pages through the browser, so the server checks each request, in this order:

1. `Host` must be a loopback name with our port (stops DNS rebinding).
2. `Origin`, when present, must be a loopback origin (a page on another site is refused).
3. `Authorization: Bearer <token>` must match, compared in constant time. The token is 32 random bytes from the OS, created when the server is first turned on, kept in `config.json` (file mode 0600), and replaced from Settings.

Also: bind `127.0.0.1` only, request body capped at 4 MiB, at most 16 connections at once, 10 second read timeout, no CORS headers. An empty token refuses to start.

The App Store build needs the `com.apple.security.network.server` entitlement. It is not added yet: the app has no sandbox setup today.

### Implementation

A small HTTP/1.1 subset on `std::net`, one request per connection, no new dependency. The protocol surface is one POST route, so an async framework would be more code and more dependencies than the problem. A server on a thread guarded by a mutex is enough for one user and one or two assistants.

## Alternatives

**Keep stdio only, ship the binary in the bundle.**

Pros:
- Nothing new to secure.
- No port.

Cons:
- The sandbox blocks the dex access of the child process.
- The config holds a path inside the bundle.

**HTTP from the app, no token (trust loopback).**

Pros:
- Nothing to copy.

Cons:
- Any local process or web page could read and write the dex.

**Unix domain socket instead of a port.**

Pros:
- Not reachable from a browser, file permissions replace the token.

Cons:
- Most MCP clients only speak stdio or HTTP URLs, so a client needs a bridge process.

**A separate always-on helper (like the menu bar helper) hosts the server.**

Pros:
- Works while the app is closed.

Cons:
- A second sandboxed process needs the same dex access, and the sandbox problem comes back.
- Not needed yet.

## Consequences

Pros:
- One config for every assistant that supports HTTP servers. Kiro does; assistants that only know stdio can use `mcp-remote`.
- Fits the sandbox: the server runs in the process that already holds the permission.
- One implementation of the tools for both transports.

Cons:
- The assistant only reaches the dex while the app runs.
- A fixed port can be taken by another program. The Settings section shows the error and the port can be changed.
- The token sits in `config.json` in plain text, and "Copy config" puts it on the clipboard. Replacing it is one click.
- A handwritten HTTP subset is ours to maintain. It is covered by tests (auth, Host and Origin, method, size, port release), and moving to a library later changes nothing for clients.
