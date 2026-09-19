import { createHash } from "node:crypto";
import { existsSync, mkdirSync, readFileSync } from "node:fs";
import { connect } from "node:net";
import { homedir } from "node:os";
import path from "node:path";

import {
  type Browser,
  type BrowserContext,
  devices,
  expect,
  type Page,
  test,
  webkit,
} from "@playwright/test";

/**
 * Real-use proof of the phone client against the LIVE desktop PTY: pair, open
 * a desktop session, type through the one input path, read the echo back in
 * full, and watch a second viewer see the same bytes. Portrait and landscape
 * on the iPhone 17 Pro WebKit profile. Skips by name when the desktop server
 * or the Vite entry is absent — an empty state here would be a false PASS.
 */

const REMOTE_HOST = process.env.HYLLA_REMOTE_HOST ?? "192.168.1.81";
const REMOTE_PORT = Number(process.env.HYLLA_REMOTE_PORT ?? "4960");
const VITE_URL = "http://localhost:1420/mobile.html";
const PAIRING_FILE = path.join(
  homedir(),
  "Library/Application Support/io.hylla.app-dev/remote-pairing.json",
);
const EVIDENCE = path.resolve(
  import.meta.dirname,
  "../../../docs/evidence/MOBILE_UX",
);
// Mirrors pairing.rs TOKEN_DOMAIN: the link carries the derived token, never the secret.
const TOKEN_DOMAIN = "hylla.remote_terminal.auth.v1";
const STRICT_MODE_ABORT =
  "WebSocket is closed before the connection is established";

function listening(host: string, port: number): Promise<boolean> {
  return new Promise((resolve) => {
    const s = connect({ host, port, timeout: 2000 });
    s.once("connect", () => {
      s.destroy();
      resolve(true);
    });
    s.once("timeout", () => {
      s.destroy();
      resolve(false);
    });
    s.once("error", () => resolve(false));
  });
}

function pairingLink(): string {
  const stored = JSON.parse(readFileSync(PAIRING_FILE, "utf8")) as {
    secret: string;
  };
  const token = createHash("sha256")
    .update(TOKEN_DOMAIN)
    .update(Buffer.from(stored.secret, "hex"))
    .digest("hex");
  return `http://${REMOTE_HOST}:${REMOTE_PORT}/#t=${token}`;
}

/** The store plugin is the one IPC the phone shell answers; outside Tauri it is stubbed in memory. */
const STORE_STUB = `(() => {
  const data = {};
  window.__TAURI_INTERNALS__ = {
    transformCallback: () => 0,
    invoke: async (cmd, args) => {
      switch (cmd) {
        case "plugin:store|load": return 1;
        case "plugin:store|get": return [data[args.key], args.key in data];
        case "plugin:store|set": data[args.key] = args.value; return null;
        case "plugin:store|save": return null;
        default: throw new Error("unstubbed IPC " + cmd);
      }
    },
  };
})();`;

async function phone(browser: Browser, profile: string): Promise<{
  ctx: BrowserContext;
  page: Page;
  errors: string[];
}> {
  const ctx = await browser.newContext({
    ...devices[profile],
    colorScheme: "light",
  });
  await ctx.addInitScript(STORE_STUB);
  const page = await ctx.newPage();
  const errors: string[] = [];
  page.on("console", (m) => {
    // Dev StrictMode mounts RemoteApp's effect twice; the first socket is closed mid-handshake by design.
    if (m.type() === "error" && !m.text().includes(STRICT_MODE_ABORT)) {
      errors.push(m.text());
    }
  });
  page.on("pageerror", (e) => errors.push(e.message));
  return { ctx, page, errors };
}

async function pairAndOpen(page: Page, link: string, shot?: string) {
  await page.goto(VITE_URL);
  await page.getByLabel("Pairing code").fill(link);
  if (shot) await page.screenshot({ path: `${shot}-1-pair.png` });
  await page.getByRole("button", { name: "Pair" }).click();
  const list = page.getByRole("list", { name: "Desktop sessions" });
  await expect(list).toBeVisible({ timeout: 15_000 });
  if (shot) await page.screenshot({ path: `${shot}-2-sessions.png` });
  await list.getByRole("button").first().click();
  await expect(page.locator(".xterm-rows")).toBeVisible();
}

/** Text of the rendered grid rows, one string per row. */
async function rows(page: Page): Promise<string[]> {
  return page
    .locator(".xterm-rows > div")
    .evaluateAll((els) => els.map((e) => e.textContent ?? ""));
}

/**
 * PROTOCOL FIXTURE, not the desktop: a 120-column session the live desktop
 * cannot be made to present on demand. Proves the wide-grid read/pan/fit
 * geometry and the input bytes the phone emits; the live test above proves
 * the same path end to end against the real PTY.
 */
const WIDE_COLS = 120;
const WIDE_ROW = `${"w".repeat(WIDE_COLS - 10)}END-OF-ROW`;

// The live leg types into a real desktop shell; only the declared remote config may run it.
test.beforeEach(() => {
  test.skip(
    test.info().project.name !== "mobile-remote",
    "runs only under playwright.remote.config.ts (project mobile-remote)",
  );
});

function serverFrame(tag: number, body: string | number[]): Buffer {
  const payload =
    typeof body === "string" ? Buffer.from(body, "utf8") : Buffer.from(body);
  return Buffer.concat([Buffer.from([tag]), payload]);
}

for (const profile of ["iPhone 17 Pro", "iPhone 17 Pro landscape"]) {
  test(`wide desktop grid reads, pans and fits — ${profile} (fixture)`, async () => {
    test.skip(
      !(await listening("localhost", 1420)),
      "no Vite dev server on :1420 serving mobile.html",
    );
    mkdirSync(EVIDENCE, { recursive: true });
    const tag = profile.includes("landscape") ? "landscape" : "portrait";
    const shot = path.join(EVIDENCE, `${tag}-fixture`);
    const browser = await webkit.launch();
    try {
      const { ctx, page, errors } = await phone(browser, profile);
      const typed: number[] = [];
      await page.routeWebSocket(/\/ws$/, (ws) => {
        ws.onMessage((m) => {
          const b = typeof m === "string" ? Buffer.from(m) : m;
          if (b[0] === 0x01) {
            ws.send(
              serverFrame(
                0x03,
                `[{"id":1,"cols":${WIDE_COLS},"rows":30,"shell_pid":1}]`,
              ),
            );
          } else if (b[0] === 0x02) {
            ws.send(serverFrame(0x01, `{"cols":${WIDE_COLS},"rows":30}`));
            ws.send(Buffer.from([0x02, 0x00]));
            ws.send(
              serverFrame(0x00, `~/work/hylla on main\r\n$ ls -l\r\n${WIDE_ROW}\r\n$ `),
            );
            ws.send(Buffer.from([0x02, 0x02]));
          } else if (b[0] === 0x00) {
            typed.push(...b.subarray(1));
          }
        });
      });
      await pairAndOpen(
        page,
        `http://127.0.0.1:4999/#t=${"a".repeat(64)}`,
      );
      await expect
        .poll(async () => (await rows(page)).some((r) => r.includes("END-OF-ROW")))
        .toBe(true);

      const geom = () =>
        page.evaluate(() => {
          const s = document.querySelector<HTMLElement>("[data-testid=remote-grid]");
          const screen = document.querySelector<HTMLElement>(".xterm-screen");
          const rowsEl = document.querySelector<HTMLElement>(".xterm-rows");
          if (!s || !screen || !rowsEl) throw new Error("grid not mounted");
          const sr = s.getBoundingClientRect();
          return {
            client: s.clientWidth,
            scroll: s.scrollWidth,
            screenRight: screen.getBoundingClientRect().right,
            gridRight: sr.right,
            font: Number.parseFloat(getComputedStyle(rowsEl).fontSize),
          };
        });

      // Readable: legible font, grid wider than the screen, so it pans.
      const read = await geom();
      expect(read.font).toBeGreaterThanOrEqual(11);
      expect(read.scroll).toBeGreaterThan(read.client);
      await page.screenshot({ path: `${shot}-1-readable-left.png` });

      // Panned to the far edge, the row's last column is on screen.
      await page.evaluate(() => {
        const s = document.querySelector<HTMLElement>("[data-testid=remote-grid]");
        if (s) s.scrollLeft = s.scrollWidth;
      });
      const panned = await geom();
      expect(panned.screenRight).toBeLessThanOrEqual(panned.gridRight + 1);
      await page.screenshot({ path: `${shot}-2-readable-panned-right.png` });

      // Fit width: every column on screen at once, no pan.
      await page.getByRole("button", { name: "Fit width" }).click();
      await expect.poll(async () => (await geom()).scroll).toBeLessThanOrEqual(read.client + 1);
      await page.screenshot({ path: `${shot}-3-fit-width.png` });

      // One input path: typed text, Return and Backspace reach the socket as bytes.
      await page.locator("[data-testid=remote-grid]").tap();
      await page.keyboard.type("ab");
      await page.keyboard.press("Enter");
      await page.keyboard.press("Backspace");
      await page.getByRole("button", { name: "Up" }).click();
      await expect
        .poll(() => Buffer.from(typed).toString("latin1"))
        .toBe("ab\r\x7f\x1b[A");

      // SIMULATED keyboard: iOS shrinks only the visual viewport; the key bar must follow its bottom edge.
      const kb = await page.evaluate(async () => {
        const vv = window.visualViewport;
        if (!vv) throw new Error("no visualViewport");
        const h = Math.round(window.innerHeight * 0.55);
        Object.defineProperty(vv, "height", { configurable: true, get: () => h });
        vv.dispatchEvent(new Event("resize"));
        await new Promise((r) => requestAnimationFrame(() => r(null)));
        const bar = document.querySelector('[role="toolbar"]');
        return {
          h,
          barBottom: bar?.getBoundingClientRect().bottom ?? -1,
          state: document.documentElement.dataset.keyboard,
        };
      });
      expect(kb.state).toBe("open");
      expect(Math.abs(kb.barBottom - kb.h)).toBeLessThanOrEqual(1);
      await page.screenshot({ path: `${shot}-4-keyboard-simulated.png` });

      expect(errors).toEqual([]);
      await ctx.close();
    } finally {
      await browser.close();
    }
  });

  test(`phone drives the live desktop PTY — ${profile}`, async () => {
    test.skip(
      !existsSync(PAIRING_FILE),
      `no desktop pairing at ${PAIRING_FILE}: run the Hylla desktop app with remote sharing`,
    );
    test.skip(
      !(await listening(REMOTE_HOST, REMOTE_PORT)),
      `no desktop remote server listening on ${REMOTE_HOST}:${REMOTE_PORT}`,
    );
    test.skip(
      !(await listening("localhost", 1420)),
      "no Vite dev server on :1420 serving mobile.html",
    );
    mkdirSync(EVIDENCE, { recursive: true });
    const tag = profile.includes("landscape") ? "landscape" : "portrait";
    const shot = path.join(EVIDENCE, tag);
    const link = pairingLink();
    const marker = `hylla-mobile-ok-${tag}`;

    const browser = await webkit.launch();
    try {
      const a = await phone(browser, profile);
      await pairAndOpen(a.page, link, shot);
      await a.page.waitForTimeout(500);
      await a.page.screenshot({ path: `${shot}-3-terminal.png` });

      // M1: before any tap, the cursor row is inside the visible grid.
      const cursor = await a.page.evaluate(() => {
        const s = document.querySelector<HTMLElement>("[data-testid=remote-grid]");
        const row = Number(s?.dataset.cursorRow);
        const r = document.querySelectorAll<HTMLElement>(".xterm-rows > div")[row];
        if (!s || !r) return null;
        const sr = s.getBoundingClientRect();
        const cr = r.getBoundingClientRect();
        return { row, top: cr.top, bottom: cr.bottom, viewTop: sr.top, viewBottom: sr.bottom };
      });
      expect(cursor, "cursor row").not.toBeNull();
      if (cursor) {
        expect(cursor.top).toBeGreaterThanOrEqual(cursor.viewTop - 1);
        expect(cursor.bottom).toBeLessThanOrEqual(cursor.viewBottom + 1);
      }

      // B1: emulation cannot inject a non-zero safe-area inset, so this asserts the
      // DECLARED rule reaches the shell; the painted inset is a real-device check.
      const insets = await a.page.evaluate(() => {
        const shell = document.querySelector("[data-testid=mobile-shell]");
        const found = new Set<string>();
        const walk = (rules: CSSRuleList) => {
          for (const r of Array.from(rules)) {
            if (r instanceof CSSStyleRule && shell?.matches(r.selectorText)) {
              for (const side of ["top", "right", "bottom", "left"]) {
                const v = r.style.getPropertyValue(`padding-${side}`);
                if (v.includes(`env(safe-area-inset-${side})`)) found.add(side);
              }
            }
            if ("cssRules" in r) walk((r as CSSGroupingRule).cssRules);
          }
        };
        for (const sheet of Array.from(document.styleSheets)) walk(sheet.cssRules);
        const banner = document.querySelector("[role=status]");
        return {
          sides: [...found].sort(),
          bannerInsideShell: !!shell && !!banner && shell.contains(banner),
        };
      });
      expect(insets.sides).toEqual(["bottom", "left", "right", "top"]);
      expect(insets.bannerInsideShell).toBe(true);

      // F3: iOS zooms the page when focusing an input under 16px.
      const taFont = await a.page.evaluate(() => {
        const ta = document.querySelector(".xterm-helper-textarea");
        return ta ? Number.parseFloat(getComputedStyle(ta).fontSize) : 0;
      });
      expect(taFont).toBeGreaterThanOrEqual(16);

      // A tap on the grid is what opens the iOS keyboard: xterm's textarea takes focus.
      await a.page.locator("[data-testid=remote-grid]").tap();
      await expect
        .poll(() =>
          a.page.evaluate(() =>
            document.activeElement?.classList.contains(
              "xterm-helper-textarea",
            ),
          ),
        )
        .toBe(true);

      await a.page.keyboard.type(`echo ${marker}x`);
      await a.page.keyboard.press("Backspace");
      await a.page.keyboard.press("Enter");
      await expect
        .poll(async () => (await rows(a.page)).some((r) => r.trim() === marker))
        .toBe(true);
      await a.page.screenshot({ path: `${shot}-4-typed.png` });

      // M2: the echoed line's painted glyphs lie wholly inside the visible grid, at a legible size.
      const line = await a.page.evaluate((m) => {
        const s = document.querySelector<HTMLElement>("[data-testid=remote-grid]");
        const rowsEl = document.querySelector<HTMLElement>(".xterm-rows");
        const row = Array.from(
          document.querySelectorAll<HTMLElement>(".xterm-rows > div"),
        ).find((r) => (r.textContent ?? "").trim() === m);
        if (!s || !rowsEl || !row) return null;
        const range = document.createRange();
        range.selectNodeContents(row);
        const g = range.getBoundingClientRect();
        const v = s.getBoundingClientRect();
        return {
          inside:
            g.left >= v.left - 1 &&
            g.right <= v.right + 1 &&
            g.top >= v.top - 1 &&
            g.bottom <= v.bottom + 1,
          glyphs: [g.left, g.right, g.top, g.bottom],
          view: [v.left, v.right, v.top, v.bottom],
          font: Number.parseFloat(getComputedStyle(rowsEl).fontSize),
        };
      }, marker);
      expect(line, "echoed row").not.toBeNull();
      expect(line?.inside, JSON.stringify(line)).toBe(true);
      expect(line?.font ?? 0).toBeGreaterThanOrEqual(11);

      // One remote typist: a second phone joining while A holds the session is refused, visibly.
      const b = await phone(browser, profile);
      await pairAndOpen(b.page, link);
      await expect(b.page.locator("[data-tone=error]")).toContainText(
        "Another device is typing",
      );
      await b.page.screenshot({ path: `${shot}-5-second-phone-refused.png` });
      b.errors.length = 0;

      // A detaches; B joins the SAME desktop PTY, sees A's bytes, and types its own.
      await a.page.getByRole("button", { name: "Sessions" }).click();
      await b.page.getByRole("button", { name: "Sessions" }).click();
      await b.page
        .getByRole("list", { name: "Desktop sessions" })
        .getByRole("button")
        .first()
        .click();
      await expect
        .poll(async () => (await rows(b.page)).some((r) => r.trim() === marker))
        .toBe(true);
      await b.page.locator("[data-testid=remote-grid]").tap();
      await b.page.keyboard.type(`echo second-${marker}`);
      await b.page.keyboard.press("Enter");
      await expect
        .poll(async () =>
          (await rows(b.page)).some((r) => r.trim() === `second-${marker}`),
        )
        .toBe(true);
      await b.page.screenshot({ path: `${shot}-6-second-phone-typed.png` });

      // B detaches; A rejoins and sees B's line in the same PTY.
      await b.page.getByRole("button", { name: "Sessions" }).click();
      await a.page
        .getByRole("list", { name: "Desktop sessions" })
        .getByRole("button")
        .first()
        .click();
      await expect
        .poll(async () =>
          (await rows(a.page)).some((r) => r.trim() === `second-${marker}`),
        )
        .toBe(true);
      await a.page.screenshot({ path: `${shot}-7-first-phone-sees-second.png` });

      // A wide listing, then pan to its right edge.
      await a.page.locator("[data-testid=remote-grid]").tap();
      await a.page.keyboard.type("ls -la /usr/bin | head -20");
      await a.page.keyboard.press("Enter");
      await a.page.waitForTimeout(800);
      await a.page.screenshot({ path: `${shot}-8-ls.png` });
      await a.page.evaluate(() => {
        const s = document.querySelector<HTMLElement>(
          "[data-testid=remote-grid]",
        );
        if (s) s.scrollLeft = s.scrollWidth;
      });
      await a.page.screenshot({ path: `${shot}-9-ls-panned-right.png` });
      await a.page.getByRole("button", { name: "Fit width" }).click();
      await a.page.waitForTimeout(300);
      await a.page.screenshot({ path: `${shot}-10-ls-fit-width.png` });

      expect(a.errors, "phone A console errors").toEqual([]);
      expect(b.errors, "phone B console errors").toEqual([]);
      await b.ctx.close();
      await a.ctx.close();
    } finally {
      await browser.close();
    }
  });
}
