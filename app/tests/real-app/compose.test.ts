import { mkdirSync, readFileSync, realpathSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import path from "node:path";
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { WebDriver } from "./webdriver";

/**
 * THE PERSON WRITES ON THE BOARD IN THE REAL DESKTOP APP (DL-540 item 3,
 * DL-532 item 3): a new card made with a file, and a comment with a file on
 * it, both through the one composer and its "+", over the real IPC. Each file
 * lands in the project's attachments folder on disk, and the card shows it
 * with the creation or the comment it came with, its time and its folder.
 *
 * Opt-in, as every test that opens a window is (`board.test.ts`):
 *
 *   HYLLA_REALAPP_WEBDRIVER  the app's WebDriver, http://127.0.0.1:<port>
 *   HYLLA_REALAPP_SHOTS      where screenshots go (optional; read them)
 *
 * The folder the app works in is made a git repository's root, so the file
 * has a declared place to go; the app's data is the lane's throwaway data.
 */

const WEBDRIVER = process.env.HYLLA_REALAPP_WEBDRIVER;
const SHOTS = process.env.HYLLA_REALAPP_SHOTS;

/** A one-pixel PNG, as a person's screenshot would be, only smaller. */
const PNG_HEX =
  "89504e470d0a1a0a0000000d4948445200000001000000010806000000" +
  "1f15c4890000000d49444154789c6360f8cfc0f01f0005000201e2b7e3" +
  "a10000000049454e44ae426082";

describe.skipIf(WEBDRIVER === undefined)(
  "the person writes on the board in the real desktop app",
  () => {
    let wd: WebDriver;
    let project = "";
    const stamp = Date.now().toString(36);

    async function shot(name: string): Promise<void> {
      if (!SHOTS) return;
      mkdirSync(SHOTS, { recursive: true });
      writeFileSync(path.join(SHOTS, `${name}.png`), await wd.screenshot());
    }

    /** Clicks the first element `css` finds, once there is one. */
    async function press(what: string, css: string): Promise<void> {
      await wd.click(await wd.until(what, () => wd.find(css)));
    }

    /** Marks the button whose words are `words`, so it can be found. */
    async function button(words: string, within = "body"): Promise<string> {
      return wd.until(`the ${words} button`, () =>
        wd
          .run<boolean>(
            `const b = [...document.querySelectorAll(arguments[0] + " button")]
               .find((x) => (x.textContent ?? "").trim() === arguments[1]);
             document.querySelectorAll("[data-realapp-button]").forEach((x) => x.removeAttribute("data-realapp-button"));
             b?.setAttribute("data-realapp-button", "");
             return b !== undefined;`,
            within,
            words,
          )
          .then((found) => (found ? wd.find("[data-realapp-button]") : null)),
      );
    }

    /** A paste of a PNG named `name` into the text box `css` finds. */
    async function pastePicture(css: string, name: string): Promise<void> {
      await wd.run(
        `const hex = arguments[1];
         const bytes = new Uint8Array(hex.match(/../g).map((h) => parseInt(h, 16)));
         const file = new File([bytes], arguments[2], { type: "image/png" });
         const paste = new Event("paste", { bubbles: true, cancelable: true });
         Object.defineProperty(paste, "clipboardData", { value: { files: [file], types: ["Files"] } });
         document.querySelector(arguments[0]).dispatchEvent(paste);
         return true;`,
        css,
        PNG_HEX,
        name,
      );
    }

    async function axe(selector: string): Promise<unknown[]> {
      const require = createRequire(import.meta.url);
      const source = readFileSync(
        require.resolve("axe-core/axe.min.js"),
        "utf8",
      );
      await wd.run(`${source}; return true;`);
      return wd.runAsync<unknown[]>(
        `const done = arguments[arguments.length - 1];
         window.axe.run(document.querySelector(arguments[0]), { runOnly: ["wcag2a", "wcag2aa", "wcag21aa", "wcag22aa"] })
           .then((r) => done(r.violations.map((v) => ({ id: v.id, nodes: v.nodes.map((n) => n.html) }))))
           .catch((e) => done([{ id: "axe failed", nodes: [String(e)] }]));`,
        selector,
      );
    }

    beforeAll(async () => {
      wd = await WebDriver.open(WEBDRIVER as string);
      await wd.until("the IPC bridge in the page", async () =>
        (await wd.run<boolean>(
          "return typeof window.__TAURI_INTERNALS__?.invoke === 'function'",
        ))
          ? true
          : null,
      );
      const dir = await wd.invoke("workspace_current_dir");
      if (!("ok" in dir) || typeof dir.ok !== "string") {
        throw new Error(
          `the app names no working folder: ${JSON.stringify(dir)}`,
        );
      }
      project = dir.ok;
      // A repository's root, so new files have a declared place to go. A new
      // repository sends no event: the app offers its folder again when the
      // window comes back, raised in the page so the real window never takes
      // the developer's keyboard.
      mkdirSync(path.join(project, ".git"), { recursive: true });
      const want = realpathSync(project);
      await wd.until(
        "the folder opened as the project",
        async () => {
          await wd.run(
            "window.dispatchEvent(new Event('focus')); return true;",
          );
          const open = await wd.invoke("hylla_open_project");
          return "ok" in open &&
            (open.ok as { project?: string } | null)?.project === want
            ? true
            : null;
        },
        20_000,
      );
      // The board, where it lives: the Hylla sidebar's Board tab.
      if (!(await wd.find("[data-board-page]"))) {
        await wd.click(await wd.hyllaTab("Board"));
        await wd.until("the board", () => wd.find("[data-board-page]"));
      }
      // The board itself: a card left open is gone back from, card by card,
      // as a person does (‹ is history back, DL-607).
      const shownCard = () =>
        wd.run<string | null>(
          `return document.querySelector('[data-testid="kanban-card-detail"]')?.dataset.cardId ?? null;`,
        );
      for (let id = await shownCard(); id !== null; id = await shownCard()) {
        await press("Back", '[data-testid="kanban-card-back"]');
        const was = id;
        await wd.until("that card gone back from", async () =>
          (await shownCard()) !== was ? true : null,
        );
      }
      // A search left open holds the header's row: closed, New card is back.
      if (await wd.find('[data-testid="kanban-search-close"]'))
        await press("Close search", '[data-testid="kanban-search-close"]');
    }, 60_000);

    afterAll(async () => {
      await wd?.close();
    });

    it("makes a card with a file, and the card shows the file it was made with", async () => {
      const title = `Made in the real app ${stamp}`;
      await press("New card", '[data-testid="kanban-new-card-open"]');
      await wd.until("the new card form", () =>
        wd.find('[data-testid="kanban-new-card-form"]'),
      );
      const form = '[data-testid="kanban-new-card-form"]';
      await wd.type(
        await wd.until("the title", () => wd.find(`${form} input`)),
        title,
      );
      await wd.type(
        await wd.until("the Details box", () => wd.find(`${form} textarea`)),
        "Made by the **person**, with a picture.",
      );
      await wd.until("where files go", async () => {
        const place = await wd.run<string>(
          `return document.querySelector(arguments[0] + ' [data-testid="add-files-place"]')?.textContent ?? "";`,
          form,
        );
        return place.startsWith("Saves to") ? place : null;
      });
      await pastePicture(`${form} textarea`, "made.png");
      await wd.until("the file waiting to go", async () =>
        (
          await wd.run<string>(
            `return document.querySelector('[data-testid="kanban-new-card-files"]')?.textContent ?? "";`,
          )
        ).includes("made.png")
          ? true
          : null,
      );
      const saved = path.join(project, ".hylla", "attachments", "made.png");
      expect(readFileSync(saved).toString("hex")).toBe(PNG_HEX);
      await shot("compose-1-new-card");
      expect(await axe('[data-testid="kanban-new-card"]')).toEqual([]);

      await wd.click(await button("Create card", form));
      await wd.until("the card made", async () =>
        (await wd.run<string>(
          `return document.querySelector('[data-testid="kanban-notice"]')?.textContent ?? "";`,
        )) === `Created “${title}”.`
          ? true
          : null,
      );
      const opener = await wd.until("the card on the board", () =>
        wd
          .run<boolean>(
            `const b = [...document.querySelectorAll("[data-board-card-id]")]
               .find((x) => (x.textContent ?? "").includes(arguments[0]));
             b?.setAttribute("data-realapp-made", "");
             return b !== undefined;`,
            title,
          )
          .then((found) => (found ? wd.find("[data-realapp-made]") : null)),
      );
      await shot("compose-2-board-after-create");
      await wd.click(opener);
      const files = await wd.until("the card's own file, drawn", () =>
        wd.run<{ text: string; img: string } | null>(
          `const d = document.querySelector('[data-testid="kanban-card-detail"]');
           const f = d?.querySelector("[data-file-id]");
           const img = f?.querySelector("img")?.getAttribute("src") ?? "";
           return f && img.startsWith("blob:") ? { text: f.textContent ?? "", img } : null;`,
        ),
      );
      expect(files.text).toContain("made.png");
      expect(files.text).toContain("Saved in");
      expect(files.text).not.toContain("time not recorded");
      expect(files.text).not.toContain("Not opened yet");
      await shot("compose-3-card-made");
    }, 120_000);

    it("comments on the card with a file, and the comment carries it", async () => {
      const form = '[data-testid="kanban-comment-form"]';
      // The box opens folded (DL-605 item 3): the person opens it.
      await press("the box's fold", `${form} [data-testid="composer-fold"]`);
      await wd.type(
        await wd.until("the comment box", () => wd.find(`${form} textarea`)),
        "Here is what I saw.",
      );
      await pastePicture(`${form} textarea`, "saw.png");
      await wd.until("the comment's file waiting", async () =>
        (
          await wd.run<string>(
            `return document.querySelector('[data-testid="kanban-comment-files"]')?.textContent ?? "";`,
          )
        ).includes("saw.png")
          ? true
          : null,
      );
      await shot("compose-4-comment-before-send");
      await wd.click(await button("Send comment", form));
      const entry = await wd.until("the comment with its file", () =>
        wd.run<{ text: string; img: string } | null>(
          `const e = [...document.querySelectorAll('[data-testid="kanban-card-detail"] [data-entry-id]')]
             .find((x) => (x.textContent ?? "").includes("Here is what I saw."));
           const img = e?.querySelector("[data-file-id] img")?.getAttribute("src") ?? "";
           return e && img.startsWith("blob:") ? { text: e.textContent ?? "", img } : null;`,
        ),
      );
      expect(entry.text).toContain("saw.png");
      expect(entry.text).toContain("Saved in");
      expect(
        readFileSync(
          path.join(project, ".hylla", "attachments", "saw.png"),
        ).toString("hex"),
      ).toBe(PNG_HEX);
      await shot("compose-5-comment-sent");
      expect(await axe('[data-testid="kanban-card-detail"]')).toEqual([]);
      // The comment just sent is in view in the thread, not scrolled off.
      await wd.until("the sent comment in view", async () =>
        (await wd.run<boolean>(
          `const body = document.querySelector('[data-testid="kanban-card-body"]');
           const e = [...document.querySelectorAll('[data-testid="kanban-card-detail"] [data-entry-id]')]
             .find((x) => (x.textContent ?? "").includes("Here is what I saw."));
           if (!body || !e) return false;
           const b = body.getBoundingClientRect();
           const r = e.getBoundingClientRect();
           return r.top < b.bottom && r.bottom > b.top;`,
        ))
          ? true
          : null,
      );
    }, 120_000);

    it("folds Details and each comment with the one arrow, and says where each file is in the project's words", async () => {
      const detail = '[data-testid="kanban-card-detail"]';
      // No disclosure triangle anywhere on the card (DL-546 item 1).
      expect(
        await wd.run<number>(
          `return document.querySelectorAll(arguments[0] + " details, " + arguments[0] + " summary").length;`,
          detail,
        ),
      ).toBe(0);
      // Opened here unless the card opened on them: a card opens on its
      // last comment, or its Details with none in the read it opened on
      // (DL-613), and this one's comment was written while it was open.
      const details = await wd.until("the Details arrow", () =>
        wd.run<string | null>(
          `return document.querySelector(arguments[0] + ' button[aria-label$=" details"]')?.getAttribute("aria-expanded") ?? null;`,
          detail,
        ),
      );
      if (details === "false")
        await press(
          "the Details arrow",
          `${detail} button[aria-label="Show details"]`,
        );
      await wd.until("the card's Details, shown", async () =>
        (await wd.run<boolean>(
          `const t = [...document.querySelectorAll(arguments[0] + " [data-fold-body]")]
             .find((x) => (x.textContent ?? "").includes("Made by the"));
           return t !== undefined && !t.closest("[hidden]");`,
          detail,
        ))
          ? true
          : null,
      );
      const files = await wd.run<string>(
        `return [...document.querySelectorAll(arguments[0] + " section")]
           .find((s) => (s.textContent ?? "").startsWith("Linked files"))?.textContent ?? "";`,
        detail,
      );
      expect(files).toContain("The board keeps no copy.");
      expect(files).not.toContain("Nothing is copied");
      // Where it was saved, from the project's name, never the full path.
      expect(files).toMatch(/Saved in [^/][^ ]*\/\.hylla\/attachments/);
      await shot("compose-6-details-open");

      const folded = await wd.run<string | null>(
        `const e = [...document.querySelectorAll(arguments[0] + " [data-entry-id]")]
           .find((x) => (x.textContent ?? "").includes("Here is what I saw."));
         const arrow = e?.querySelector('button[aria-label^="Hide comment by"]');
         if (!arrow) return null;
         arrow.setAttribute("data-realapp-fold", "");
         return arrow.getAttribute("aria-expanded");`,
        detail,
      );
      expect(folded).toBe("true");
      await press("the comment's arrow", "[data-realapp-fold]");
      await wd.until("the comment folded", async () =>
        (await wd.run<boolean>(
          `const a = document.querySelector("[data-realapp-fold]");
           const e = a?.closest("[data-entry-id]");
           const words = [...(e?.querySelectorAll("p") ?? [])]
             .find((p) => (p.textContent ?? "").includes("Here is what I saw."));
           return a?.getAttribute("aria-expanded") === "false" && words?.closest("[hidden]") != null;`,
        ))
          ? true
          : null,
      );
      await shot("compose-7-comment-folded");
      expect(await axe(detail)).toEqual([]);
      await press("Back", '[data-testid="kanban-card-back"]');
    }, 120_000);

    // The ruling on the pinned box (card d664bda3): at the smallest window
    // the "To" row stays in sight, and a refusal, the text and Send are
    // fitted round it (`fitPinned`). The Rendered / Raw switch shares the
    // label's line, so it must add no height there: a second line pushed the
    // row down and showed less of it.
    it("at 420x280, with a long send error, the Rendered / Raw switch adds no height to the pinned box", async () => {
      const form = '[data-testid="kanban-comment-form"]';
      const was = await wd.size();
      try {
        await wd.setSize(420, 280);
        const title = `Made in the real app ${stamp}`;
        const opener = await wd.until("the card on the board", () =>
          wd
            .run<boolean>(
              `const b = [...document.querySelectorAll("[data-board-card-id]")]
                 .find((x) => (x.textContent ?? "").includes(arguments[0]));
               b?.scrollIntoView({ block: "center" });
               b?.setAttribute("data-realapp-fit", "");
               return b !== undefined;`,
              title,
            )
            .then((found) => (found ? wd.find("[data-realapp-fit]") : null)),
        );
        await wd.click(opener);
        const fold = await wd.until("the box's fold", () =>
          wd.find(`${form} [data-testid="composer-fold"]`),
        );
        if (
          (await wd.run<string | null>(
            `return document.querySelector(arguments[0] + ' [data-testid="composer-fold"]')?.getAttribute("aria-expanded") ?? null;`,
            form,
          )) === "false"
        )
          await wd.click(fold);
        // Names no one here is called: the desktop refuses it, at length,
        // and keeps the text.
        const names = [
          "alpha-reviewer",
          "bravo-builder",
          "charlie-planner",
          "delta-tester",
          "echo-auditor",
          "foxtrot-checker",
          "golf-designer",
          "hotel-writer",
          "india-researcher",
          "juliet-verifier",
        ];
        await wd.type(
          await wd.until("the comment box", () => wd.find(`${form} textarea`)),
          `Ping ${names.map((n) => `@${n}`).join(" ")} please.`,
        );
        await wd.click(await button("Send comment", form));
        await wd.until("the send error", () =>
          wd.find(`${form} [data-composer-alerts] [role="alert"]`),
        );

        // The pinned area laid out with the switch, then without it, as the
        // box was before it had one. Offsets are from the area's content
        // top, so how far it is scrolled does not count.
        const fit = await wd.runAsync<{
          shown: Record<string, number>;
          gone: Record<string, number>;
          toSeen: number;
          toHeight: number;
          inLine: boolean;
          names: string[];
        }>(
          `const done = arguments[arguments.length - 1];
           const form = document.querySelector(arguments[0]);
           const area = form.closest("[data-card-dock]");
           const head = form.querySelector("[data-composer-head]");
           const to = form.querySelector("[data-composer-to]");
           const sw = head.querySelector("fieldset[data-markdown-view]");
           const at = (el) => el.getBoundingClientRect().top - area.getBoundingClientRect().top + area.scrollTop;
           const measure = () => ({
             head: head.getBoundingClientRect().height,
             to: at(to),
             form: form.getBoundingClientRect().height,
             content: area.scrollHeight,
           });
           const a = area.getBoundingClientRect();
           const t = to.getBoundingClientRect();
           const h = head.getBoundingClientRect();
           const inLine = sw !== null && [...sw.querySelectorAll("button")].every((b) => {
             const r = b.getBoundingClientRect();
             return r.top >= h.top && r.bottom <= h.bottom;
           });
           const names = sw === null ? [] : [...sw.querySelectorAll("button")].map((b) => b.getAttribute("aria-label") ?? (b.textContent ?? "").trim());
           const result = {
             shown: measure(),
             toSeen: Math.max(0, Math.min(t.bottom, a.bottom) - Math.max(t.top, a.top)),
             toHeight: t.height,
             inLine,
             names,
           };
           if (sw === null) { done({ ...result, gone: result.shown }); return; }
           sw.style.display = "none";
           requestAnimationFrame(() => requestAnimationFrame(() => {
             const gone = measure();
             sw.style.display = "";
             done({ ...result, gone });
           }));`,
          form,
        );
        await shot("compose-8-fit-420x280");
        expect(fit.names).toEqual(["Rendered", "Raw"]);
        expect(fit.inLine, "the switch sits inside the label's line").toBe(
          true,
        );
        expect(fit.shown, "the switch adds no height").toEqual(fit.gone);
        // The row wholly in sight, held as it was before the switch.
        expect(fit.toHeight).toBeGreaterThan(0);
        expect(fit.toSeen).toBe(fit.toHeight);
        expect(await axe(form)).toEqual([]);

        await wd.clear(
          await wd.until("the comment box", () => wd.find(`${form} textarea`)),
        );
        await press(
          "Dismiss this error",
          `${form} button[aria-label="Dismiss this error"]`,
        );
      } finally {
        await wd.setSize(was.width, was.height);
      }
      await press("Back", '[data-testid="kanban-card-back"]');
    }, 120_000);
  },
);
