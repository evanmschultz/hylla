import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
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
      // A repository's root, so new files have a declared place to go.
      mkdirSync(path.join(project, ".git"), { recursive: true });
      // The board, where it lives: the Hylla sidebar's Board tab.
      if (!(await wd.find("[data-board-page]"))) {
        const rail = await wd.find('button[aria-label="Show Hylla"]');
        if (rail) await wd.click(rail);
        await wd.click(await button("Board"));
        await wd.until("the board", () => wd.find("[data-board-page]"));
      }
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
    });

    it("comments on the card with a file, and the comment carries it", async () => {
      const form = '[data-testid="kanban-comment-form"]';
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
      await press("Back to board", '[data-testid="kanban-card-back"]');
    });
  },
);
