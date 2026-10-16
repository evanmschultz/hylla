import { randomUUID } from "node:crypto";
import { mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import path from "node:path";
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { WebDriver } from "./webdriver";

/**
 * AN UPDATE NEVER DROPS AN UNSAVED FILE, ON THE REAL DESKTOP APP (DL-645
 * item 2). A file is opened and changed; an update asks to quit the app. The
 * app says who asked and waits, without covering the file, so the person can
 * save it; "Not now" calls the update off with the change still there; saved,
 * the update goes on and says so, naming who asked.
 *
 * The update's request is raised from the page as the app raises it
 * (`hylla:updating`), so nothing here quits the app: no install tool waits.
 *
 * Opt-in, as every test that opens a window is (`real_app_update_keeps_shells`
 * runs it on an app of its own). Without the app it reports SKIP.
 *
 *   HYLLA_REALAPP_WEBDRIVER  the app's WebDriver, http://127.0.0.1:<port>
 *   HYLLA_REALAPP_HOME       the app's HOME, which its file list opens on
 *   HYLLA_REALAPP_SHOTS      where screenshots go (optional; read them)
 */

const WEBDRIVER = process.env.HYLLA_REALAPP_WEBDRIVER;
const HOME = process.env.HYLLA_REALAPP_HOME;
const SHOTS = process.env.HYLLA_REALAPP_SHOTS;
const declared = WEBDRIVER !== undefined && HOME !== undefined;

const ASKED_BY = "update waits test";

describe.skipIf(!declared)("an update with a file unsaved", () => {
  let wd: WebDriver;
  let root = "";
  let file = "";
  let report = "";

  async function shot(name: string): Promise<void> {
    if (!SHOTS) return;
    mkdirSync(SHOTS, { recursive: true });
    writeFileSync(path.join(SHOTS, `${name}.png`), await wd.screenshot());
  }

  beforeAll(async () => {
    root = path.join(HOME as string, `update-${randomUUID().slice(0, 8)}`);
    mkdirSync(root, { recursive: true });
    file = path.join(root, "notes.txt");
    writeFileSync(file, "first line\n");
    report = path.join(root, "native-input.json");
    wd = await WebDriver.open(WEBDRIVER as string);
    await wd.until("the IPC bridge in the page", async () =>
      (await wd.run<boolean>(
        "return typeof window.__TAURI_INTERNALS__?.invoke === 'function'",
      ))
        ? true
        : null,
    );
  }, 60_000);

  afterAll(async () => {
    await wd?.close();
    if (root) rmSync(root, { recursive: true, force: true });
  });

  const raise = async () => {
    const raised = await wd.invoke("plugin:event|emit", {
      event: "hylla:updating",
      payload: ASKED_BY,
    });
    expect(raised).toEqual({ ok: null });
  };

  /** The waiting panel's words, or null while it is not shown. */
  const waiting = () =>
    wd.run<{ title: string; lines: string[]; covers: boolean } | null>(
      `const panel = document.querySelector('[data-testid="update-waiting"]');
       if (!panel) return null;
       const editor = document.querySelector(".cm-content");
       const box = editor?.getBoundingClientRect();
       const top = box && document.elementFromPoint(box.left + 10, box.top + 10);
       return {
         title: panel.querySelector("h2")?.textContent ?? "",
         lines: [...panel.querySelectorAll('[role="status"] p')].map((p) => p.textContent ?? ""),
         covers: !!top && !editor.contains(top),
       };`,
    );

  /** axe-core, run inside the real WKWebView on `selector`. */
  async function axe(selector: string): Promise<unknown[]> {
    const require = createRequire(import.meta.url);
    const source = readFileSync(require.resolve("axe-core/axe.min.js"), "utf8");
    await wd.run(`${source}; return true;`);
    return wd.runAsync<unknown[]>(
      `const done = arguments[arguments.length - 1];
       window.axe.run(document.querySelector(arguments[0]), arguments[1])
         .then((r) => done(r.violations.map((v) => ({ id: v.id, nodes: v.nodes.map((n) => n.html) }))))
         .catch((e) => done([{ id: "axe failed", nodes: [String(e)] }]));`,
      selector,
      {
        runOnly: {
          type: "tag",
          values: ["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"],
        },
      },
    );
  }

  it("waits while the file is unsaved, lets the person say not now, and goes on once it is saved", async () => {
    const TREE_ROW = (p: string) => `[role="tree"] [data-fs-path="${p}"]`;
    await wd.click(
      await wd.until(
        "this run's folder in the file list",
        () => wd.find(TREE_ROW(root)),
        30_000,
      ),
    );
    await wd.click(await wd.until("the file", () => wd.find(TREE_ROW(file))));
    const editor = await wd.until(
      "the file in the editor",
      async () =>
        (await wd.run<boolean>(
          `return [...document.querySelectorAll(".cm-content")].some((c) => c.textContent.includes("first line"));`,
        ))
          ? wd.find(".cm-content")
          : null,
      30_000,
    );
    await wd.type(editor, "edited ");
    await wd.until("the change in the editor", async () =>
      (await wd.run<boolean>(
        `return [...document.querySelectorAll(".cm-content")].some((c) => c.textContent.includes("edited"));`,
      ))
        ? true
        : null,
    );

    await raise();
    // Either answer the page can give, so a page that went straight on is
    // told apart from one that showed nothing.
    const shown = await wd.until(
      "the page to answer the update",
      () =>
        wd.run<string | null>(
          `if (document.querySelector('[data-testid="update-waiting"]')) return "waiting";
           if (document.querySelector('[data-testid="updating-notice"]')) return "went on, as if nothing were unsaved";
           return null;`,
        ),
      20_000,
    );
    expect(shown).toBe("waiting");
    const held = await waiting();
    expect(held).toEqual({
      title: "Hylla wants to update",
      lines: [
        `Asked by ${ASKED_BY}.`,
        "1 file has unsaved changes.",
        "Save them, and the update goes on.",
        "Your terminals keep running.",
      ],
      covers: false,
    });
    expect(await axe('[data-testid="update-waiting"]')).toEqual([]);
    await shot("update-waits-1-unsaved");

    // Not now: the update is off, and the change is still there to save.
    const notNow = await wd.until("Not now", async () =>
      (await wd.run<boolean>(
        `const b = [...document.querySelectorAll('[data-testid="update-waiting"] button')]
           .find((b) => b.textContent === "Not now");
         b?.setAttribute("data-realapp-not-now", "");
         return !!b;`,
      ))
        ? wd.find("[data-realapp-not-now]")
        : null,
    );
    await wd.click(notNow);
    await wd.until("the panel to go", async () =>
      (await waiting()) === null ? true : null,
    );
    // The change is still there. Pressing "Not now" moves the focus out of
    // the editor, which the shipped auto save ("onFocusChange") may save on:
    // either way nothing is lost.
    const kept = await wd.run<boolean>(
      `return [...document.querySelectorAll(".cm-content")].some((c) => c.textContent.includes("edited"));`,
    );
    expect(kept).toBe(true);
    expect(["first line\n", "edited first line\n"]).toContain(
      readFileSync(file, "utf8"),
    );

    // Changed again and asked again, then saved: the update goes on, naming
    // who asked. A save the focus moving makes first goes on the same way.
    await wd.type(editor, "again ");
    await wd.until("the second change in the editor", async () =>
      (await wd.run<boolean>(
        `return [...document.querySelectorAll(".cm-content")].some((c) => c.textContent.includes("again"));`,
      ))
        ? true
        : null,
    );
    await raise();
    const second = await wd.until(
      "the page to answer the update again",
      () =>
        wd.run<string | null>(
          `if (document.querySelector('[data-testid="update-waiting"]')) return "waiting";
           if (document.querySelector('[data-testid="updating-notice"]')) return "updating";
           return null;`,
        ),
      20_000,
    );
    if (second === "waiting") {
      await wd.nativeInput(report, {
        kind: "command_key",
        chars: "s",
        key_code: 1,
      });
    }
    const updating = await wd.until(
      "the update to go on once saved",
      () =>
        wd.run<string | null>(
          `const n = document.querySelector('[data-testid="updating-notice"] [role="status"]');
           return n ? n.textContent : null;`,
        ),
      20_000,
    );
    expect(updating).toBe(
      `Updating Hylla…Asked by ${ASKED_BY}.Your terminals keep running.Hylla opens again when the update is in.`,
    );
    expect(readFileSync(file, "utf8")).toContain("again");
    await shot("update-waits-2-saved-updating");
  }, 120_000);
});
