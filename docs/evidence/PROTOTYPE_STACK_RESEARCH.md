# Prototype stack research — local-only kanban/graph server

Access date for every citation below: **2026-09-15**. Every claim is backed by a retrieval made in
this session. Sources labelled PRIMARY (standards body / project's own docs / registry API) or
SECONDARY. No SECONDARY source is used as sole evidence for any claim.

---

## Q1 — SSE vs WebSockets

### (a) Can stdlib `ThreadingHTTPServer` serve `text/event-stream` correctly?

**VERDICT: VERIFIED — yes, with four documented constraints.**

PRIMARY — Python docs, `http.server`, https://docs.python.org/3/library/http.server.html

> "This class is identical to HTTPServer but uses threads to handle requests by using the
> `ThreadingMixIn`. This is useful to handle web browsers pre-opening sockets, on which
> `HTTPServer` would wait indefinitely."

> "Specifies the HTTP version to which the server is conformant. … **If set to `'HTTP/1.1'`, the
> server will permit HTTP persistent connections; however, your server _must_ then include an
> accurate `Content-Length` header (using `send_header()`) in all of its responses to clients.**
> For backwards compatibility, the setting defaults to `'HTTP/1.0'`."

> `wfile` — "Contains the output stream for writing a response back to the client. Proper adherence
> to the HTTP protocol must be used when writing to this stream in order to achieve successful
> interoperation with HTTP clients." / "Changed in version 3.6: This is an `io.BufferedIOBase`
> stream."

> `send_header()` — "Adds the HTTP header to an internal buffer which will be written to the output
> stream when either `end_headers()` or `flush_headers()` is invoked."

PRIMARY — Python docs, `socketserver`, https://docs.python.org/3/library/socketserver.html

> "`ThreadingMixIn.server_close` waits until all non-daemon threads complete, except if
> `block_on_close` attribute is `False`." / "For `ThreadingMixIn` use daemonic threads by setting
> `ThreadingMixIn.daemon_threads` to `True` to not wait until threads complete." / "the default is
> `False`, meaning that Python will not exit until all threads created by `ThreadingMixIn` have
> exited."

PRIMARY — WHATWG HTML, Server-sent events, https://html.spec.whatwg.org/multipage/server-sent-events.html

> "if res's status is not 200, or if res's `Content-Type` is not `text/event-stream`, then fail the
> connection."

The spec also states the response body is processed incrementally "line by line" rather than
waiting for the complete response.

PRIMARY — MDN, Using server-sent events,
https://developer.mozilla.org/en-US/docs/Web/API/Server-sent_events/Using_server-sent_events

> Content-Type must be `text/event-stream`. Messages are separated by "a pair of newline
> characters" (`\n\n`). Fields: `event`, `data`, `id`, `retry`. "Lines starting with `:` are treated
> as comments and ignored (useful for keep-alive mechanisms)."
> Connection limit: "Maximum of **6 open SSE connections per browser per domain**" over HTTP/1.1;
> "Marked as 'Won't fix' in Chrome and Firefox." Over HTTP/2 the stream count is negotiated and
> "Defaults to 100 streams." Reconnection: "if the connection between client and server closes, the
> connection automatically restarts."

**Derived constraints for our implementation (each traced to a quote above):**

1. **Do NOT set `protocol_version = 'HTTP/1.1'` on the SSE route without solving Content-Length.**
   The docs make an accurate `Content-Length` mandatory on *all* responses once HTTP/1.1 is
   declared, and an SSE stream has no known length. Two lawful options: (i) leave
   `protocol_version` at its `'HTTP/1.0'` default for the stream, which means one connection per
   stream and no keep-alive — acceptable, since the stream *is* the connection; or (ii) set
   HTTP/1.1 and emit `Transfer-Encoding: chunked` framing yourself. **`BaseHTTPRequestHandler`
   implements no chunked encoder** — I found no chunking API in the module docs (see SELF-AUDIT:
   this is an absence claim, verified only against the module's documented API surface, not the
   source). Option (i) is simpler and is the recommendation.
2. **Flush after every event.** `wfile` is an `io.BufferedIOBase` stream; a buffered write is not on
   the wire. Write the `data: …\n\n` bytes then `self.wfile.flush()`.
3. **Headers are buffered until `end_headers()`** — call it before the first event or the browser
   never sees `Content-Type: text/event-stream` and the spec requires the connection to fail.
4. **Concurrency = one OS thread per open stream.** `ThreadingMixIn` is thread-per-request with no
   pool bound documented. With a phone plus a handful of CLI attachments this is single-digit
   threads. Set `daemon_threads = True` explicitly, otherwise the documented default `False` means
   the process will not exit while a stream is open.
5. **Browser limit: 6 connections per origin over HTTP/1.1, "won't fix".** `http.server` speaks
   HTTP/1.1 at best and no HTTP/2 (no HTTP/2 support is documented in the module). So the browser
   gets **one** SSE stream per tab and all other traffic must fit in the remaining five sockets. Do
   not open one SSE stream per board column or per card. One stream, multiplexed by the `event:`
   field.
6. Keep-alive: emit a `:` comment line periodically so intermediaries and sleeping phones do not
   silently drop the stream; MDN documents `:` comments as exactly this mechanism.

### (b) Long-lived CLI client, stdlib only

**VERDICT: VERIFIED — SSE over `http.client` works and is the best stdlib fit.**

PRIMARY — Python docs, `http.client`, https://docs.python.org/3/library/http.client.html

> `HTTPResponse` — "Class whose instances are returned upon successful connection. Not instantiated
> directly by user." / "Changed in version 3.5: The `io.BufferedIOBase` interface is now implemented
> and all of its reader operations are supported."
> `HTTPConnection.getresponse()` — "Should be called after a request is sent to get the response
> from the server. Returns an `HTTPResponse` instance."
> `read([amt])` — "Reads and returns the response body, or up to the next _amt_ bytes."

Because `HTTPResponse` implements `io.BufferedIOBase`, `resp.readline()` on a never-ending
`text/event-stream` body is a blocking incremental read — this is a **plain stdlib SSE client** in
~15 lines, with no `EventSource` restrictions (a CLI may set any request header it likes, including
an auth token or a filter, which the browser `EventSource` cannot — see (c)).

Alternatives considered:
- **Long-poll**: works with the same `http.client` primitives but costs a round trip per event and
  needs its own reconnect/dedup logic. SSE already specifies `id:`/`Last-Event-ID` resumption
  (WHATWG, quoted below in (c)). No reason to hand-roll it.
- **Unix domain socket**: PRIMARY — Python docs, `socket`,
  https://docs.python.org/3/library/socket.html — `AF_UNIX` is documented, and the module is
  "available on all modern Unix systems, Windows, MacOS". It is the lowest-overhead option and
  needs no HTTP at all, **but** it is same-machine-only. Our orchestrator CLIs are same-machine, so
  it is viable; the cost is a second, different transport to build and test beside the HTTP one the
  phone already needs. **Recommendation: reuse the HTTP/SSE endpoint for the CLI.** One transport,
  one framing, one reconnect story.

### (c) Does anything here REQUIRE WebSockets?

**VERDICT: VERIFIED — NO.**

Both directions in the stated description are asymmetric: server→many-clients push (SSE) and
client→server discrete actions (POST). SSE covers the first; ordinary POST covers the second. The
WHATWG spec gives SSE a built-in resumption mechanism WebSockets does not have:

PRIMARY — WHATWG HTML, server-sent events (URL above): "The `Last-Event-ID` header is automatically
added during reconnection attempts if a previous event ID exists."

**Could SSE+POST do character-by-character bidirectional typing sync if we later wanted it?**
Mechanically yes; the tradeoff is real and is worth writing down now:

- **Per-keystroke upload cost.** Each POST is a full HTTP request (headers, and over HTTP/1.1
  head-of-line-ordered on one of six sockets). A WebSocket frame is ~2–6 bytes of overhead on an
  already-open socket. At typing rates this is the whole difference.
- **Browser `EventSource` cannot send anything.** PRIMARY — WHATWG (URL above): the constructor
  creates "a potential-CORS request", and on headers, "Users cannot directly set custom request
  headers." The downstream channel is strictly GET + read-only. So the upstream is necessarily a
  separate connection with separate ordering; keystroke ordering must be reconstructed by sequence
  numbers you supply, not by the transport.
- **The 6-connection limit bites harder** once the POSTs contend with the stream on the same origin
  (MDN quote above, "won't fix").

So: SSE+POST is correct for this prototype and would degrade gracefully into "typing sync with
noticeable latency and self-managed ordering". If real-time collaborative editing ever becomes a
requirement, that is the moment to reopen WebSockets — not now.

**RECOMMENDATION Q1: stdlib `ThreadingHTTPServer` + one SSE stream per client + POST for
mutations. `daemon_threads = True`, HTTP/1.0 protocol_version on the SSE route, explicit
`wfile.flush()` per event, `:` keep-alive comments, `id:` on every event for resumption.**

---

## Q2 — If we did need WebSockets in Python

All figures from the PyPI JSON API (PRIMARY registry), queried 2026-09-15:
`https://pypi.org/pypi/<name>/json`.

| package | latest | released (upload_time_iso_8601 of first file of latest) | licence |
|---|---|---|---|
| `websockets` | **17.1** | 2026-08-26T14:55:20Z | **BSD-3-Clause** |
| `aiohttp` | 3.14.3 | 2026-07-23T01:52:08Z | **Apache-2.0 AND MIT** |
| `starlette` | 1.6.0 | 2026-08-08T18:27:56Z | **BSD-3-Clause** |
| `uvicorn` | 0.53.0 | 2026-09-14T07:44:22Z | **BSD-3-Clause** |
| `watchfiles` | 1.2.0 | 2026-05-18T04:31:08Z | **MIT** |

⚠ **`uvicorn` 0.53.0 (2026-09-14) is INSIDE the 72h window** as of 2026-09-15 (HYLLA §2). If uvicorn
is ever adopted, take the previous stable and note the pending bump.

**Best practice = `websockets`**, and critically **it does not require an async framework**:

PRIMARY — websockets docs, https://websockets.readthedocs.io/en/stable/index.html

> "websockets is a library for building WebSocket servers and clients in Python with a focus on
> correctness, simplicity, robustness, and performance."
> "The **threading** implementation is a good alternative for clients, especially if you aren't
> familiar with asyncio."
> "The Sans-I/O implementation is designed for integrating in third-party libraries, typically
> application servers."

PRIMARY — https://websockets.readthedocs.io/en/stable/reference/sync/server.html

> "Create a WebSocket server listening on `host` and `port`. Whenever a client connects, the server
> creates a ServerConnection, performs the opening handshake, and delegates to the `handler`
> function."
> "`broadcast()` relies on `concurrent.futures.ThreadPoolExecutor` to send the messages. Make sure
> the thread pool is large enough relative to the number of clients, so that slow or stuck
> connections don't clog it. **If that's an issue, then you should be using an asynchronous
> implementation.**"

So `websockets.sync.server.serve` runs threaded and its `Server` "mirrors the API of Python's
`BaseServer`" — i.e. it can run in its own thread on its own port alongside a stdlib
`ThreadingHTTPServer` with no event loop anywhere in the process. `aiohttp` and `starlette` both
require asyncio (starlette additionally requires an ASGI server such as uvicorn), so both are worse
fits for a threaded stdlib prototype.

**RECOMMENDATION Q2: do not adopt WebSockets for this prototype. If forced later, `websockets`
17.1 (BSD-3-Clause) via `websockets.sync.server`, threaded, own port.**

---

## Q3 — `uv` for a small internal CLI

### (a) Single-file deps — PEP 723 inline script metadata

PRIMARY — PEP 723, https://peps.python.org/pep-0723/

> `dependencies`: "A list of strings that specifies the runtime dependencies of the script. Each
> entry MUST be a valid PEP 508 dependency."
> `requires-python`: "A string that specifies the Python version(s) with which the script is
> compatible. The value of this field MUST be a valid version specifier."

Block format per the PEP: "a single `#`, followed by a single space, followed by three forward
slashes, followed by a single space, followed by the type of metadata", closed by "a single `#`,
followed by a single space, followed by three forward slashes". Example from the PEP:

```python
# /// script
# requires-python = ">=3.11"
# dependencies = [
#   "requests<3",
#   "rich",
# ]
# ///
```

PRIMARY — uv docs, https://docs.astral.sh/uv/guides/scripts/ — uv supports it and writes it for you:

> "`uv add --script`" … "uv will automatically create an environment with the dependencies necessary
> to run the script"

Locking: "Scripts can be locked using `uv lock --script`, which creates an adjacent `.lock` file" and
"Once locked, subsequent operations like `uv run --script`, `uv add --script`, `uv export --script`,
and `uv tree --script` will reuse the locked" environment.

### (b) Executable entry point

Two documented shapes, pick by whether you want a single file or a package.

PRIMARY — uv docs (URL above), single file:

> "A shebang can be added to make a script executable without using `uv run`"

with the documented form `#!/usr/bin/env -S uv run --script`. `chmod +x` and it is a command.

PRIMARY — Python Packaging, entry points,
https://packaging.python.org/en/latest/specifications/entry-points/ — for a real package:

> "The name of the entry point should be usable as a command in a system shell after the package is
> installed. The object reference points to a function which will be called with no arguments when
> this command is run."

i.e. `[project.scripts] hyllaboard = "hyllaboard.cli:main"`, installable with `uv tool install`
(`uv tool install` appears 7× in the uv CLI reference, https://docs.astral.sh/uv/reference/cli/).

### (c) `uv run --with`? — YES

PRIMARY — uv docs (URL above):

> "Request the dependency using the `--with` option"

with documented forms `uv run --with 'rich>12,<13' example.py` and repeating the flag for multiple
dependencies. `--with` occurs 13× in the uv CLI reference (measured, same session).

### Fast dev loop — uv has none

**VERDICT: REFUTED for `uv run --reload`.** Measured against the full uv CLI reference page
(https://docs.astral.sh/uv/reference/cli/, 1,163,762 bytes fetched this session):

- `rg -c -- '--reload'` → exit 1, zero matches.
- `rg -c -- 'watch'` → exit 1, zero matches.
- **Positive controls on the same file, same tool**: `--with` → 13 matches; `uv tool install` → 7
  matches. The query works; the zero is a real zero.

Local uv on this machine: `uv 0.12.13 (Homebrew 2026-09-10 aarch64-apple-darwin)`.

**There is no `uv run --reload`.** Reload is Q5's problem.

**RECOMMENDATION Q3: single-file `# /// script` PEP 723 block + `#!/usr/bin/env -S uv run --script`
shebang. Use `uv add --script` to edit deps and `uv lock --script` once the prototype stabilises.
Use `uv run --with` for one-off experiments. Promote to `[project.scripts]` + `uv tool install`
only if it outgrows one file.**

---

## Q4 — Browser graph rendering, ~200–3000 nodes, click-to-traverse

All versions/dates/licences from the npm registry JSON API (PRIMARY), `https://registry.npmjs.org/<pkg>`,
queried 2026-09-15. "No build step?" was determined by **fetching the actual dist file and grepping
for bare module specifiers** — not by reading a docs page.

| package | latest | released | licence | loadable with NO build step? |
|---|---|---|---|---|
| `@cosmos.gl/graph` | **3.4.1** | 2026-08-13T15:37:50Z | MIT | **YES via `dist/index.min.js` (UMD)**; NO via `dist/index.js` |
| `cytoscape` | **3.34.3** | 2026-09-07T16:01:53Z | MIT | **YES — `dist/cytoscape.esm.mjs` is fully self-contained ESM** |
| `sigma` | **3.0.3** | 2026-04-30T13:04:02Z | MIT | Partly — relative-only ESM, but needs `graphology` too |
| `d3-force` | **3.0.0** | 2021-06-05T19:11:01Z | ISC | Only with an import map (relative + 3 bare deps) |
| `elkjs` | **0.12.0** | 2026-07-17T08:07:54Z | **EPL-2.0 OR GPL-3.0-or-later** | YES (`lib/elk.bundled.js`, UMD) |

### `@cosmos.gl/graph` 3.4.1 — the load-bearing finding

The package's own `package.json` (fetched from the registry) has `"main": "dist/index.js"`,
`"type": "module"`, `"license": "MIT"`, **no `exports` map and no `module` field**, and its `LICENCE`
file begins "MIT License / Copyright Contributors to the cosmos.gl project."

Its README (fetched at the pinned version, `@cosmos.gl/graph@3.4.1/README.md`) documents npm only:

```
npm install @cosmos.gl/graph
```
```js
import { Graph } from '@cosmos.gl/graph'
```

**Two different dist files, and the distinction decides the whole question:**

- `dist/index.js` — **ESM with 14 bare specifiers**, measured this session by grepping the actual
  file: `@luma.gl/core`, `@luma.gl/engine`, `@luma.gl/webgl`, `d3-array`, `d3-color`, `d3-drag`,
  `d3-ease`, `d3-scale`, `d3-selection`, `d3-zoom`, `dompurify`, `gl-bench`, `gl-matrix`, `random`.
  A browser cannot resolve these from a plain file server **without an import map**.
- `dist/index.min.js` — **701,405 bytes, UMD, fully self-contained.** Head:
  `(function(q,Ae){typeof exports=="object"&&typeof module<"u"?Ae(exports):typeof define=="function"&&define.amd?define(["exports"],Ae):(q=typeof globalThis<"u"?globalThis:q||self,Ae(q.Cosmos={}))})(this…`
  Tail ends `Object.defineProperty(q,Symbol.toStringTag,{value:"Module"})});`. Zero bare specifiers
  matched. It attaches a `Cosmos` global.

**So a stdlib Python server CAN serve cosmos.gl with no node build step**: vendor
`dist/index.min.js` into a static dir and load it with a classic `<script src>`, reading
`window.Cosmos`. (Note HYLLA §9 / DL-105 requires the *ESM* entry under Vite 8 — that rule is about
the bundler path and does not govern a no-build prototype. If the prototype later moves to Vite,
switch to `dist/index.js`.)

The import-map alternative, if you prefer the ESM entry:
PRIMARY — MDN, https://developer.mozilla.org/en-US/docs/Web/HTML/Reference/Elements/script/type/importmap
> "Import maps allow developers to specify (almost) any text they want in the module specifier; the
> map provides a corresponding value that will replace the text when the module specifier is
> resolved."
> "This feature is well established and works across many devices and browser versions. It's been
> available across browsers since March 2023."

That works, but it means hand-maintaining 14 mappings and vendoring 14 transitive packages. The UMD
file is one file.

### `cytoscape` 3.34.3 — the easiest no-build option

`dist/cytoscape.esm.mjs` fetched this session: **1,109,153 bytes, and `rg -c '^\s*import[ {]'`
returns exit 1 — zero import statements at all.** It is a self-contained ESM bundle. Drop the file
next to your HTML, `import cytoscape from './cytoscape.esm.mjs'`, done. Registry `exports` map
confirms `{".":{"import":"./dist/cytoscape.esm.mjs","require":"./dist/cytoscape.cjs.js"}}`.
Cytoscape has first-class built-in click/tap events and selectors, which is exactly
"click-to-traverse". It is canvas/SVG-class, not GPU — 3000 nodes is within range but layout will
be the slow part, not rendering.

### `sigma` 3.0.3

ESM entry `dist/sigma.esm.js` imports only relative paths — measured: `./colors-…`, `./data-…`,
`./index-…`, `./inherits-…`, `./normalization-…`, `../settings/dist/…`, `../types/dist/…`. So it
loads from a local file server **if you serve the whole package directory** (note two of the paths
escape `dist/`). But:

PRIMARY — sigma.js docs, https://www.sigmajs.org/docs/ — "Sigma.js is…built on top of graphology";
setup says "Add `sigma` and `graphology` to your project", `npm install sigma graphology`,
`import Graph from "graphology"; import Sigma from "sigma";`

`graphology` latest **0.26.0**, released **2025-01-26T10:25:05Z**, licence **MIT** (registry), ships
`dist/graphology.esm.js` and `dist/graphology.umd.min.js`. So sigma is a two-package, multi-file
vendor job. Workable, but strictly more moving parts than cytoscape or cosmos-UMD.

### `d3-force` 3.0.0 — ISC, but note the date

Released **2021-06-05** — over four years old. That is not automatically a defect (d3 modules are
stable), but per HYLLA §2 it is "never OLDER than we have a reason for" and would need a `WHY`. Its
`exports` map is `{"umd":"./dist/d3-force.min.js","default":"./src/index.js"}`; `src/index.js` is
relative-only re-exports, but the package depends on `d3-dispatch`, `d3-quadtree`, `d3-timer` — bare
specifiers, so ESM needs an import map. The UMD file loads with no build step. d3-force is layout
only; you write the canvas renderer and all hit-testing yourself. Most work of the five.

### `elkjs` 0.12.0 — LICENCE BLOCKER

Registry licence field: **`EPL-2.0 OR GPL-3.0-or-later`**, and the shipped `LICENSE.md` begins
"# Eclipse Public License - v 2.0". `lib/elk.bundled.js` is UMD and loads with no build step.

**HYLLA §2 rejects GPL-3.0 outright in the shipped binary.** The dual licence means EPL-2.0 is
selectable, which is *file-level* copyleft and not the strong-copyleft case §2 rejects — but this is
a JS asset served to a browser, not linked into the Rust binary, and the constitution does not
resolve that case. **FORK FOR THE ORCHESTRATOR: do not adopt elkjs without a ruling.** Also note
elkjs is a *layout engine only*, not a renderer, so it buys nothing we need here.

**RECOMMENDATION Q4, in order:**
1. **`cytoscape` 3.34.3 (MIT)** for the prototype. One self-contained `.mjs` file, zero build step,
   built-in click/tap traversal, comfortable at 200–3000 nodes.
2. **`@cosmos.gl/graph` 3.4.1 (MIT) via `dist/index.min.js` UMD** if you want the prototype to share
   a renderer with the real FE. Also zero build step. Higher ceiling (GPU), higher API surface.
3. Skip sigma (two packages, multi-file), skip d3-force (you'd write the renderer), **skip elkjs
   pending a licence ruling**.

---

## Q5 — Hot reload, Python server + static/TS frontend, no heavy toolchain

**`uv` supplies nothing.** Measured above: zero `--reload`, zero `watch` in the uv CLI reference,
with two positive controls proving the query works.

**`watchfiles` 1.2.0, MIT, released 2026-05-18T04:31:08Z** (PyPI JSON API) is the documented
minimal answer for the Python half.

PRIMARY — watchfiles docs, https://watchfiles.helpmanual.io/cli/

> The `watchfiles` command monitors directories and automatically restarts either a shell command or
> Python function when file changes are detected. Syntax `watchfiles [options] target [paths ...]`,
> where `target` is "Command or dotted function path to run" and `paths` are "Filesystem paths to
> watch, defaults to current directory".
> Documented example: `watchfiles --filter python 'pytest --lf' src tests`
> `--grace-period`: "Number of seconds after the process is started before watching for changes"

So: `uv run --with watchfiles watchfiles --filter python 'python board.py' .` — one command, no
project file, restarts the server on save.

**For the frontend, prefer NO reload tooling at all.** If you take the Q4 recommendation, the
frontend is a plain HTML file plus one vendored `.mjs`/UMD file served by the same Python server —
browser refresh *is* the reload loop, and there is no TS compile step to watch. That is the
simplest documented option because it is the absence of an option.

**If TS is non-negotiable**, Vite's own proxy is the documented way to keep one origin:

PRIMARY — Vite docs, https://vite.dev/config/server-options
> `server.proxy` — "Configure custom proxy rules for the dev server. Expects an object of
> `{ key: options }` pairs." Documented example includes `'/foo': 'http://localhost:4567'` and an
> `/api` entry with `target`, `changeOrigin`, `rewrite`.
> `server.watch` — "accepts file system watcher settings passed to chokidar"; the server
> "automatically ignores `.git/`, `node_modules/`, and build directories by default."

`vite` latest **8.3.0**, released **2026-09-10T11:30:26Z**, MIT (npm registry). Note its runtime deps
include `rolldown` and `lightningcss` — this is the "heavy toolchain" the question was trying to
avoid, and it is ~1 native-binary dependency chain for a prototype. **Only take it if TS is a hard
requirement.** ⚠ Vite 8.3.0 released 2026-09-10 is more than 72h old as of 2026-09-15 — clear under
HYLLA §2.

**RECOMMENDATION Q5: `watchfiles` for the Python process, browser refresh for the frontend, plain
JS (no TS) in the prototype. Introduce Vite + `server.proxy` only if TS becomes mandatory.**

---

## SELF-AUDIT

| # | Claim | Backing tool call | Verdict |
|---|---|---|---|
| 1 | `ThreadingHTTPServer` is thread-per-request | WebFetch docs.python.org/3/library/http.server.html | VERIFIED (verbatim) |
| 2 | HTTP/1.1 in `BaseHTTPRequestHandler` requires accurate Content-Length on all responses | same | VERIFIED (verbatim) |
| 3 | `wfile` is `io.BufferedIOBase` ⇒ explicit flush needed | same | VERIFIED (verbatim) |
| 4 | headers buffered until `end_headers()` | same | VERIFIED (verbatim) |
| 5 | **`BaseHTTPRequestHandler` ships no chunked-transfer encoder** | WebFetch of the module docs only | **PARTIAL — absence claim.** Verified only that the documented API surface contains no such method. NOT verified against CPython source. To close: read `Lib/http/server.py` at the running interpreter's version. HYLLA §12 blocks capability-absence claims without an accept-vs-control probe; treat as a hypothesis. Mitigation: the recommendation (HTTP/1.0 on the SSE route) does not depend on it. |
| 6 | `daemon_threads` defaults to `False`; `block_on_close` semantics | WebFetch docs.python.org/3/library/socketserver.html | VERIFIED (verbatim) |
| 7 | SSE requires `Content-Type: text/event-stream`, else fail connection | WebFetch html.spec.whatwg.org SSE | VERIFIED (verbatim) |
| 8 | SSE body processed incrementally, line by line | same | VERIFIED |
| 9 | `EventSource` cannot set custom request headers; GET/potential-CORS | same | VERIFIED (verbatim) |
| 10 | `Last-Event-ID` auto-added on reconnect | same | VERIFIED (verbatim) |
| 11 | 6 SSE connections per browser per domain over HTTP/1.1, "won't fix"; HTTP/2 negotiates, default 100 | WebFetch MDN Using server-sent events | VERIFIED (verbatim) |
| 12 | SSE wire format (`\n\n`, `event`/`data`/`id`/`retry`, `:` comments) | same | VERIFIED (verbatim) |
| 13 | **`http.server` has no HTTP/2 support** | inferred from `protocol_version` doc listing only HTTP/1.0 and HTTP/1.1 | **PARTIAL — absence claim**, not independently probed. Consequence if wrong: the 6-connection ceiling would not bind. Low risk. |
| 14 | `http.client.HTTPResponse` implements `io.BufferedIOBase`, all reader ops | WebFetch docs.python.org/3/library/http.client.html | VERIFIED (verbatim) |
| 15 | `AF_UNIX` available on modern Unix/macOS/Windows | WebFetch docs.python.org/3/library/socket.html | VERIFIED (verbatim) |
| 16 | websockets 17.1, BSD-3-Clause, 2026-08-26 | Bash curl pypi.org/pypi/websockets/json | VERIFIED (registry API) |
| 17 | aiohttp 3.14.3 / starlette 1.6.0 / uvicorn 0.53.0 / watchfiles 1.2.0 versions, dates, licences | same Bash call | VERIFIED (registry API) |
| 18 | **RUSTSEC/OSV advisory status of any package above** | not queried | **UNVERIFIED — could not retrieve.** No advisory query was run in this session, for PyPI or npm. To close: query OSV.dev `POST /v1/query` per package with a positive control (a package with a known advisory) to prove a zero is a real zero. **Do not treat any package here as advisory-clean.** |
| 19 | websockets offers asyncio/threading/trio/Sans-I/O; threading is a real option | WebFetch websockets.readthedocs.io/en/stable/index.html | VERIFIED (verbatim) |
| 20 | `websockets.sync.server.serve` semantics + ThreadPoolExecutor caveat | WebFetch .../reference/sync/server.html | VERIFIED (verbatim) |
| 21 | **`aiohttp`/`starlette` require asyncio** | not fetched from their own docs this session | **UNVERIFIED — could not retrieve.** Asserted from general knowledge. To close: fetch aiohttp and starlette docs index. Does not change the recommendation (we recommend no WebSockets). |
| 22 | PEP 723 block format, `dependencies`, `requires-python`, example | WebFetch peps.python.org/pep-0723 | VERIFIED (verbatim) |
| 23 | uv supports PEP 723; `uv add --script`, `uv lock --script`, shebang form, `uv run --with` | WebFetch docs.astral.sh/uv/guides/scripts | VERIFIED (verbatim) |
| 24 | **uv has NO `--reload` and NO `watch`** | Bash curl of docs.astral.sh/uv/reference/cli (1,163,762 bytes) + `rg -c`, with positive controls `--with`=13, `uv tool install`=7 | VERIFIED — zero is a proven zero |
| 25 | local uv is 0.12.13 | Bash `uv --version` | VERIFIED |
| 26 | console_scripts/`[project.scripts]` semantics | WebFetch packaging.python.org entry-points | VERIFIED (verbatim) |
| 27 | npm versions/dates/licences for cosmos.gl, cytoscape, sigma, d3-force, elkjs, vite, graphology | Bash curl registry.npmjs.org + jq | VERIFIED (registry API) |
| 28 | cosmos.gl `dist/index.js` has exactly those 14 bare specifiers | Bash curl of the actual file + `rg` | VERIFIED (byte-level) |
| 29 | cosmos.gl `dist/index.min.js` is self-contained UMD, 701,405 bytes, sets `Cosmos` global | Bash curl + head/tail/wc | VERIFIED (byte-level) |
| 30 | cosmos.gl README documents npm install only | Bash curl README.md at pinned 3.4.1 | VERIFIED (verbatim) |
| 31 | cosmos.gl LICENCE is MIT | Bash curl of LICENCE file at 3.4.1 | VERIFIED (verbatim) |
| 32 | `cytoscape.esm.mjs` has zero import statements (self-contained) | Bash curl + `rg -c '^\s*import[ {]'` → exit 1 | VERIFIED. ⚠ Weaker than ideal: the regex is line-anchored; a dynamic `import()` or a mid-line import would evade it. Risk low for a Rollup ESM bundle, but **not a proven universal**. |
| 33 | sigma ESM entry uses only relative specifiers, two escaping `dist/` | Bash curl + `rg -o "from '…'"` | VERIFIED (byte-level) |
| 34 | sigma requires graphology | WebFetch sigmajs.org/docs | VERIFIED (verbatim) |
| 35 | elkjs is dual `EPL-2.0 OR GPL-3.0-or-later`; LICENSE.md is EPL-2.0 | Bash curl registry + LICENSE.md | VERIFIED |
| 36 | import maps resolve bare specifiers; available across browsers since March 2023 | WebFetch MDN importmap | VERIFIED (verbatim) |
| 37 | watchfiles CLI restarts a command on change; documented args | WebFetch watchfiles.helpmanual.io/cli | VERIFIED (verbatim) |
| 38 | Vite `server.proxy` / `server.watch` semantics and example | WebFetch vite.dev/config/server-options | VERIFIED (verbatim) |
| 39 | **Cytoscape performance at 3000 nodes / "layout is the slow part"** | not measured | **UNVERIFIED — engineering judgement, not a citation.** No benchmark was run or retrieved. To close: render the real corpus and measure. |
| 40 | **cosmos.gl UMD actually works when loaded via `<script src>` in a browser** | not executed | **UNVERIFIED.** The file's shape was byte-verified as UMD; that it initialises correctly standalone was not observed. To close: load it in a browser and construct a `Cosmos.Graph`. |

### Instruction-integrity note
I received no mid-session instruction preferring shell tools over the built-ins. Every file read in
this session was of remote content over `curl`/WebFetch (not repository files); the one repository
write is the artifact this dispatch named, made with `Write`.
