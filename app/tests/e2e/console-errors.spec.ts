import { createHash } from "node:crypto";
import { readdirSync, readFileSync } from "node:fs";
import http from "node:http";
import type { AddressInfo } from "node:net";
import path from "node:path";
import {
  collectBrowserErrors,
  collectConsoleErrors,
  collectPageErrors,
} from "./console-collectors";
import { expect, test } from "./protocol-capture";
import { test as strict, expect as strictExpect } from "./strict-page";

/**
 * POSITIVE CONTROLS plus RANGING LOCK for `console-collectors.ts`. A negative
 * assertion cannot tell a working listener from a SILENT one, since a wrong
 * event name or a filter matching nothing passes it,
 * so the five marker controls in `console + pageerror collector control` fire
 * the channels for real.
 *
 * `only console-collectors.ts registers browser error listeners` exists because
 * a spec defining its own listeners is outside every control's reach.
 */

/** Unique literals, so a capture can be matched exactly rather than by substring. */
const CONSOLE_MARKER = "HYLLA_POSCTL_CONSOLE_ERROR_9f21";
const PAGE_ERROR_MARKER = "HYLLA_POSCTL_PAGE_ERROR_9f21";
const MERGED_CONSOLE_MARKER = "HYLLA_POSCTL_MERGED_CONSOLE_9f21";
const MERGED_PAGE_MARKER = "HYLLA_POSCTL_MERGED_PAGE_9f21";
const SOURCED_CONSOLE_MARKER = "HYLLA_POSCTL_SOURCED_CONSOLE_9f21";
const FALLBACK_CONSOLE_MARKER = "HYLLA_POSCTL_FALLBACK_CONSOLE_9f21";
const CHILD_FRAME_MARKER = "HYLLA_POSCTL_CHILDFRAME_CONSOLE_9f21";
const STRICT_CONSOLE_MARKER = "HYLLA_POSCTL_STRICT_CONSOLE_9f21";
const STRICT_PAGE_MARKER = "HYLLA_POSCTL_STRICT_PAGE_9f21";

const SPEC_DIR = import.meta.dirname;

/** Excluded from the ranging lock below; every other `*.ts` under SPEC_DIR is scanned. */
const COLLECTOR_MODULE = "console-collectors.ts";

/**
 * Textual guard over the SPELLED literal: a receiver, a dot, an event-emitter
 * method, then a quoted `console` or `pageerror`. `\s*` spans newlines, so a
 * formatter-wrapped call is matched too, and `addListener` or `once` is reached
 * by the method alternation. There is no receiver component, so a copy on a
 * receiver other than `page` is reached whatever that receiver is named — the
 * `non-page receiver` fixture row is what says NO about that.
 *
 * A plain backtick literal is in the quote class, so only a SUBSTITUTION
 * template escapes. DECLARED LIMITS, each of them a MISS this guard does not
 * catch: computed event names, bracket access (`page["on"]`), `.call`,
 * `Reflect.apply`, channel strings built by concatenation, substitution
 * templates, `page.waitForEvent`, a comment between `(` and the channel, and
 * whitespace between the method and its paren — every claim above and every
 * miss here is asserted BY NAME over constant fixtures in `the registration
 * pattern matches every spelling its docstring claims and none it declares
 * missed`, so a claim or a miss that diverges from the pattern ON THOSE FIXTURES
 * goes red. A spelling no fixture holds is unranged by that test.
 *
 * Written so the pattern does not match its own source, which would name this
 * file.
 */
const LISTENER_REGISTRATION =
  /\.(?:on|once|addListener|prependListener|prependOnceListener)\(\s*["'`](?:console|pageerror)["'`]/g;

/** `*.ts` files under `dir`, POSIX-relative, recursively. */
function typescriptFilesUnder(dir: string, prefix = ""): string[] {
  const out: string[] = [];
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const rel = prefix === "" ? entry.name : `${prefix}/${entry.name}`;
    if (entry.isDirectory()) {
      out.push(...typescriptFilesUnder(path.join(dir, entry.name), rel));
    } else if (entry.name.endsWith(".ts")) {
      out.push(rel);
    }
  }
  return out.sort();
}

/** 1-based line holding `index` in `text`. */
function lineOfIndex(text: string, index: number): number {
  return text.slice(0, index).split("\n").length;
}

/**
 * `file:line` per match outside the collector module. Scanned as whole file
 * text, not line by line, so a wrapped call is seen; the reported line is that
 * of the method token — the dot — which is the opening-call line unless the
 * receiver sits on its own line. Exclusion is exact POSIX-relative path
 * equality, so a `console-collectors2.ts` does not slip through it.
 */
function registrationsOutsideCollectors(): string[] {
  const out: string[] = [];
  for (const file of typescriptFilesUnder(SPEC_DIR)) {
    if (file === COLLECTOR_MODULE) continue;
    const text = readFileSync(path.join(SPEC_DIR, file), "utf8");
    LISTENER_REGISTRATION.lastIndex = 0;
    let match = LISTENER_REGISTRATION.exec(text);
    while (match !== null) {
      out.push(`${file}:${lineOfIndex(text, match.index)}`);
      match = LISTENER_REGISTRATION.exec(text);
    }
  }
  return out;
}

/**
 * Assembled at run time. A literal caught spelling in THIS file's bytes would be
 * found by the ranging lock and name this file, so the fixtures below cannot
 * spell the channel directly.
 */
const CONSOLE_CHANNEL = ["con", "sole"].join("");
const PAGE_ERROR_CHANNEL = ["page", "err", "or"].join("");

/** Spellings the pattern's docstring claims to reach; `[name, source]`. */
const CAUGHT_SPELLINGS: ReadonlyArray<readonly [string, string]> = [
  ["double-quoted", `page.on("${CONSOLE_CHANNEL}", handler);`],
  ["single-quoted", `page.on('${CONSOLE_CHANNEL}', handler);`],
  [
    "newline after the paren",
    `page.on(\n  "${PAGE_ERROR_CHANNEL}",\n  handler,\n);`,
  ],
  ["plain backtick template", `page.on(\`${CONSOLE_CHANNEL}\`, handler);`],
  [
    "wrap indented as a registration inside test.describe/test",
    `page.on(\n        "${CONSOLE_CHANNEL}",\n        handler,\n      );`,
  ],
  ["receiver split onto its own line", `page\n  .on("${CONSOLE_CHANNEL}", h);`],
  ["non-page receiver", `context.on("${CONSOLE_CHANNEL}", handler);`],
  ["once", `page.once("${CONSOLE_CHANNEL}", handler);`],
  ["addListener", `page.addListener("${PAGE_ERROR_CHANNEL}", handler);`],
  ["prependListener", `page.prependListener("${CONSOLE_CHANNEL}", handler);`],
  [
    "prependOnceListener",
    `page.prependOnceListener("${PAGE_ERROR_CHANNEL}", handler);`,
  ],
];

/** The declared misses, so a spelling that starts being caught goes RED. */
const MISSED_SPELLINGS: ReadonlyArray<readonly [string, string]> = [
  [
    "computed event name",
    `const channel = "${CONSOLE_CHANNEL}";\npage.on(channel, handler);`,
  ],
  ["bracket access", `page["on"]("${CONSOLE_CHANNEL}", handler);`],
  [".call", `page.on.call(page, "${CONSOLE_CHANNEL}", handler);`],
  [
    "Reflect.apply",
    `Reflect.apply(page.on, page, ["${CONSOLE_CHANNEL}", handler]);`,
  ],
  ["concatenated channel", `page.on("con" + "sole", handler);`],
  ["substitution template", `page.on(\`\${channel}\`, handler);`],
  ["waitForEvent", `page.waitForEvent("${CONSOLE_CHANNEL}");`],
  [
    "comment between the paren and the channel",
    `page.on(/* channel */ "${CONSOLE_CHANNEL}", handler);`,
  ],
  ["whitespace before the paren", `page.on ("${CONSOLE_CHANNEL}", handler);`],
];

/** Registration opens on line 3; the two lines above it are the offset under test. */
const WRAPPED_IN_CONTEXT = `const handler = () => {};\nconst other = 1;\npage.on(\n  "${CONSOLE_CHANNEL}",\n  handler,\n);\n`;

test.describe("console + pageerror collector control", () => {
  test("captures a real console error and a real page error with their text", async ({
    page,
  }, testInfo) => {
    test.skip(
      testInfo.project.name !== "desktop-1280x800",
      "collector wiring is viewport-agnostic; one project",
    );
    const consoleErrors = collectConsoleErrors(page);
    const pageErrors = collectPageErrors(page);

    // The real app over the live backend, not `about:blank`: the collectors
    // under control are attached to this page just above.
    await page.goto("/");
    await expect(page.locator("#root")).toBeAttached();

    // Provoked FROM THE PAGE, so the whole listener path runs. No Tauri stub:
    // assertions here are positive, so the shell's own mount errors are
    // harmless noise rather than something to paper over.
    await page.evaluate((marker) => console.error(marker), CONSOLE_MARKER);
    // Thrown out of a timer, because a throw inside `evaluate` is reported to
    // the caller and never reaches the page-error channel as an uncaught
    // exception.
    await page.evaluate((marker) => {
      setTimeout(() => {
        throw new Error(marker);
      }, 0);
    }, PAGE_ERROR_MARKER);

    // Polled: both channels arrive over CDP after the provoking call returns.
    // `toContain` on an array is element equality, so a longer neighbouring
    // message cannot satisfy either assertion.
    await expect.poll(() => consoleErrors).toContain(CONSOLE_MARKER);
    await expect.poll(() => pageErrors).toContain(PAGE_ERROR_MARKER);
  });

  test("merges a real console error and a real page error into one array", async ({
    page,
  }, testInfo) => {
    test.skip(
      testInfo.project.name !== "desktop-1280x800",
      "collector wiring is viewport-agnostic; one project",
    );
    // `collectBrowserErrors` has its own sink and its own registration order, so
    // the single-channel control above cannot say NO about it, and a consumer's
    // `toHaveLength(0)` cannot either.
    const merged = collectBrowserErrors(page);

    await page.goto("/");
    await expect(page.locator("#root")).toBeAttached();

    await page.evaluate(
      (marker) => console.error(marker),
      MERGED_CONSOLE_MARKER,
    );
    await page.evaluate((marker) => {
      setTimeout(() => {
        throw new Error(marker);
      }, 0);
    }, MERGED_PAGE_MARKER);

    // A single array holds both, so a dropped attach on either side goes RED at
    // the two assertions below.
    await expect.poll(() => merged).toContain(MERGED_CONSOLE_MARKER);
    await expect.poll(() => merged).toContain(MERGED_PAGE_MARKER);
  });

  test("prefixes a captured console error with its source when withSource is set", async ({
    page,
  }, testInfo) => {
    test.skip(
      testInfo.project.name !== "desktop-1280x800",
      "collector wiring is viewport-agnostic; one project",
    );
    const sourced = collectConsoleErrors(page, { withSource: true });

    await page.goto("/");
    await expect(page.locator("#root")).toBeAttached();

    await page.evaluate(
      (marker) => console.error(marker),
      SOURCED_CONSOLE_MARKER,
    );

    // The SUFFIX, not the whole entry: a bare `toContain` on the marker cannot
    // tell the `withSource` branch from its absence, because the unprefixed
    // entry satisfies it. Under the dev server this provokes the URL-TRUTHY
    // arm — Vite's client patches `console`, so `location().url` is that
    // module's url, measured `http://localhost:1420/@vite/client`. Only the
    // `: ` terminator is asserted, so this cannot tell that arm from the
    // `<console>` fallback, which no control here reaches.
    await expect
      .poll(() =>
        sourced.filter((entry) =>
          entry.endsWith(`: ${SOURCED_CONSOLE_MARKER}`),
        ),
      )
      .toHaveLength(1);
  });

  test("falls back to <console> when the message carries no source url", async ({
    page,
  }, testInfo) => {
    test.skip(
      testInfo.project.name !== "desktop-1280x800",
      "collector wiring is viewport-agnostic; one project",
    );
    const sourced = collectConsoleErrors(page, { withSource: true });

    // Evaluated before any document script, so no module owns the frame and the
    // message carries no url: of a Worker, a blob:/data: script, a javascript:
    // URL and this, the only MAIN-FRAME origin measured to leave
    // `location().url` empty. Under the dev server a javascript: iframe leaves
    // it empty too and is CAPTURED — `attachConsole` filters on message type
    // alone with no frame component, so a child-frame message reaches the same
    // sink; `docs/evidence/ECR47_ATTEMPT_3.txt` at commit 54510fe6e is that
    // capture. That second
    // origin is CONTROLLED, by the sibling below, so neither path is claimed
    // unique. Both were measured under the dev server; a built target ships a
    // CSP (`src-tauri/tauri.conf.json`) under which neither was measured.
    await page.addInitScript((marker) => {
      console.error(marker);
    }, FALLBACK_CONSOLE_MARKER);

    await page.goto("/");
    await expect(page.locator("#root")).toBeAttached();

    // The WHOLE entry by element equality, so the literal `<console>` prefix is
    // asserted rather than the terminator its sibling control settles for.
    await expect
      .poll(() => sourced)
      .toContain(`<console>: ${FALLBACK_CONSOLE_MARKER}`);
  });

  test("falls back to <console> for a child-frame message with no source url", async ({
    page,
  }, testInfo) => {
    test.skip(
      testInfo.project.name !== "desktop-1280x800",
      "collector wiring is viewport-agnostic; one project",
    );
    // The fallback arm's SECOND origin, so its sibling above cannot claim to be
    // the only one: `attachConsole` carries no frame component, so a message
    // from a `javascript:` frame — which owns no module and reports an empty
    // `location().url` — reaches the page-level sink and takes the same arm.
    // The filter cannot tell this apart from its sibling's message, so what
    // this adds is the arm's REACHABILITY from a child frame, not a second
    // shape. Measured under the dev server only; a built target ships a CSP
    // (`src-tauri/tauri.conf.json`) under which it was not measured.
    const sourced = collectConsoleErrors(page, { withSource: true });

    await page.goto("/");
    await expect(page.locator("#root")).toBeAttached();

    // Appended to the LIVE app document rather than a synthesized one, so the
    // frame inherits a real origin and the arm is not reached via `about:blank`.
    await page.evaluate((marker) => {
      const frame = document.createElement("iframe");
      frame.src = `javascript:console.error(${JSON.stringify(marker)})`;
      document.body.appendChild(frame);
    }, CHILD_FRAME_MARKER);

    // Whole entry by element equality, as its sibling asserts: the `<console>`
    // prefix is the arm, and a longer neighbouring entry cannot satisfy it.
    await expect
      .poll(() => sourced)
      .toContain(`<console>: ${CHILD_FRAME_MARKER}`);
  });

  test("a cross-origin load refused during the page's own reload is excused, not counted", async ({
    page,
  }, testInfo) => {
    test.skip(
      testInfo.project.name !== "webkit-1280x800",
      "the refusal under test is WebKit's; one project",
    );
    const excused: string[] = [];
    const errors = collectBrowserErrors(page, { excused });

    // The shell saves /ui_layout on pagehide (workbench/store.ts). Its
    // mount timing must not choose this control's expected set, so a quiet
    // document explicitly starts both real routes during the same teardown.
    await page.goto("/tests/e2e/fixtures/reload-control.html");
    const before = errors.length;

    // A fetch to the real devserver started in `pagehide`, the old document's
    // teardown: WebKit refuses it and reports it word for word as the gate
    // saw for the app's own polls. Holding a request in flight with
    // `page.route` and reloading was measured NOT to reach this report — the
    // aborted load is a silent `cancelled`.
    const targets = ["ui_layout", "kanban_board"].map(
      (route) => `http://${process.env.HYLLA_FE_API_ADDR}/${route}`,
    );
    await page.evaluate((urls) => {
      window.addEventListener("pagehide", () => {
        for (const url of urls) void fetch(url).catch(() => {});
      });
    }, targets);
    await page.reload();

    const refused = targets
      .map(
        (target) =>
          `${target.slice("http:/".length)} due to access control checks.`,
      )
      .sort();
    // Exact set and cardinality: no missing, extra or duplicate refusal passes.
    await expect.poll(() => [...excused].sort()).toEqual(refused);
    expect(errors.slice(before)).toEqual([]);
  });

  test("a cross-origin refusal outside any navigation is still counted", async ({
    page,
  }, testInfo) => {
    test.skip(
      testInfo.project.name !== "webkit-1280x800",
      "the refusal under test is WebKit's; one project",
    );
    // A server that answers without `Access-Control-Allow-Origin`, so the
    // browser refuses a real response rather than an aborted one.
    const server = http.createServer((_req, res) => {
      res.writeHead(200, { "content-type": "text/plain" });
      res.end("no cors");
    });
    await new Promise<void>((resolve) =>
      server.listen(0, "127.0.0.1", resolve),
    );
    try {
      const { port } = server.address() as AddressInfo;
      const excused: string[] = [];
      const errors = collectBrowserErrors(page, { excused });

      await page.goto("/");
      await expect(page.locator("#root")).toBeAttached();

      const target = `http://127.0.0.1:${port}/refuse`;
      const outcome = await page.evaluate(
        (url) =>
          fetch(url).then(
            () => "loaded",
            () => "refused",
          ),
        target,
      );
      expect(outcome).toBe("refused");

      // The very text the reload control excuses, here counted: element
      // equality, so only the exact WebKit report satisfies it.
      await expect
        .poll(() => errors)
        .toContain(`/127.0.0.1:${port}/refuse due to access control checks.`);
      expect(excused).toEqual([]);
    } finally {
      server.close();
    }
  });

  /**
   * Ranges the pattern over the two fixture tables above, one `expect` per row.
   * `expect` THROWS, so a run names the FIRST failing row only — a second broken
   * row stays hidden until the first is fixed.
   */
  test("the registration pattern matches every spelling its docstring claims and none it declares missed", () => {
    // `registrationsOutsideCollectors` drives `exec` in a loop, which advances
    // `lastIndex` only while the pattern is global; without `g` it would re-match
    // the first real violation forever. Nothing else here can say NO about the
    // flag: with zero violations on disk that loop exits on the first `null`
    // either way.
    expect(LISTENER_REGISTRATION.global, "pattern must stay global").toBe(true);

    // The live constant, not a copy: a narrowing of the pattern must reach here.
    // `lastIndex` is reset per fixture because the pattern is global.
    for (const [name, source] of CAUGHT_SPELLINGS) {
      LISTENER_REGISTRATION.lastIndex = 0;
      expect(
        LISTENER_REGISTRATION.test(source),
        `CAUGHT row not matched: ${name}`,
      ).toBe(true);
    }
    for (const [name, source] of MISSED_SPELLINGS) {
      LISTENER_REGISTRATION.lastIndex = 0;
      expect(
        LISTENER_REGISTRATION.test(source),
        `DECLARED-MISS row now matched: ${name}`,
      ).toBe(false);
    }

    LISTENER_REGISTRATION.lastIndex = 0;
    const wrapped = LISTENER_REGISTRATION.exec(WRAPPED_IN_CONTEXT);
    if (wrapped === null) {
      throw new Error("wrapped registration in context was not matched at all");
    }
    expect(
      lineOfIndex(WRAPPED_IN_CONTEXT, wrapped.index),
      "reported line for a wrapped registration",
    ).toBe(3);
  });

  test("only console-collectors.ts registers browser error listeners", () => {
    expect(
      registrationsOutsideCollectors(),
      `browser error listeners outside ${COLLECTOR_MODULE}; these sites bypass the positive controls in this file — route them through the shared collectors`,
    ).toEqual([]);
  });
});

/**
 * POSITIVE CONTROLS for `strict-page.ts`: a page that logs a console error or
 * throws a page error turns the test red, and only an error the test names
 * passes. Each `fail` case is expected to go red in the fixture's teardown; if
 * the teardown stops failing the test, Playwright reports that case as an
 * unexpected pass.
 */
strict.describe("strict page control", () => {
  strict.beforeEach(({ browserErrors: _ }, testInfo) => {
    strict.skip(
      testInfo.project.name !== "desktop-1280x800",
      "fixture wiring is viewport-agnostic; one project",
    );
  });

  strict.fail(
    "a failed module request keeps its URL and HTTP status in failure evidence",
    async ({ page, browserErrors }) => {
      await page.route("**/module-diagnostic-control.js", (route) =>
        route.fulfill({
          status: 503,
          contentType: "text/javascript",
          body: "",
        }),
      );
      await page.goto("/kanban.html");
      await page.evaluate(async () => {
        try {
          const moduleUrl = "/module-diagnostic-control.js";
          await import(/* @vite-ignore */ moduleUrl);
        } catch {
          console.error("module diagnostic control failed");
        }
      });
      await strictExpect
        .poll(() => browserErrors.seen.join("\n"))
        .toContain("module diagnostic control failed");
    },
  );

  strict(
    "the real Vite socket is observed without retaining its token",
    async ({ page, browserErrors }) => {
      await page.goto("/tests/e2e/fixtures/reload-control.html");
      await strictExpect
        .poll(() => browserErrors.viteEvents)
        .toContainEqual(
          strictExpect.objectContaining({ event: { type: "connected" } }),
        );
      for (const event of browserErrors.viteEvents) {
        strictExpect((event as { url: string }).url).not.toContain("?");
      }
    },
  );

  strict(
    "a reload frame records its replacement document",
    async ({ page, browserErrors }) => {
      const server = http.createServer();
      server.on("upgrade", (request, socket) => {
        const accept = createHash("sha1")
          .update(
            `${request.headers["sec-websocket-key"]}258EAFA5-E914-47DA-95CA-C5AB0DC85B11`,
          )
          .digest("base64");
        socket.write(
          `HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: ${accept}\r\n\r\n`,
        );
        const payload = Buffer.from(
          JSON.stringify({ type: "full-reload", path: "*" }),
        );
        socket.write(
          Buffer.concat([Buffer.from([0x81, payload.length]), payload]),
        );
        socket.end();
      });
      await new Promise<void>((resolve) =>
        server.listen(0, "127.0.0.1", resolve),
      );
      const port = (server.address() as AddressInfo).port;
      try {
        await page.goto("/tests/e2e/fixtures/reload-control.html");
        const before = browserErrors.documents.length;
        await page.evaluate((port) => {
          const socket = new WebSocket(`ws://127.0.0.1:${port}`);
          socket.addEventListener("message", () => location.reload(), {
            once: true,
          });
        }, port);
        await strictExpect
          .poll(() => browserErrors.documents.length)
          .toBe(before + 1);
        await strictExpect
          .poll(() => browserErrors.viteEvents)
          .toContainEqual(
            strictExpect.objectContaining({
              event: { type: "full-reload", path: "*" },
            }),
          );
      } finally {
        await new Promise<void>((resolve, reject) =>
          server.close((error) => (error ? reject(error) : resolve())),
        );
      }
    },
  );

  strict.fail(
    "a console error turns the test red",
    async ({ page, browserErrors }) => {
      await page.goto("about:blank");
      await page.evaluate((m) => console.error(m), STRICT_CONSOLE_MARKER);
      await strictExpect
        .poll(() => browserErrors.seen)
        .toContain(STRICT_CONSOLE_MARKER);
    },
  );

  strict.fail(
    "a page error turns the test red",
    async ({ page, browserErrors }) => {
      await page.goto("about:blank");
      await page.evaluate((m) => {
        setTimeout(() => {
          throw new Error(m);
        }, 0);
      }, STRICT_PAGE_MARKER);
      await strictExpect
        .poll(() => browserErrors.seen)
        .toContain(STRICT_PAGE_MARKER);
    },
  );

  strict(
    "an error the test names passes, and is still seen",
    async ({ page, browserErrors }) => {
      browserErrors.expect(new RegExp(`^${STRICT_CONSOLE_MARKER}$`));
      await page.goto("about:blank");
      await page.evaluate((m) => console.error(m), STRICT_CONSOLE_MARKER);
      await strictExpect
        .poll(() => browserErrors.seen)
        .toContain(STRICT_CONSOLE_MARKER);
    },
  );

  strict.fail(
    "a named error lets no other error through",
    async ({ page, browserErrors }) => {
      browserErrors.expect(new RegExp(`^${STRICT_CONSOLE_MARKER}$`));
      await page.goto("about:blank");
      await page.evaluate((m) => console.error(m), STRICT_CONSOLE_MARKER);
      await page.evaluate((m) => console.error(m), STRICT_PAGE_MARKER);
      await strictExpect
        .poll(() => browserErrors.seen)
        .toContain(STRICT_PAGE_MARKER);
    },
  );
});
