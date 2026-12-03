/**
 * A W3C WebDriver session on the REAL desktop app: the driver served from
 * inside a binary built with the `wdio` feature (`README.md` in this folder).
 * Plain HTTP, so this tier needs nothing the app's own tests do not.
 */

import { existsSync, readFileSync, rmSync } from "node:fs";
import { FixtureBoundExpired, isFixtureBoundExpiry } from "../fixture-bound";
import { KEYSTROKE_SCRIPT } from "./keystroke";

/** The W3C name of an element reference in a reply. */
const ELEMENT = "element-6066-11e4-a52e-4f735466cecf";

/** Every request is bounded: a driver that stops answering fails the test. */
const REQUEST_MS = 30_000;

/**
 * The rest between two checks of a page that is not yet as asked. A check is
 * itself several trips to the app's main thread, so a shorter rest only adds
 * load; a longer one is time every waiting step loses after the page is
 * ready. This matches the driver's own rest between reads of a script's
 * answer.
 */
const POLL_MS = 50;

/**
 * The command palette's box, only while the palette is open. A palette that
 * just ran a command stays in the page while it fades out, and a window
 * covered by others stops animating, so that fade can last until the window
 * shows again: text typed there is lost when it goes.
 */
export const OPEN_PALETTE =
  '[role="dialog"][data-state="open"] input[placeholder^="Type a command"]';

/** A point in the page's CSS pixels, with the pixel ratio AppKit scales by. */
export type PagePoint = { x: number; y: number; dpr: number };

/**
 * The screen the window is on, as the page reads it (`avail` is the room
 * left for windows by the menu bar and the Dock), the window's frame, as W3C
 * Get Window Rect gives it, and the page's own inner size.
 */
export type WindowSizes = {
  screen: {
    width: number;
    height: number;
    availWidth: number;
    availHeight: number;
    scale: number;
  };
  frame: { x: number; y: number; width: number; height: number };
  inner: { width: number; height: number };
};

/** `sizes` as one line, for a log or a failure message. */
export function sizesLine(s: WindowSizes): string {
  return (
    `screen ${s.screen.width}x${s.screen.height} ` +
    `(room for windows ${s.screen.availWidth}x${s.screen.availHeight}) at scale ${s.screen.scale}; ` +
    `window frame ${s.frame.width}x${s.frame.height} at ${s.frame.x},${s.frame.y}; ` +
    `page ${s.inner.width}x${s.inner.height}`
  );
}

export class WebDriverProtocolError extends Error {
  constructor(
    readonly code: string,
    readonly status: number,
    readonly method: string,
    readonly route: string,
    readonly protocolMessage: string,
  ) {
    super(`${method} ${route} → ${status}: ${code}: ${protocolMessage}`);
    this.name = "WebDriverProtocolError";
  }
}

export class WebDriver {
  private constructor(
    private readonly base: string,
    private readonly id: string,
  ) {}

  /** Opens a session on the app serving WebDriver at `base`. */
  static async open(base: string): Promise<WebDriver> {
    const reply = await call(base, "POST", "/session", {
      capabilities: { alwaysMatch: {}, firstMatch: [{}] },
    });
    const id = (reply as { sessionId?: string }).sessionId;
    if (typeof id !== "string") {
      throw new Error(`no session id from ${base}: ${JSON.stringify(reply)}`);
    }
    return new WebDriver(base, id);
  }

  async close(): Promise<void> {
    await call(this.base, "DELETE", `/session/${this.id}`);
  }

  /** Runs `script` in the page and returns what it returns. */
  async run<T>(script: string, ...args: unknown[]): Promise<T> {
    return (await call(this.base, "POST", `/session/${this.id}/execute/sync`, {
      script,
      args,
    })) as T;
  }

  /** Runs `script`, which ends by calling its last argument with the answer. */
  async runAsync<T>(script: string, ...args: unknown[]): Promise<T> {
    return (await call(this.base, "POST", `/session/${this.id}/execute/async`, {
      script,
      args,
    })) as T;
  }

  /**
   * Calls a desktop command through the page's own IPC bridge, as the app
   * does: `{ok}` with its answer, or `{err}` with what it rejected with.
   */
  async invoke(
    cmd: string,
    args: Record<string, unknown> = {},
  ): Promise<{ ok: unknown } | { err: unknown }> {
    return this.runAsync(
      `const done = arguments[arguments.length - 1];
       window.__TAURI_INTERNALS__.invoke(arguments[0], arguments[1])
         .then((ok) => done({ ok: ok === undefined ? null : ok }))
         .catch((err) => done({ err: err === undefined ? null : err }));`,
      cmd,
      args,
    );
  }

  /**
   * `invoke` for a command that takes raw bytes, as the app sends a file:
   * `bytes` as the body and `headers` beside it.
   */
  async invokeRaw(
    cmd: string,
    bytes: Uint8Array,
    headers: Record<string, string>,
  ): Promise<{ ok: unknown } | { err: unknown }> {
    return this.runAsync(
      `const done = arguments[arguments.length - 1];
       window.__TAURI_INTERNALS__.invoke(arguments[0], new Uint8Array(arguments[1]), { headers: arguments[2] })
         .then((ok) => done({ ok: ok === undefined ? null : ok }))
         .catch((err) => done({ err: err === undefined ? null : err }));`,
      cmd,
      Array.from(bytes),
      headers,
    );
  }

  /**
   * Sends `input` through AppKit (`src-tauri/src/wdio_native.rs`): WebDriver's
   * own pointer actions are page events, and a page event never shows what
   * the OS's own mouse does. Returns what AppKit reported, read from
   * `report`, a file this test may write.
   */
  async nativeInput(
    report: string,
    input: Record<string, unknown>,
  ): Promise<Record<string, unknown>> {
    rmSync(report, { force: true });
    const asked = await this.invoke("plugin:event|emit", {
      event: "wdio-native-input",
      payload: { input, report },
    });
    if (!("ok" in asked)) {
      throw new Error(`native input ${JSON.stringify(input)}: ${asked.err}`);
    }
    return this.until(
      `AppKit's report for ${JSON.stringify(input)}`,
      async () => {
        if (!existsSync(report)) return null;
        const answer = JSON.parse(readFileSync(report, "utf8"));
        rmSync(report, { force: true });
        if (answer.error) throw new Error(`native input: ${answer.error}`);
        return answer;
      },
      20_000,
    );
  }

  /**
   * A click by AppKit's own mouse at the centre of `element`, scrolled into
   * view first as a WebDriver click scrolls it. The driver's own click calls
   * the element's `click()` and sends no press, so a control that acts on the
   * press, as a Radix menu trigger does, never sees it. `report` is as for
   * `nativeInput`.
   */
  async nativeClick(report: string, element: string): Promise<void> {
    const at = await this.run<PagePoint | null>(
      `const e = arguments[0];
       e.scrollIntoView({ block: "center", inline: "center" });
       const r = e.getBoundingClientRect();
       return r.width === 0 || r.height === 0 ? null
         : { x: r.left + r.width / 2, y: r.top + r.height / 2, dpr: window.devicePixelRatio };`,
      { [ELEMENT]: element },
    );
    if (at === null)
      throw new Error(`native click: element ${element} has no box`);
    await this.nativeClickAt(report, at);
  }

  /** A click by AppKit's own mouse at `at`: the press, then the release. */
  async nativeClickAt(report: string, at: PagePoint): Promise<void> {
    for (const phase of ["down", "up"] as const) {
      await this.nativeInput(report, {
        kind: "left_mouse",
        phase,
        x: at.x,
        y: at.y,
        device_pixel_ratio: at.dpr,
      });
    }
  }

  /** How long a script may run before the driver gives up on its answer. */
  async scriptTimeout(ms: number): Promise<void> {
    await call(this.base, "POST", `/session/${this.id}/timeouts`, {
      script: ms,
    });
  }

  /** The first element matching a CSS selector, or null. */
  async find(css: string): Promise<string | null> {
    let value: unknown;
    try {
      value = await call(this.base, "POST", `/session/${this.id}/element`, {
        using: "css selector",
        value: css,
      });
    } catch (error) {
      if (
        error instanceof WebDriverProtocolError &&
        error.code === "no such element"
      )
        return null;
      throw error;
    }
    if (
      typeof value !== "object" ||
      value === null ||
      !(ELEMENT in value) ||
      typeof value[ELEMENT] !== "string" ||
      value[ELEMENT] === ""
    ) {
      throw new Error(
        `malformed WebDriver element reply: ${JSON.stringify(value)}`,
      );
    }
    return value[ELEMENT];
  }

  /** Navigation only: a detached target is reacquired, never a write retried. */
  async findAndClick(
    what: string,
    find: () => Promise<string | null>,
    afterFind?: (element: string) => Promise<void>,
  ): Promise<void> {
    const deadline = Date.now() + 30_000;
    let prepared = false;
    for (;;) {
      let element: string | null;
      try {
        element = await find();
      } catch (error) {
        if (
          !(error instanceof WebDriverProtocolError) ||
          error.code !== "stale element reference"
        )
          throw error;
        element = null;
      }
      if (element !== null) {
        // Preconditions must fail the caller, even if they throw a stale error.
        if (!prepared) {
          prepared = true;
          await afterFind?.(element);
        }
        try {
          await this.click(element);
          return;
        } catch (error) {
          if (
            !(error instanceof WebDriverProtocolError) ||
            error.code !== "stale element reference"
          )
            throw error;
        }
      }
      if (Date.now() > deadline) {
        throw new FixtureBoundExpired(`${what}: not within 30000 ms`);
      }
      await new Promise((resolve) => setTimeout(resolve, POLL_MS));
    }
  }

  /** A click as WebDriver makes one: at the element's centre. */
  async click(element: string): Promise<void> {
    await call(
      this.base,
      "POST",
      `/session/${this.id}/element/${element}/click`,
      {},
    );
  }

  async wheel(x: number, y: number, deltaY: number): Promise<void> {
    await call(this.base, "POST", `/session/${this.id}/actions`, {
      actions: [
        {
          type: "wheel",
          id: "history",
          actions: [
            {
              type: "scroll",
              origin: "viewport",
              x,
              y,
              deltaX: 0,
              deltaY,
              duration: 200,
            },
          ],
        },
      ],
    });
  }

  /** One key pressed and let go, as the keyboard sends it: `` is Escape. */
  async press(key: string): Promise<void> {
    await call(this.base, "POST", `/session/${this.id}/actions`, {
      actions: [
        {
          type: "key",
          id: "keyboard",
          actions: [
            { type: "keyDown", value: key },
            { type: "keyUp", value: key },
          ],
        },
      ],
    });
  }

  /**
   * Types `text` into whatever has focus, key by key, as a person does.
   * Element Send Keys also scrolls its element into view after typing, which
   * hides what the page itself does with the scroll as text is typed. Not the
   * driver's key actions: they send the text even after the page cancelled
   * the keydown, so a terminal, which writes from the keydown, would take
   * every character twice (`keystroke.ts`).
   */
  async keys(text: string): Promise<void> {
    await this.run(KEYSTROKE_SCRIPT, text);
  }

  /** Types `text` into an element, as WebDriver's Element Send Keys does. */
  async type(element: string, text: string): Promise<void> {
    await call(
      this.base,
      "POST",
      `/session/${this.id}/element/${element}/value`,
      { text },
    );
  }

  /** Empties an editable element, as WebDriver's Element Clear does. */
  async clear(element: string): Promise<void> {
    await call(
      this.base,
      "POST",
      `/session/${this.id}/element/${element}/clear`,
      {},
    );
  }

  /** The window's size, as W3C Get Window Rect gives it. */
  async size(): Promise<{ width: number; height: number }> {
    return (await call(
      this.base,
      "GET",
      `/session/${this.id}/window/rect`,
    )) as { width: number; height: number };
  }

  /** Sizes the window, as W3C Set Window Rect does. */
  async setSize(width: number, height: number): Promise<void> {
    await call(this.base, "POST", `/session/${this.id}/window/rect`, {
      width,
      height,
    });
  }

  /** The screen, the window's frame and the page's size, as they are now. */
  async sizes(): Promise<WindowSizes> {
    const page = await this.run<Omit<WindowSizes, "frame">>(
      `return {
         screen: { width: screen.width, height: screen.height,
           availWidth: screen.availWidth, availHeight: screen.availHeight, scale: devicePixelRatio },
         inner: { width: innerWidth, height: innerHeight },
       };`,
    );
    const frame = (await call(
      this.base,
      "GET",
      `/session/${this.id}/window/rect`,
    )) as WindowSizes["frame"];
    return { ...page, frame };
  }

  /**
   * Sizes the window to `width` by `height` and waits until the page is at
   * least `need`. A screen with too little room gives a smaller window than
   * asked: that fails with one line naming the size asked, the size given and
   * the screen's room, and the gate never re-runs it as a slow machine.
   */
  async sizeTo(
    width: number,
    height: number,
    need: { width: number; height: number } = { width, height },
  ): Promise<WindowSizes> {
    await this.setSize(width, height);
    const seen: { last?: WindowSizes } = {};
    try {
      const got = await this.until(
        `a page of at least ${need.width}x${need.height}`,
        async () => {
          seen.last = await this.sizes();
          return seen.last.inner.width >= need.width &&
            seen.last.inner.height >= need.height
            ? seen.last
            : null;
        },
      );
      console.log(
        `real-app window asked ${width}x${height}: ${sizesLine(got)}`,
      );
      return got;
    } catch (e) {
      if (!isFixtureBoundExpiry(e) || seen.last === undefined) throw e;
      throw new Error(
        `asked for a window ${width}x${height}, and this test needs a page of at least ` +
          `${need.width}x${need.height}; got ${sizesLine(seen.last)}`,
        { cause: e },
      );
    }
  }

  /** The window this session drives now, as W3C Get Window Handle names it. */
  async windowHandle(): Promise<string> {
    return (await call(
      this.base,
      "GET",
      `/session/${this.id}/window`,
    )) as string;
  }

  /** Every window the app has open, as W3C Get Window Handles names them. */
  async windowHandles(): Promise<string[]> {
    return (await call(
      this.base,
      "GET",
      `/session/${this.id}/window/handles`,
    )) as string[];
  }

  /** Drives the window `handle` from now on, as W3C Switch To Window does. */
  async switchTo(handle: string): Promise<void> {
    await call(this.base, "POST", `/session/${this.id}/window`, { handle });
  }

  /**
   * The path of the page window `handle` shows, that window made current.
   * Read with Get Current URL, one script answered by the page it ran in.
   * Execute Script leaves its answer in the page for a second script to
   * collect, so a page that changes between the two, as a window just built
   * changes from its blank page, takes the answer with it and the request
   * waits out the driver's whole script timeout.
   */
  async pagePath(handle: string): Promise<string> {
    await this.switchTo(handle);
    const url = (await call(
      this.base,
      "GET",
      `/session/${this.id}/url`,
    )) as string;
    // The page's own `location.pathname` is "/" at the root; a parsed
    // `tauri://localhost`, a scheme the URL standard does not know, is "".
    return new URL(url).pathname || "/";
  }

  /** The open window whose page path matches `page`, made current. */
  async windowShowing(page: RegExp): Promise<string> {
    return this.until(`the window on ${page}`, async () => {
      for (const h of await this.windowHandles()) {
        if (page.test(await this.pagePath(h))) return h;
      }
      return null;
    });
  }

  /** Closes the window this session drives, as W3C Close Window does. */
  async closeWindow(): Promise<void> {
    await call(this.base, "DELETE", `/session/${this.id}/window`);
  }

  /**
   * The window as it is drawn, PNG bytes. Refused while the page paints no
   * frame: WebKit stops painting a window it counts hidden, so its pixels
   * would show an earlier page than the one the test just asserted on. The
   * same check as `screenshot` in `src-tauri/tests/real_app/mod.rs`.
   */
  async screenshot(): Promise<Buffer> {
    const seen = await this.runAsync<{ visibility: string; painted?: false }>(
      `const done = arguments[arguments.length - 1];
       requestAnimationFrame(() => done({ visibility: document.visibilityState }));
       setTimeout(() => done({ visibility: document.visibilityState, painted: false }), 2000);`,
    );
    if (seen.visibility !== "visible" || "painted" in seen) {
      throw new Error(
        `the window is not painting (${JSON.stringify(seen)}); a screenshot now would show a ` +
          "stale frame. Uncover some of its window and re-run; never bring it to the front.",
      );
    }
    const b64 = (await call(
      this.base,
      "GET",
      `/session/${this.id}/screenshot`,
    )) as string;
    return Buffer.from(b64, "base64");
  }

  /**
   * The Hylla sidebar's tab whose words are `words`, its folded edge opened
   * first, as a person does once the window has drawn. Waits for the drawn
   * sidebars first: the IPC bridge answers before the app has drawn them, and
   * an edge looked for then is not there yet, so it would never be opened.
   * The edge is pressed once, never per try: it toggles.
   */
  async hyllaTab(words: string): Promise<string> {
    await this.until("the sidebars drawn", async () =>
      (await this.run<boolean>(
        "return document.querySelector('aside[data-sidebar-group]') !== null;",
      ))
        ? true
        : null,
    );
    const edge = await this.find('button[aria-label="Show Hylla"]');
    if (edge) await this.click(edge);
    return this.until(`the ${words} tab`, async () =>
      (await this.run<boolean>(
        `document.querySelectorAll("[data-realapp-hylla-tab]").forEach((b) => b.removeAttribute("data-realapp-hylla-tab"));
         const tab = [...document.querySelectorAll("button")]
           .find((b) => (b.textContent ?? "").trim() === arguments[0]);
         tab?.setAttribute("data-realapp-hylla-tab", "");
         return tab !== undefined;`,
        words,
      ))
        ? this.find("[data-realapp-hylla-tab]")
        : null,
    );
  }

  /**
   * Polls `check` until it returns a value that is not null, or throws. Its
   * deadline is a bound expiry only when nothing but the clock failed it: a
   * last error of the check's own is a wrong value, and the gate never re-runs
   * one (`xtask/src/gate_flakes.rs`).
   */
  async until<T>(
    what: string,
    check: () => Promise<T | null>,
    ms = 30_000,
  ): Promise<T> {
    const deadline = Date.now() + ms;
    let last: unknown = null;
    for (;;) {
      try {
        const got = await check();
        if (got !== null) return got;
      } catch (e) {
        last = e;
      }
      if (Date.now() > deadline) {
        if (last === null || isFixtureBoundExpiry(last))
          throw new FixtureBoundExpired(`${what}: not within ${ms} ms`, {
            cause: last ?? undefined,
          });
        throw new Error(
          `${what}: not within ${ms} ms (last error: ${String(last)})`,
        );
      }
      await new Promise((r) => setTimeout(r, POLL_MS));
    }
  }
}

async function raw(
  base: string,
  method: string,
  path: string,
  body?: unknown,
): Promise<{ status: number; value: unknown }> {
  let res: Response;
  let text: string;
  try {
    res = await fetch(`${base}${path}`, {
      method,
      headers: { "content-type": "application/json" },
      body: body === undefined ? undefined : JSON.stringify(body),
      signal: AbortSignal.timeout(REQUEST_MS),
    });
    text = await res.text();
  } catch (cause) {
    // Only this request's own deadline is a bound expiry; a refused connection
    // is what a dead app gives, and stays real.
    if (cause instanceof DOMException && cause.name === "TimeoutError")
      throw new FixtureBoundExpired(
        `${method} ${path}: WebDriver request failed`,
        { cause },
      );
    throw new Error(`${method} ${path}: WebDriver request failed`, { cause });
  }
  let parsed: { value?: unknown } = {};
  try {
    parsed = text ? JSON.parse(text) : {};
  } catch (cause) {
    throw new Error(`${method} ${path}: not JSON (${res.status}): ${text}`, {
      cause,
    });
  }
  if (typeof parsed !== "object" || parsed === null || !("value" in parsed)) {
    throw new Error(
      `${method} ${path}: malformed WebDriver reply (${res.status})`,
    );
  }
  return { status: res.status, value: parsed.value };
}

async function call(
  base: string,
  method: string,
  path: string,
  body?: unknown,
): Promise<unknown> {
  const { status, value } = await raw(base, method, path, body);
  if (status >= 400) {
    if (
      typeof value !== "object" ||
      value === null ||
      !("error" in value) ||
      typeof value.error !== "string" ||
      !("message" in value) ||
      typeof value.message !== "string"
    ) {
      throw new Error(
        `${method} ${path}: malformed WebDriver error (${status})`,
      );
    }
    throw new WebDriverProtocolError(
      value.error,
      status,
      method,
      path,
      value.message,
    );
  }
  return value;
}
