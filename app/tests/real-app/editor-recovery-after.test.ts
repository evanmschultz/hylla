import { randomUUID } from "node:crypto";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import path from "node:path";
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { quit } from "./quit-flush";
import { WebDriver } from "./webdriver";

const phase = process.env.HYLLA_REALAPP_EDITOR_RECOVERY;
const file = process.env.HYLLA_REALAPP_EDITOR_RECOVERY_FILE;
const base = process.env.HYLLA_REALAPP_WEBDRIVER;
const shots = process.env.HYLLA_REALAPP_SHOTS;
const editor = '[data-font-surface="editor"] .cm-content';
const elementKey = "element-6066-11e4-a52e-4f735466cecf";

describe.skipIf(
  !["keep-empty", "after"].includes(phase ?? "") || !file || !base,
)("editor recovery after a process relaunch", () => {
  let wd: WebDriver;
  beforeAll(async () => {
    wd = await WebDriver.open(base!);
  }, 60_000);
  afterAll(async () => {
    await wd?.close().catch(() => {});
  });

  it("keeps both versions and an empty copy across normal app exits", async () => {
    const made = JSON.parse(readFileSync(file!, "utf8")) as {
      target: string;
      older: string;
      newer: string;
      disk: string;
    };
    const text = () =>
      wd.run<string>(
        "return document.querySelector(arguments[0])?.textContent;",
        editor,
      );
    const kept = (copy: string) =>
      wd.run<boolean>(
        `return [...document.querySelectorAll('details pre')]
          .some(e => e.textContent === arguments[0]);`,
        copy,
      );
    try {
      expect(readFileSync(made.target, "utf8")).toBe(made.disk);
      if (phase === "keep-empty") {
        await wd.until(
          "newer typing restored after the process ended",
          async () => ((await text()) === made.newer ? true : null),
        );
        await wd.until("older text reachable in kept copies", async () =>
          (await kept(made.older)) ? true : null,
        );
        await restore(made.older);
        await wd.until(
          "older words restored before the empty edit",
          async () => ((await text()) === made.older ? true : null),
        );
        await wd.until(
          "newer words preserved before deleting current text",
          async () => ((await kept(made.newer)) ? true : null),
        );

        // A real selection and delete, not a synthetic recovery record.
        expect(
          await wd.run<number>(
            "return document.querySelectorAll(arguments[0]).length;",
            editor,
          ),
          "expected one editor",
        ).toBe(1);
        const content = await wd.until("the editor element", () =>
          wd.find(editor),
        );
        await nativeClick(content);
        const previous = await text();
        const report = path.join(
          path.dirname(file!),
          "editor-recovery-after-native.json",
        );
        await wd.nativeInput(report, {
          kind: "command_key",
          chars: "a",
          key_code: 0x00,
        });
        await wd.until("all preexisting editor text selected", async () => {
          expect(
            await wd.run<string>("return window.getSelection().toString();"),
          ).toBe(previous);
          return true;
        });
        await wd.nativeInput(report, {
          kind: "key",
          chars: "\u007f",
          key_code: 0x33,
          window: "main",
        });
        await wd.until("intentionally empty editor", async () =>
          (await text()) === "" ? true : null,
        );
        await restore(made.older, async () => {
          expect(
            await text(),
            "editor must be exactly empty immediately before Restore",
          ).toBe("");
        });
        await wd.until("older words restored", async () =>
          (await text()) === made.older ? true : null,
        );
        await emptyCopy();
        expect(readFileSync(made.target, "utf8")).toBe(made.disk);
        await quit(wd);
        return;
      }

      await wd.until(
        "older words restored after another process exit",
        async () => ((await text()) === made.older ? true : null),
      );
      await wd.until(
        "newer words still reachable after another process exit",
        async () => ((await kept(made.newer)) ? true : null),
      );
      await emptyCopy();
      await restore("");
      await wd.until("the empty kept copy restored", async () =>
        (await text()) === "" ? true : null,
      );
      for (const copy of [made.older, made.newer]) {
        await wd.until("nonempty words remain in kept copies", async () =>
          (await kept(copy)) ? true : null,
        );
      }
      expect(readFileSync(made.target, "utf8")).toBe(made.disk);
      if (process.env.HYLLA_REALAPP_VISUAL_ACCEPTANCE === "1") {
        if (!shots)
          throw new Error(
            "HYLLA_REALAPP_SHOTS is required for visual acceptance",
          );
        const capture = path.resolve(shots);
        mkdirSync(capture, { recursive: true });
        const screenshot = path.join(
          capture,
          `editor-recovery-final-${randomUUID()}.png`,
        );
        writeFileSync(screenshot, await wd.screenshot());
        console.log(screenshot);
      }
    } catch (cause) {
      const state = await wd
        .run(
          `return {
          editor: document.querySelector(arguments[0])?.textContent,
          copies: [...document.querySelectorAll('details pre')].map(e => e.textContent),
          activeTag: document.activeElement?.tagName,
        };`,
          editor,
        )
        .catch((error) => ({ diagnosticError: String(error) }));
      let screenshotError: string | undefined;
      try {
        const capture = shots ?? path.join(path.dirname(file!), "pictures");
        mkdirSync(capture, { recursive: true });
        writeFileSync(
          path.join(
            capture,
            `editor-recovery-${phase}-failure-${randomUUID()}.png`,
          ),
          await wd.screenshot(),
        );
      } catch (error) {
        screenshotError = String(error);
      }
      throw new Error(
        `Recovery persistence failed: ${JSON.stringify({ state, screenshotError })}`,
        { cause },
      );
    }
  }, 120_000);

  async function emptyCopy(): Promise<void> {
    await wd.until("empty typing preserved as a named copy", async () =>
      (await wd.run<boolean>(`return [...document.querySelectorAll('details')]
          .some(e => e.querySelector('pre')?.textContent === '' && e.textContent.includes('Empty copy (no text).'));`))
        ? true
        : null,
    );
  }

  async function nativeClick(
    element: string,
    beforeClick?: () => Promise<void>,
  ): Promise<void> {
    const ready = await wd.run<boolean>(
      `
        const e = arguments[0];
        e.scrollIntoView({ block: 'center', inline: 'center' });
        const r = e.getBoundingClientRect();
        const style = getComputedStyle(e);
        const hit = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2);
        return e.isConnected && !e.matches(':disabled, [aria-disabled="true"]')
          && !e.closest('[inert]') && style.visibility === 'visible'
          && style.display !== 'none' && Number(style.opacity) > 0
          && r.width > 0 && r.height > 0 && (hit === e || e.contains(hit));`,
      { [elementKey]: element },
    );
    expect(
      ready,
      "native pointer target must be enabled, visible and unobstructed",
    ).toBe(true);
    await beforeClick?.();
    await wd.nativeClick(
      path.join(path.dirname(file!), "editor-recovery-after-native.json"),
      element,
    );
  }

  async function restore(
    copy: string,
    beforeClick?: () => Promise<void>,
  ): Promise<void> {
    // Exact copy identity selects the target; AppKit delivers the pointer press and release.
    const marker = randomUUID();
    const selector = `[data-realapp-recovery-target="${marker}"]`;
    try {
      const open = await wd.run<boolean>(
        `
          const matches = [...document.querySelectorAll('details')]
            .filter(e => e.querySelector('pre')?.textContent === arguments[0]);
          if (matches.length !== 1) throw new Error('Expected one exact kept copy, got ' + matches.length);
          const summaries = matches[0].querySelectorAll(':scope > summary');
          if (summaries.length !== 1) throw new Error('Expected one kept-copy summary');
          summaries[0].setAttribute('data-realapp-recovery-target', arguments[1]);
          return matches[0].open;`,
        copy,
        marker,
      );
      if (!open) {
        const summary = await wd.until("the exact kept-copy summary", () =>
          wd.find(selector),
        );
        await nativeClick(summary);
      }
      const button = await wd.until(
        "Restore for the exact kept copy",
        async () => {
          const found = await wd.run<boolean>(
            `
            document.querySelectorAll(arguments[2]).forEach(e => e.removeAttribute('data-realapp-recovery-target'));
            const copies = [...document.querySelectorAll('details')]
              .filter(e => e.querySelector('pre')?.textContent === arguments[0]);
            if (copies.length !== 1) throw new Error('Expected one exact kept copy, got ' + copies.length);
            if (!copies[0].open) return false;
            const matches = [...copies[0].querySelectorAll('button')]
              .filter(e => e.textContent.trim() === 'Restore kept copy');
            if (matches.length > 1) throw new Error('Ambiguous Restore kept copy');
            if (matches.length === 0) return false;
            matches[0].setAttribute('data-realapp-recovery-target', arguments[1]);
            return true;`,
            copy,
            marker,
            selector,
          );
          return found ? wd.find(selector) : null;
        },
      );
      await nativeClick(button, beforeClick);
    } finally {
      await wd.run(
        `document.querySelectorAll(arguments[0])
          .forEach(e => e.removeAttribute('data-realapp-recovery-target'));`,
        selector,
      );
    }
  }
});
