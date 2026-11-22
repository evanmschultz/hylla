import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import path from "node:path";
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { quit } from "./quit-flush";
import { WebDriver } from "./webdriver";

const phase = process.env.HYLLA_REALAPP_EDITOR_RECOVERY;
const file = process.env.HYLLA_REALAPP_EDITOR_RECOVERY_FILE;
const base = process.env.HYLLA_REALAPP_WEBDRIVER;
const home = process.env.HYLLA_REALAPP_HOME;
const editor = '[data-font-surface="editor"] .cm-content';
const older = "Older unsaved recovery words";
const newer = "Newer words typed over the old offer";
const disk = "Changed on disk";

describe.skipIf(
  !file || !base || !home || !["before", "middle"].includes(phase ?? ""),
)("editor recovery before a cold read", () => {
  let wd: WebDriver;
  beforeAll(async () => {
    wd = await WebDriver.open(base!);
  }, 60_000);
  afterAll(async () => {
    await wd?.close().catch(() => {});
  });

  it("keeps real typing through the normal quit lifecycle", async () => {
    if (phase === "before") {
      const root = path.join(home!, "editor-recovery");
      mkdirSync(root);
      const target = path.join(root, "recovery.txt");
      writeFileSync(target, "Original disk text");
      expect(
        await wd.invoke("hylla_app_store_set", {
          store: "settings",
          key: "editorAutoSaveMode",
          value: "off",
        }),
      ).toHaveProperty("ok");
      expect(
        await wd.invoke("plugin:event|emit", {
          event: "hylla://prefs-changed",
          payload: { key: "editorAutoSaveMode", value: "off" },
        }),
      ).toHaveProperty("ok");
      for (const p of [root, target]) {
        await wd.click(
          await wd.until(
            "the fixture in the explorer",
            () => wd.find(`[role="tree"] [data-fs-path="${p}"]`),
            30_000,
          ),
        );
      }
      await wd.until("original disk text loaded before editing", async () =>
        (await wd.run<string>(
          "return document.querySelector(arguments[0])?.textContent;",
          editor,
        )) === "Original disk text"
          ? true
          : null,
      );
      await replace(older);
      // The public file operation changes the disk base, not recovery data.
      // The editor remains dirty, so the normal quit keeps its original base.
      expect(
        await wd.invoke("fs_write_file", {
          path: target,
          workspace: { kind: "local" },
          content: disk,
          source: "editor",
          requireExisting: true,
          expectedVersion: null,
        }),
      ).toHaveProperty("ok");
      expect(readFileSync(target, "utf8")).toBe(disk);
      writeFileSync(file!, JSON.stringify({ target, older, newer, disk }));
    } else {
      const made = JSON.parse(readFileSync(file!, "utf8")) as {
        target: string;
      };
      expect(readFileSync(made.target, "utf8")).toBe(disk);
      await wd.until(
        "changed disk base loaded without automatic recovery",
        async () =>
          (await wd.run<string>(
            "return document.querySelector(arguments[0])?.textContent;",
            editor,
          )) === disk
            ? true
            : null,
      );
      await wd.until("the older recovery offer on a changed file", async () =>
        (await wd.run<boolean>(`return [...document.querySelectorAll('[role="alert"]')]
            .some(e => e.textContent.includes('Unsaved edits from'));`))
          ? true
          : null,
      );
      await replace(newer);
      await wd.until("the offer still visible after typing", async () =>
        (await wd.run<boolean>(
          `return document.body.textContent.includes('You typed here since.');`,
        ))
          ? true
          : null,
      );
    }
    await quit(wd);
  }, 120_000);

  async function replace(text: string): Promise<void> {
    await wd.click(await wd.until("the file editor", () => wd.find(editor)));
    const previous = await wd.run<string>(
      "return document.querySelector(arguments[0]).textContent;",
      editor,
    );
    const report = path.join(
      path.dirname(file!),
      "editor-recovery-before-native.json",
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
    await wd.until("the editor empty before typing", async () => {
      expect(
        await wd.run<string>(
          "return document.querySelector(arguments[0])?.textContent;",
          editor,
        ),
      ).toBe("");
      return true;
    });
    await wd.type(await wd.until("the editor", () => wd.find(editor)), text);
    try {
      await wd.until("the exact edited text", async () =>
        (await wd.run<string>(
          "return document.querySelector(arguments[0])?.textContent;",
          editor,
        )) === text
          ? true
          : null,
      );
    } catch (error) {
      const actual = await wd
        .run(
          `const e = document.querySelector(arguments[0]);
          const focus = document.activeElement;
          const selection = window.getSelection();
          return { text: e?.textContent, focus: { tag: focus?.tagName, id: focus?.id,
            classes: focus?.className, inEditor: !!e && (focus === e || e.contains(focus)) },
            selection: selection && { text: selection.toString(), anchorOffset: selection.anchorOffset,
              focusOffset: selection.focusOffset, collapsed: selection.isCollapsed,
              anchorInEditor: !!e && e.contains(selection.anchorNode),
              focusInEditor: !!e && e.contains(selection.focusNode) } };`,
          editor,
        )
        .catch((diagnosticError: unknown) => ({
          diagnosticError: String(diagnosticError),
        }));
      if (error instanceof Error) {
        error.message += `; expected=${JSON.stringify(text)}; editor=${JSON.stringify(actual)}`;
      }
      throw error;
    }
  }
});
