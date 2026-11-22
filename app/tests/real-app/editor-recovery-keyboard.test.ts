import { readFileSync } from "node:fs";
import path from "node:path";
import { expect, it } from "vitest";
import { quit } from "./quit-flush";
import { WebDriver } from "./webdriver";

// Not selected by the persistence harness: native runs reject skipped inner specs.
// To re-enable, register this separately with the same before/middle fixture launches,
// then run it at keep-empty instead of the pointer-driven persistence spec.
// turn back on and fix once the feature is built; card 65d20ee0-9dce-45c5-9e52-e16d75a89f12
it.skip("reaches the exact kept copy by keyboard without changing empty editor text", async () => {
  const file = process.env.HYLLA_REALAPP_EDITOR_RECOVERY_FILE;
  const base = process.env.HYLLA_REALAPP_WEBDRIVER;
  expect(process.env.HYLLA_REALAPP_EDITOR_RECOVERY).toBe("keep-empty");
  expect(file).toBeTruthy();
  expect(base).toBeTruthy();
  const made = JSON.parse(readFileSync(file!, "utf8")) as {
    target: string;
    older: string;
    newer: string;
    disk: string;
  };
  const wd = await WebDriver.open(base!);
  const editor = '[data-font-surface="editor"] .cm-content';
  const text = () =>
    wd.run<string>(
      "return document.querySelector(arguments[0])?.textContent;",
      editor,
    );
  const report = path.join(
    path.dirname(file!),
    "editor-recovery-keyboard-native.json",
  );
  const key = (chars: string, key_code: number) =>
    wd.nativeInput(report, {
      kind: "key",
      chars,
      key_code,
      window: "main",
    });
  try {
    await wd.until("newer typing restored", async () =>
      (await text()) === made.newer ? true : null,
    );
    expect(readFileSync(made.target, "utf8")).toBe(made.disk);
    const content = await wd.run<Record<string, string>>(
      `
      const matches = document.querySelectorAll(arguments[0]);
      if (matches.length !== 1) throw new Error('Expected one editor');
      const e = matches[0];
      e.scrollIntoView({ block: 'center', inline: 'center' });
      const r = e.getBoundingClientRect();
      const style = getComputedStyle(e);
      const hit = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2);
      if (!e.isConnected || e.matches(':disabled, [aria-disabled="true"]')
        || e.closest('[inert]') || style.visibility !== 'visible'
        || style.display === 'none' || Number(style.opacity) === 0
        || r.width <= 0 || r.height <= 0 || !(hit === e || e.contains(hit))) {
        throw new Error('Editor must be enabled, visible and unobstructed');
      }
      return e;`,
      editor,
    );
    await wd.nativeClick(
      report,
      content["element-6066-11e4-a52e-4f735466cecf"],
    );
    await wd.nativeInput(report, {
      kind: "command_key",
      chars: "a",
      key_code: 0x00,
    });
    expect(
      await wd.run<string>("return window.getSelection().toString();"),
    ).toBe(made.newer);
    await key("\u007f", 0x33);
    await wd.until("exactly empty editor", async () =>
      (await text()) === "" ? true : null,
    );

    let reached = false;
    for (let step = 0; step < 100; step += 1) {
      const leavingEditor = await wd.run<boolean>(
        "return !!document.activeElement?.closest('.cm-content');",
      );
      // CodeMirror's native Escape then Tab should leave without indenting.
      if (leavingEditor) await key("\u001b", 0x35);
      await key("\t", 0x30);
      expect(
        await text(),
        "keyboard traversal must not indent the empty editor",
      ).toBe("");
      const focused = await wd.run<{
        summary: boolean;
        restore: boolean;
        open: boolean;
      }>(
        `
        const e = document.activeElement;
        const details = e?.closest('details');
        const matches = details?.querySelector('pre')?.textContent === arguments[0];
        return {
          summary: matches && e?.matches('summary'),
          restore: matches && e?.matches('button') && !e.disabled
            && e.textContent.trim() === 'Restore kept copy',
          open: details?.open ?? false,
        };`,
        made.older,
      );
      if (focused.summary && !focused.open) await key("\r", 0x24);
      if (focused.restore) {
        reached = true;
        break;
      }
    }
    expect(reached, "keyboard must reach Restore kept copy").toBe(true);
    expect(await text()).toBe("");
    await key("\r", 0x24);
    await wd.until("older copy restored by keyboard", async () =>
      (await text()) === made.older ? true : null,
    );
    await wd.until("empty copy retained", async () =>
      (await wd.run<boolean>(`
      return [...document.querySelectorAll('details')].some(e =>
        e.querySelector('pre')?.textContent === '' && e.textContent.includes('Empty copy (no text).'));`))
        ? true
        : null,
    );
    expect(readFileSync(made.target, "utf8")).toBe(made.disk);
    await quit(wd);
  } finally {
    await wd.close();
  }
}, 120_000);
