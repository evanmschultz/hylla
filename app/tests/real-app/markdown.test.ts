import { randomUUID } from "node:crypto";
import { mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import path from "node:path";
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { WebDriver } from "./webdriver";

/**
 * A MARKDOWN FILE ON THE REAL DESKTOP APP: opened from the file list, shown
 * rendered by the app's one Markdown renderer (the one card text uses,
 * DL-464), switched to its raw text and back by the view switch over the
 * pane.
 *
 * Opt-in, as every test that opens a window is: it needs a desktop built with
 * the `wdio` feature and running in the background with its HOME set to a
 * folder this test may write in (`lanes.py app <job> --wdio --env HOME=<dir>`).
 * Without that it reports SKIP. Run it between `lanes.py focus-check <job>`
 * calls: a test build never comes to the front.
 *
 *   HYLLA_REALAPP_WEBDRIVER  the app's WebDriver, http://127.0.0.1:<port>
 *   HYLLA_REALAPP_HOME       the app's HOME, which its file list opens on
 *   HYLLA_REALAPP_SHOTS      where screenshots go (optional; read them)
 */

const WEBDRIVER = process.env.HYLLA_REALAPP_WEBDRIVER;
const HOME = process.env.HYLLA_REALAPP_HOME;
const SHOTS = process.env.HYLLA_REALAPP_SHOTS;
const declared = WEBDRIVER !== undefined && HOME !== undefined;

const DOC = [
  "# Release notes",
  "The strip needs **padding** on a phone.",
  "## Steps",
  "- one column at a time",
  "- `snap-x` stays",
  "```ts",
  "const pad = 16;",
  "```",
  "The end.",
].join("\n\n");

/** The pane on screen: every stacked pane but the shown one is aria-hidden. */
const SHOWN = `[aria-hidden="false"]`;

describe.skipIf(!declared)("a Markdown file on the real desktop app", () => {
  let wd: WebDriver;
  let root = "";
  let file = "";

  async function shot(name: string): Promise<void> {
    if (!SHOTS) return;
    mkdirSync(SHOTS, { recursive: true });
    writeFileSync(path.join(SHOTS, `${name}.png`), await wd.screenshot());
  }

  beforeAll(async () => {
    root = path.join(HOME as string, `markdown-${randomUUID().slice(0, 8)}`);
    mkdirSync(root, { recursive: true });
    file = path.join(root, "NOTES.md");
    writeFileSync(file, DOC);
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

  /** The view switch on the shown pane: its legend and which choice is on. */
  const shownSwitch = () =>
    wd.run<{ legend: string; pressed: string[] } | null>(
      `const f = [...document.querySelectorAll("fieldset[data-markdown-view]")]
         .find((f) => f.closest('[aria-hidden]')?.getAttribute("aria-hidden") === "false");
       if (!f) return null;
       f.querySelectorAll("button").forEach((b, i) => b.setAttribute("data-realapp-choice", String(i)));
       return {
         legend: f.querySelector("legend")?.textContent ?? "",
         pressed: [...f.querySelectorAll('button[aria-pressed="true"]')].map((b) => b.textContent ?? ""),
       };`,
    );

  const choice = (name: "Rendered" | "Raw") =>
    wd.until(`the ${name} choice`, async () => {
      if ((await shownSwitch()) === null) return null;
      return wd.find(
        `${SHOWN} fieldset[data-markdown-view] [data-realapp-choice="${name === "Rendered" ? 0 : 1}"]`,
      );
    });

  /** axe-core, run inside the real WKWebView on `selector`. */
  async function axe(selector: string, rules: object): Promise<unknown[]> {
    const require = createRequire(import.meta.url);
    const source = readFileSync(require.resolve("axe-core/axe.min.js"), "utf8");
    await wd.run(`${source}; return true;`);
    return wd.runAsync<unknown[]>(
      `const done = arguments[arguments.length - 1];
       window.axe.run(document.querySelector(arguments[0]), arguments[1])
         .then((r) => done(r.violations.map((v) => ({ id: v.id, nodes: v.nodes.map((n) => n.html) }))))
         .catch((e) => done([{ id: "axe failed", nodes: [String(e)] }]));`,
      selector,
      rules,
    );
  }

  it("opens rendered, switches to its raw text and back", async () => {
    const TREE_ROW = (p: string) => `[role="tree"] [data-fs-path="${p}"]`;
    const folder = await wd.until(
      "this run's folder in the file list",
      () => wd.find(TREE_ROW(root)),
      30_000,
    );
    await wd.click(folder);
    const row = await wd.until("the Markdown file", () =>
      wd.find(TREE_ROW(file)),
    );
    await wd.click(row);

    // Rendered by the shared renderer: the marks are gone, a document keeps
    // its own top heading, and fenced code goes to the app's highlighter.
    const rendered = await wd.until(
      "the file rendered",
      () =>
        wd.run<{
          headings: string[];
          strong: string | null;
          items: number;
          code: string;
          text: string;
        } | null>(
          `const pane = [...document.querySelectorAll("fieldset[data-markdown-view]")]
             .map((f) => f.parentElement)
             .find((p) => p.closest('[aria-hidden]')?.getAttribute("aria-hidden") === "false");
           if (!pane || !pane.textContent.includes("The end.")) return null;
           pane.setAttribute("data-realapp-preview", "");
           return {
             headings: [...pane.querySelectorAll("h1, h2, h3, h4, h5, h6")].map((h) => h.tagName + " " + h.textContent),
             strong: pane.querySelector('[data-streamdown="strong"]')?.textContent ?? null,
             items: pane.querySelectorAll("li").length,
             code: pane.querySelector("pre")?.textContent ?? "",
             text: pane.innerText,
           };`,
        ),
      30_000,
    );
    expect(rendered.headings).toEqual(["H1 Release notes", "H2 Steps"]);
    expect(rendered.strong).toBe("padding");
    expect(rendered.items).toBe(2);
    expect(rendered.code).toContain("const pad = 16;");
    expect(rendered.text).not.toContain("**");
    expect(rendered.text).not.toContain("# Release");

    expect(await shownSwitch()).toEqual({
      legend: "Show Markdown as",
      pressed: ["Rendered"],
    });
    // The shared switch is a named group, in the real engine too.
    expect(
      await axe("[data-realapp-preview]", {
        runOnly: {
          type: "tag",
          values: ["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"],
        },
      }),
    ).toEqual([]);
    expect(
      await axe("[data-realapp-preview]", {
        runOnly: { type: "rule", values: ["heading-order"] },
      }),
    ).toEqual([]);
    await shot("markdown-file-1-rendered");

    await wd.click(await choice("Raw"));
    const raw = await wd.until("the raw text in the editor", async () => {
      const sw = await shownSwitch();
      if (sw?.pressed[0] !== "Raw") return null;
      const text = await wd.run<string>(
        `const f = [...document.querySelectorAll("fieldset[data-markdown-view]")]
           .find((f) => f.closest('[aria-hidden]')?.getAttribute("aria-hidden") === "false");
         return f?.parentElement?.querySelector(".cm-content")?.textContent ?? "";`,
      );
      return text.includes("# Release notes") ? { sw, text } : null;
    });
    expect(raw.sw).toEqual({ legend: "Show Markdown as", pressed: ["Raw"] });
    expect(raw.text).toContain("**padding**");
    await shot("markdown-file-2-raw");

    await wd.click(await choice("Rendered"));
    await wd.until("rendered again", async () =>
      (await shownSwitch())?.pressed[0] === "Rendered" ? true : null,
    );
    await shot("markdown-file-3-rendered-again");
  }, 120_000);
});
