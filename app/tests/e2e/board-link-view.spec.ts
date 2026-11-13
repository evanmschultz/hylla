import { execFileSync } from "node:child_process";
import { mkdirSync, writeFileSync } from "node:fs";
import path from "node:path";
import { AxeBuilder } from "./a11y-scan";
import { BACKEND_URL } from "./backend";
import { boardTile } from "./board-tile";
import { collectBrowserErrors } from "./console-collectors";
import { expect, type Page, test } from "./protocol-capture";
import { serveFolder, workWrite } from "./work-writes";

/**
 * A LINKED FILE ON A PHONE (DL-644 item 6, N3): a tap on a file link opens
 * its pinned lines full screen, long lines wrapped so a continuation row
 * never starts left of its own line's first character, the number on a
 * line's first row only, a 44 pt "Don't wrap"; Back returns to the comment
 * at the same place, focus on the link. Against the LIVE devserver, which
 * reads the file by its pin (`/link_read`, `/attachment`).
 *
 * On a desktop width: the focused code shows its ring, in the preview and
 * the full view, and the full view relays itself out as the window resizes.
 */

const KANBAN_URL = "/kanban.html";
const ORCH = "e2e-orchestrator";

/** A Rust-like file whose lines are long and nested, as real code is. */
const SOURCE = [
  "impl AttachmentFile {",
  "    /// Reads the file and refuses it if its size or hash changed since it was attached.",
  "    pub fn read_verified(&self, policy: &AttachPolicy) -> Result<Vec<u8>, WorkError> {",
  "        let bytes = std::fs::read(&self.path).map_err(|e| WorkError::AttachmentGone { path: self.path.clone(), reason: e.to_string() })?;",
  "        if bytes.len() as u64 > policy.max_bytes {",
  "            return Err(WorkError::AttachmentTooLarge { path: self.path.clone(), size: bytes.len() as u64, limit: policy.max_bytes });",
  "        }",
  "        if bytes.len() as u64 != self.size || sha256_hex(&bytes) != self.sha256 {",
  "            return Err(WorkError::AttachmentChanged { path: self.path.clone(), was: self.sha256.clone(), now: sha256_hex(&bytes) });",
  "        }",
  "        Ok(bytes)",
  "    }",
  ...Array.from({ length: 28 }, (_, i) => `    // filler line ${i + 13}`),
  "}",
].join("\n");

/** Runs git in `dir` as a person would, with a name of its own. */
function git(dir: string, ...args: string[]): void {
  execFileSync(
    "git",
    ["-c", "user.name=E2E", "-c", "user.email=e2e@example.com", ...args],
    { cwd: dir, stdio: "ignore" },
  );
}

interface Seeded {
  cardId: string;
  attachmentId: string;
}

/** A card whose one comment links lines 3 to 10 of a committed file. */
async function seed(page: Page, project: string): Promise<Seeded> {
  const stamp = `${project}-${Date.now().toString(36)}`;
  const repo = path.join(serveFolder(), `link-view-${stamp}`);
  mkdirSync(path.join(repo, "src"), { recursive: true });
  const file = path.join(repo, "src", "attachment.rs");
  writeFileSync(file, SOURCE);
  git(repo, "init", "-q", "-b", "main");
  git(repo, "add", "-A");
  git(repo, "commit", "-q", "-m", "first");
  const key = `e2e-link-view-${stamp}`;
  const card = workWrite("hylla_card_create", {
    card_id: key,
    author: ORCH,
    column: "backlog",
    title: `Link view ${project}`,
    body: "Read the lines the comment links.",
  }) as { node_id: string };
  workWrite("hylla_card_comment", {
    card_key: key,
    author: ORCH,
    body: "The read refuses a changed file: [attachment.rs L3–10](./ref/r1).",
    links: [
      {
        key: "r1",
        target: { kind: "file", path: file, lines: { start: 3, end: 10 } },
      },
    ],
  });
  const res = await page.request.get(`${BACKEND_URL}/kanban_board`);
  expect(res.ok()).toBe(true);
  const board = (await res.json()) as {
    free_cards: {
      id: string;
      comments: {
        links?: { target: { kind: string; attachment_id?: string } }[];
      }[];
    }[];
  };
  const attachmentId = board.free_cards
    .find((c) => c.id === card.node_id)
    ?.comments.flatMap((c) => c.links ?? [])
    .find((l) => l.target.kind === "file")?.target.attachment_id;
  if (attachmentId === undefined) throw new Error("the comment linked no file");
  // The person trusts it, as the first open would ask them to.
  const trusted = await page.request.post(`${BACKEND_URL}/attachment_trust`, {
    data: { id: attachmentId, decision: "trusted" },
  });
  expect(trusted.ok()).toBe(true);
  return { cardId: card.node_id, attachmentId };
}

/**
 * Wrapped rows that start left of their own line's first character
 * (`outdent`), rows split inside a word that would have fit whole on a
 * continuation row (`midword`), words too wide for any row (`forced`), and
 * lines numbered on more than their first row.
 */
function measureWrap(page: Page) {
  return page.evaluate(() => {
    const lines = [
      ...document.querySelectorAll<HTMLElement>(
        '[data-testid="link-full-view"] .cm-line',
      ),
    ];
    let outdent = 0;
    let wrapped = 0;
    let midword = 0;
    let forced = 0;
    /** The first words split that would have fit, for the failure's message. */
    const split: Record<string, unknown>[] = [];
    /** The first rows that start too far left, for the failure's message. */
    const bad: Record<string, unknown>[] = [];
    for (const line of lines) {
      const walker = document.createTreeWalker(line, NodeFilter.SHOW_TEXT);
      const chars: { node: Text; at: number }[] = [];
      for (let n = walker.nextNode(); n !== null; n = walker.nextNode()) {
        const text = n as Text;
        for (let i = 0; i < text.data.length; i++)
          chars.push({ node: text, at: i });
      }
      const first = chars.find((c) => c.node.data[c.at]?.trim() !== "");
      if (first === undefined) continue;
      const rect = (c: { node: Text; at: number }) => {
        const r = document.createRange();
        r.setStart(c.node, c.at);
        r.setEnd(c.node, c.at + 1);
        return r.getBoundingClientRect();
      };
      const firstX = rect(first).left;
      const firstTop = rect(chars[0] ?? first).top;
      const rows = new Map<number, number>();
      for (const c of chars) {
        const r = rect(c);
        if (r.width === 0) continue;
        const top = Math.round(r.top);
        rows.set(
          top,
          Math.min(rows.get(top) ?? Number.POSITIVE_INFINITY, r.left),
        );
      }
      // A row break between two characters that are both part of one word
      // split that word. It may, only when the word is wider than the room a
      // continuation row has: the line's width less its hanging indent.
      const css = getComputedStyle(line);
      const charWidth = rect(first).width;
      const room = Math.floor(
        (line.clientWidth -
          Number.parseFloat(css.paddingLeft) -
          Number.parseFloat(css.paddingRight)) /
          charWidth,
      );
      const text = chars.map((c) => c.node.data[c.at] ?? "").join("");
      const tops = chars.map((c) => Math.round(rect(c).top));
      for (let i = 0; i + 1 < chars.length; i++) {
        if (tops[i + 1] === tops[i]) continue;
        if (/\s/.test(text[i] ?? " ") || /\s/.test(text[i + 1] ?? " "))
          continue;
        let from = i;
        while (from > 0 && !/\s/.test(text[from - 1] ?? " ")) from -= 1;
        let to = i + 1;
        while (to + 1 < text.length && !/\s/.test(text[to + 1] ?? " ")) to += 1;
        const word = text.slice(from, to + 1);
        if (word.length > room) forced += 1;
        else {
          midword += 1;
          if (split.length < 3) split.push({ word, room });
        }
      }
      for (const [top, left] of rows) {
        if (top <= Math.round(firstTop)) continue;
        wrapped += 1;
        if (left < firstX - 0.5) {
          outdent += 1;
          if (bad.length < 3)
            bad.push({
              style: line.getAttribute("style"),
              firstX,
              firstTop,
              top,
              left,
              text: line.textContent?.slice(0, 40) ?? "",
            });
        }
      }
    }
    const numbers = [
      ...document.querySelectorAll<HTMLElement>(
        '[data-testid="link-full-view"] .cm-lineNumbers .cm-gutterElement',
      ),
    ]
      .map((g) => g.textContent ?? "")
      .filter((t) => /^\d+$/.test(t));
    return {
      lines: lines.length,
      wrapped,
      outdent,
      bad,
      midword,
      forced,
      split,
      numbered: numbers.length,
      distinct: new Set(numbers).size,
    };
  });
}

test.describe("a linked file's preview and full view (live devserver)", () => {
  test("a tap opens it full screen, wrapped under its own indent, and Back returns to the same place", async ({
    page,
  }, testInfo) => {
    test.skip(
      !testInfo.project.name.endsWith("375x667"),
      "a phone width opens the view full screen; a desktop opens it in a window",
    );
    test.setTimeout(120_000);
    const project = testInfo.project.name;
    const errors = collectBrowserErrors(page);
    const seeded = await seed(page, project);
    const shots = process.env.HYLLA_E2E_LOOK_DIR;

    for (const colorScheme of ["light", "dark"] as const) {
      await page.emulateMedia({ colorScheme });
      await page.goto(KANBAN_URL);
      const opener = await boardTile(page, seeded.cardId);
      await expect(opener).toBeAttached({ timeout: 30_000 });
      await opener.scrollIntoViewIfNeeded();
      await opener.click();
      const detail = page.getByTestId("kanban-card-detail");
      await expect(detail).toBeVisible();
      const link = detail.locator('a[data-hylla-ref="file"]');
      await expect(link).toHaveText("attachment.rs L3–10");
      await link.scrollIntoViewIfNeeded();
      const before = await link.evaluate((a) => a.getBoundingClientRect().top);

      await link.click();
      const view = page.getByTestId("link-full-view");
      await expect(view).toHaveAttribute("data-full-screen", "");
      // The pinned bytes, drawn: CodeMirror draws only the rows in view.
      await expect(view.locator(".cm-content")).toContainText(
        "WorkError::AttachmentChanged",
      );
      const size = page.viewportSize();
      if (size === null) throw new Error("the project sets no viewport");
      // Measured once its opening animation has settled.
      await expect
        .poll(async () => {
          const box = await view.boundingBox();
          return box === null
            ? null
            : [Math.round(box.width), Math.round(box.height)];
        })
        .toEqual([size.width, size.height]);
      await expect(view.locator(".cm-lineWrapping")).toHaveCount(1);
      await expect(view.locator(".cm-linked-line")).toHaveCount(8);
      const wrap = await measureWrap(page);
      expect(wrap.wrapped, JSON.stringify(wrap)).toBeGreaterThan(0);
      expect(wrap.outdent, JSON.stringify(wrap)).toBe(0);
      expect(wrap.midword, JSON.stringify(wrap)).toBe(0);
      expect(wrap.numbered).toBe(wrap.distinct);
      // The instrument's own control: breaking anywhere splits words that
      // would fit, and `midword` must see it.
      const anywhere = await page.addStyleTag({
        content:
          '[data-testid="link-full-view"] .cm-line { word-break: break-all !important; }',
      });
      const control = await measureWrap(page);
      expect(control.midword, JSON.stringify(control)).toBeGreaterThan(0);
      await anywhere.evaluate((s) => (s as HTMLStyleElement).remove());
      expect((await measureWrap(page)).midword).toBe(0);
      const unwrap = view.getByRole("button", { name: "Don't wrap" });
      const unwrapBox = await unwrap.boundingBox();
      expect(unwrapBox?.height ?? 0).toBeGreaterThanOrEqual(44);
      const back = view.getByRole("button", { name: "Back" });
      expect((await back.boundingBox())?.height ?? 0).toBeGreaterThanOrEqual(
        44,
      );
      // The code's own colours are the chosen editor theme's palette, the
      // same in every file the app opens; this view's own surfaces, line
      // numbers and range included, are held to the rules here.
      const axe = await new AxeBuilder({ page })
        .include('[data-testid="link-full-view"]')
        .exclude('[data-testid="link-full-view"] .cm-line > span')
        .withTags(["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"])
        .analyze();
      expect(
        axe.violations,
        `${colorScheme}: ${JSON.stringify(axe.violations, null, 2)}`,
      ).toEqual([]);
      await page.screenshot({
        path: shots
          ? path.join(shots, `look-phone-wrap-${colorScheme}-${project}.png`)
          : testInfo.outputPath(`link-view-wrap-${colorScheme}.png`),
      });

      // "Don't wrap": one row per line, scrolled sideways instead.
      await unwrap.click();
      await expect(view.locator(".cm-lineWrapping")).toHaveCount(0);
      expect((await measureWrap(page)).wrapped).toBe(0);
      await view.getByRole("button", { name: "Wrap lines" }).click();
      await expect(view.locator(".cm-lineWrapping")).toHaveCount(1);

      // Back: the comment where it was, focus on the link.
      await back.click();
      await expect(view).toBeHidden();
      await expect(link).toBeFocused();
      const after = await link.evaluate((a) => a.getBoundingClientRect().top);
      expect(Math.abs(after - before)).toBeLessThanOrEqual(1);
    }
    await expect(page.locator('[role="alert"]')).toHaveCount(0);
    expect(errors, errors.join("\n")).toHaveLength(0);
  });

  test("the focused code shows its ring, and the full view takes the layout of the window it is in now", async ({
    page,
  }, testInfo) => {
    // In WebKit too: the desktop app draws with it, and its own window runs
    // in the background in the real-app tests, where WebKit matches no
    // `:focus`, so only here can the ring be read.
    test.skip(
      !testInfo.project.name.endsWith("1280x800"),
      "Space and a resizable window are the desktop's",
    );
    const shots = process.env.HYLLA_E2E_LOOK_DIR;
    test.setTimeout(120_000);
    const errors = collectBrowserErrors(page);
    const seeded = await seed(page, testInfo.project.name);
    await page.goto(KANBAN_URL);
    const opener = await boardTile(page, seeded.cardId);
    await expect(opener).toBeAttached({ timeout: 30_000 });
    await opener.scrollIntoViewIfNeeded();
    await opener.click();
    const detail = page.getByTestId("kanban-card-detail");
    const link = detail.locator('a[data-hylla-ref="file"]');
    await expect(link).toHaveText("attachment.rs L3–10");

    /** The outline a focused element draws: what a person sees as its ring. */
    const ring = (selector: string) =>
      page.evaluate((s) => {
        const el = document.querySelector<HTMLElement>(s);
        if (el === null) return null;
        const style = getComputedStyle(el);
        return {
          style: style.outlineStyle,
          width: Number.parseFloat(style.outlineWidth),
        };
      }, selector);

    // The preview's code region, focused by the Space that opened it.
    await link.focus();
    await page.keyboard.press("Space");
    const region = page.locator(
      '[data-testid="link-preview"] [data-linked-code]',
    );
    await expect(region).toBeFocused();
    // Scrolled to the range, every row it shows whole: none cut by the top
    // edge, and the range's first line in view.
    const rows = await region.evaluate((r) => {
      const edge = r.getBoundingClientRect().top + r.clientTop;
      const bottom = edge + r.clientHeight;
      const all = [...r.querySelectorAll<HTMLElement>("[data-line]")].map(
        (row) => {
          const box = row.getBoundingClientRect();
          return { line: row.dataset.line, top: box.top, bottom: box.bottom };
        },
      );
      const start = r.querySelector<HTMLElement>("[data-linked-line]");
      const at = start?.getBoundingClientRect();
      return {
        scrolled: r.scrollTop,
        cut: all
          .filter((row) => row.top < edge - 0.5 && row.bottom > edge + 0.5)
          .map((row) => row.line),
        startShown:
          at !== undefined && at.top >= edge - 0.5 && at.bottom <= bottom + 0.5,
      };
    });
    expect(rows.scrolled).toBeGreaterThan(0);
    expect(rows.cut).toEqual([]);
    expect(rows.startShown).toBe(true);
    const shown = await ring('[data-testid="link-preview"] [data-linked-code]');
    expect(shown?.style).not.toBe("none");
    expect(shown?.width ?? 0).toBeGreaterThanOrEqual(2);
    await page.screenshot({
      path: shots
        ? path.join(shots, `look-preview-ring-${testInfo.project.name}.png`)
        : testInfo.outputPath("link-preview-ring.png"),
    });

    // Return: the full view, its focused code ringed the same way.
    await page.keyboard.press("Enter");
    const view = page.getByTestId("link-full-view");
    await expect(view.locator(".cm-content")).toBeFocused();
    const editor = await ring(
      '[data-testid="link-full-view"] [data-pinned-editor]',
    );
    expect(editor?.style).not.toBe("none");
    expect(editor?.width ?? 0).toBeGreaterThanOrEqual(2);
    await expect(view).not.toHaveAttribute("data-full-screen");

    // Narrowed to a phone's width while open: full screen, lines wrapped.
    await page.setViewportSize({ width: 375, height: 667 });
    await expect(view).toHaveAttribute("data-full-screen", "");
    await expect(view.locator(".cm-lineWrapping")).toHaveCount(1);
    await expect
      .poll(async () => (await view.boundingBox())?.width ?? 0)
      .toBe(375);
    // Widened again: a window over the card.
    await page.setViewportSize({ width: 1280, height: 800 });
    await expect(view).not.toHaveAttribute("data-full-screen");
    // and one row per line again, as a wide window opens it.
    await expect(view.locator(".cm-lineWrapping")).toHaveCount(0);
    await expect
      .poll(async () => Math.round((await view.boundingBox())?.width ?? 0))
      .toBeLessThan(1280);
    await expect(view.getByRole("button", { name: "Close" })).toBeVisible();
    expect(errors, errors.join("\n")).toHaveLength(0);
  });
});
