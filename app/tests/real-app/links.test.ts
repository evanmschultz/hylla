import { execFileSync } from "node:child_process";
import { randomUUID } from "node:crypto";
import { mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import path from "node:path";
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { cliEnv, serveFolder, workWrite, workWrites } from "../e2e/work-writes";
import { withLinksDiagnostic } from "./links-diagnostic";
import { openScratchFile } from "./scratch-file";
import { terminalTypingSurface } from "./terminal-typing";
import { OPEN_PALETTE, WebDriver } from "./webdriver";

/**
 * LINKS IN CARD TEXT ON THE REAL DESKTOP APP, in the production bundle: a
 * card's `[label](./ref/<key>)` is a link that opens what its `links` say,
 * while the same Markdown in a file's preview is only words (DL-650).
 * Streamdown caches its Markdown processor by each plugin's name, and the
 * production build renames functions, so card text, then a file's preview,
 * then card text again must each draw their own way here, not only in the
 * tests run on source.
 *
 * Opt-in, as every test that opens a window is: it needs a desktop built
 * with the `wdio` feature, running in the background on a data dir of its
 * own (`lanes.py app <job> --wdio`, no `--env HOME`). Its file list opens on
 * the lane's test home, so HYLLA_REALAPP_HOME is
 * `<lanetest>/home/workspace`, the folder that list shows. Without these it
 * reports SKIP.
 *
 *   HYLLA_REALAPP_WEBDRIVER  the app's WebDriver, http://127.0.0.1:<port>
 *   HYLLA_REALAPP_DATA_DIR   the app's HYLLA_DATA_DIR, which `hylla serve`
 *                            writes to as the orchestrator
 *   HYLLA_REALAPP_CLI        the `hylla` binary that serves it
 *   HYLLA_REALAPP_HOME       the folder the app's file list opens on: <lanetest>/home/workspace
 *   HYLLA_REALAPP_SHOTS      where screenshots go (optional; read them)
 */

const WEBDRIVER = process.env.HYLLA_REALAPP_WEBDRIVER;
const DATA = process.env.HYLLA_REALAPP_DATA_DIR;
const CLI = process.env.HYLLA_REALAPP_CLI;
const HOME = process.env.HYLLA_REALAPP_HOME;
const SHOTS = process.env.HYLLA_REALAPP_SHOTS;
const declared =
  WEBDRIVER !== undefined &&
  DATA !== undefined &&
  CLI !== undefined &&
  HOME !== undefined;

const ORCH = "realapp-orchestrator";
/** A session the comment tags: it is on the card, by its board identity. */
const REVIEWER = "realapp-reviewer";
/** AppKit's virtual key for Return. */
const KVK_RETURN = 36;
/** AppKit's virtual key for `[`. */
const KVK_LEFT_BRACKET = 33;
/** Where the app writes AppKit's report on a native key. */
const NATIVE_REPORT = path.join(
  tmpdir(),
  `hylla-links-native-${process.pid}.json`,
);
const DETAIL = '[data-testid="kanban-card-detail"]';
const HYLLA_LINK = `${DETAIL} a[data-hylla-ref="card"]`;

/** WebDriver's key for Return. */
const RETURN = "";
/**
 * The picker's list while it still shows an older query's rows; Return there
 * picks nothing, so a step waits it out before pressing.
 */
const SEARCHING = '[data-link-picker] [role="listbox"][aria-busy="true"]';

describe.skipIf(!declared)("links in card text on the real desktop app", () => {
  let wd: WebDriver;
  const stamp = Date.now().toString(36);
  let root = "";
  let file = "";

  async function shot(name: string): Promise<void> {
    if (!SHOTS) return;
    mkdirSync(SHOTS, { recursive: true });
    writeFileSync(path.join(SHOTS, `${name}.png`), await wd.screenshot());
  }

  beforeAll(async () => {
    root = path.join(HOME as string, `links-${randomUUID().slice(0, 8)}`);
    mkdirSync(root, { recursive: true });
    file = path.join(root, "REF.md");
    writeFileSync(file, "See [x](./ref/r1) here.\n\nThe end.");
    // `workWrite` serves the work graph the app reads.
    process.env.HYLLA_WORK_DB = path.join(DATA as string, "work.db");
    process.env.HYLLA_E2E_HYLLA_BIN = CLI;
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

  const shownCard = () =>
    wd.run<string | null>(
      `return document.querySelector(arguments[0])?.dataset.cardId ?? null;`,
      DETAIL,
    );

  /**
   * The board itself on screen, as a person reaches it: from the Hylla
   * sidebar, then Back from any card shown in its place.
   */
  async function showBoard(): Promise<void> {
    if (!(await wd.find("[data-board-page]"))) {
      const tab = await wd.hyllaTab("Board");
      // An unfolded Hylla sidebar shows the view last chosen in it, and its
      // rail says which by aria-pressed; a press on the tab already showing
      // would fold the sidebar again.
      const showing = await wd.run<string | null>(
        `return document.querySelector("[data-realapp-hylla-tab]")?.getAttribute("aria-pressed") ?? null;`,
      );
      if (showing !== "true") await wd.click(tab);
      await wd.until("the board in the page", () =>
        wd.find("[data-board-page]"),
      );
    }
    for (let i = 0; i < 6; i++) {
      const id = await shownCard();
      if (id === null) return;
      await wd.click(
        await wd.until("Back", () =>
          wd.find('[data-testid="kanban-card-back"]'),
        ),
      );
      await wd.until("that card gone back from", async () =>
        (await shownCard()) !== id ? true : null,
      );
    }
    throw new Error("Back never reached the board");
  }

  /**
   * Dismisses a notice an earlier step left, as a person would, so what is
   * shot next shows only its own step.
   */
  async function dismissNotices(): Promise<void> {
    const dismiss = await wd.find('[data-testid="kanban-link-missed"] button');
    if (dismiss === null) return;
    await wd.click(dismiss);
    await wd.until("the notice dismissed", async () =>
      (await wd.find('[data-testid="kanban-link-missed"]')) === null
        ? true
        : null,
    );
  }

  /** Opens a card from the board and unfolds its details. */
  async function openCard(cardId: string): Promise<void> {
    await dismissNotices();
    await showBoard();
    await wd.click(
      await withLinksDiagnostic(wd, { home: HOME as string, cardId }, () =>
        wd.until(
          "the card on the board",
          () => wd.find(`[data-board-card-id="${cardId}"]`),
          30_000,
        ),
      ),
    );
    await wd.until("the card open", async () =>
      (await shownCard()) === cardId ? true : null,
    );
    // The card folds its parts once its thread loads, so a Details read
    // before that may fold again. Card
    // card-detail-fold-flash-before-thread-loads-2026-11-09.
    await wd.until("the card's thread loaded", async () =>
      (await wd.run<boolean>(
        `return document.querySelector(arguments[0])?.getAttribute('data-thread-loaded') === 'true';`,
        DETAIL,
      ))
        ? true
        : null,
    );
    const state = await wd.until("the details arrow", () =>
      wd.run<string | null>(
        `const b = document.querySelector(arguments[0] + ' button[aria-label="Show details"], ' + arguments[0] + ' button[aria-label="Hide details"]');
         if (!b) return null;
         b.setAttribute("data-realapp-unfold", "");
         return b.getAttribute("aria-expanded");`,
        DETAIL,
      ),
    );
    if (state === "false")
      await wd.click(
        await wd.until("the details arrow", () =>
          wd.find("[data-realapp-unfold]"),
        ),
      );
  }

  /** The card link's tag and name, or null while it is not drawn. */
  const cardLink = () =>
    wd.run<{ tag: string; name: string } | null>(
      `const a = document.querySelector(arguments[0]);
       return a ? { tag: a.tagName, name: a.textContent ?? "" } : null;`,
      HYLLA_LINK,
    );

  it("draws a card link, a file's `./ref/` as words, then the card link again, and Return opens it", async () => {
    const targetKey = `realapp-link-target-${stamp}`;
    // One serve session, in order: the target is on the board before the
    // card that links it.
    const [target, source] = workWrites([
      [
        "hylla_card_create",
        {
          card_id: targetKey,
          author: ORCH,
          column: "backlog",
          title: `Real app link target ${stamp}`,
          body: "Where the link goes.",
        },
      ],
      [
        "hylla_card_create",
        {
          card_id: `realapp-link-source-${stamp}`,
          author: ORCH,
          column: "backlog",
          title: `Real app link source ${stamp}`,
          body: "Go to [the target](./ref/c1).",
          links: [{ key: "c1", target: { kind: "card", card_id: targetKey } }],
        },
      ],
    ]) as [{ node_id: string }, { node_id: string }];

    await openCard(source.node_id);
    expect(await wd.until("the card link", cardLink, 30_000)).toEqual({
      tag: "A",
      name: "the target",
    });
    await shot("links-1-card");

    // The same Markdown in a file: the file list opens on HOME.
    const row = (p: string) => `[role="tree"] [data-fs-path="${p}"]`;
    await wd.click(
      await withLinksDiagnostic(
        wd,
        { home: HOME as string, paths: [root, file] },
        () => wd.until("this run's folder", () => wd.find(row(root)), 30_000),
      ),
    );
    await wd.click(
      await withLinksDiagnostic(
        wd,
        { home: HOME as string, paths: [root, file] },
        () => wd.until("the file", () => wd.find(row(file))),
      ),
    );
    const preview = await wd.until(
      "the file rendered",
      () =>
        wd.run<{ words: boolean; pressable: number; refs: number } | null>(
          `const pane = [...document.querySelectorAll("fieldset[data-markdown-view]")]
             .map((f) => f.parentElement)
             .find((p) => p.closest('[aria-hidden]')?.getAttribute("aria-hidden") === "false");
           const text = pane?.querySelector(".select-text");
           if (!text || !text.textContent.includes("The end.")) return null;
           return {
             words: text.textContent.includes("See x here."),
             pressable: text.querySelectorAll("a, button, [role=link], [role=button]").length,
             refs: text.querySelectorAll("[data-hylla-ref]").length,
           };`,
        ),
      30_000,
    );
    expect(preview).toEqual({ words: true, pressable: 0, refs: 0 });
    await shot("links-2-file");

    // Card text again, drawn afresh after the preview.
    await openCard(target.node_id);
    await openCard(source.node_id);
    expect(await wd.until("the card link again", cardLink, 30_000)).toEqual({
      tag: "A",
      name: "the target",
    });

    // Return on the focused link opens the card it names.
    await wd.run(
      "document.querySelector(arguments[0]).focus(); return true;",
      HYLLA_LINK,
    );
    expect(
      await wd.run<boolean>(
        "return document.activeElement?.matches(arguments[0]) ?? false;",
        HYLLA_LINK,
      ),
    ).toBe(true);
    // Through AppKit: WebDriver's own keys are untrusted page events, and only
    // a trusted Return runs a link's own activation.
    await wd.nativeInput(NATIVE_REPORT, {
      kind: "key",
      chars: "\r",
      key_code: KVK_RETURN,
      window: "main",
    });
    await wd.until(
      "the target card open",
      async () => ((await shownCard()) === target.node_id ? true : null),
      30_000,
    );
    await shot("links-3-jumped");
  }, 180_000);

  /** Runs git in `dir` as a person would, with a name of its own. */
  function git(dir: string, ...args: string[]): string {
    return execFileSync(
      "git",
      [
        "-c",
        "user.name=Real App",
        "-c",
        "user.email=realapp@example.com",
        ...args,
      ],
      { cwd: dir, encoding: "utf8" },
    ).trim();
  }

  /** The window's theme, set as a change heard from another window. */
  async function theme(mode: "light" | "dark"): Promise<void> {
    const sent = await wd.invoke("plugin:event|emit", {
      event: "hylla://prefs-changed",
      payload: { key: "theme", value: mode },
    });
    if (!("ok" in sent)) throw new Error(`theme ${mode}: ${sent.err}`);
    await wd.until(`the ${mode} theme`, async () =>
      (await wd.run<boolean>(
        "return document.documentElement.classList.contains(arguments[0]);",
        mode,
      ))
        ? true
        : null,
    );
  }

  /** Axe in the real page, on `selector`, by the rules named. */
  async function axe(selector: string, rules: string[]): Promise<unknown[]> {
    const require = createRequire(import.meta.url);
    const source = readFileSync(require.resolve("axe-core/axe.min.js"), "utf8");
    await wd.run(`${source}; return true;`);
    return wd.runAsync<unknown[]>(
      `const done = arguments[arguments.length - 1];
       window.axe.run(document.querySelector(arguments[0]), { runOnly: { type: "rule", values: arguments[1] } })
         .then((r) => done(r.violations.map((v) => ({ id: v.id, nodes: v.nodes.map((n) => n.html) }))))
         .catch((e) => done([{ id: "axe failed", nodes: [String(e)] }]));`,
      selector,
      rules,
    );
  }

  it("lists every link under each item, marks a name on the card, says a linked file changed: light and dark, wide and narrow", async () => {
    // A project with a committed file the comment links lines of.
    const project = path.join(root, "project");
    mkdirSync(path.join(project, "src"), { recursive: true });
    const source = path.join(project, "src", "attachment.rs");
    const lines = (edit: string) =>
      Array.from({ length: 600 }, (_, i) =>
        i === 539 ? edit : `// line ${i + 1}`,
      ).join("\n");
    writeFileSync(source, lines("pub fn read_verified() {}"));
    git(project, "init", "-q", "-b", "main");
    git(project, "add", "-A");
    git(project, "commit", "-q", "-m", "first");
    // A tag is by board identity, which a session's serve binds as it starts;
    // a session watches the board at the declared pace.
    execFileSync(
      CLI as string,
      ["settings", "set", "board.channel", '{"poll_interval_ms":2000}'],
      { env: cliEnv(), cwd: serveFolder(), timeout: 60_000 },
    );
    execFileSync(CLI as string, ["serve", "--board-channel", REVIEWER], {
      input: `${JSON.stringify({
        jsonrpc: "2.0",
        id: 1,
        method: "initialize",
        params: {
          protocolVersion: "2025-11-25",
          capabilities: {},
          clientInfo: { name: "realapp-links", version: "0.1.0" },
        },
      })}\n`,
      env: cliEnv(),
      cwd: serveFolder(),
      timeout: 60_000,
    });

    const targetKey = `realapp-row-target-${stamp}`;
    // Two serve sessions: the rule's comment id, which serve assigns, is in
    // the links of the second.
    const [, rule] = workWrites([
      [
        "hylla_card_create",
        {
          card_id: targetKey,
          author: ORCH,
          column: "backlog",
          title: "Attachments ride the board",
          body: "The rule every file follows.",
        },
      ],
      [
        "hylla_card_comment",
        {
          card_key: targetKey,
          author: ORCH,
          body: "A linked file is a pointer, never a copy.",
        },
      ],
    ]) as [unknown, { node_id: string }];
    const key = `realapp-row-${stamp}`;
    const [card, comment] = workWrites([
      [
        "hylla_card_create",
        {
          card_id: key,
          author: ORCH,
          column: "backlog",
          title: `Links: the row under each item ${stamp}`,
          body: "Build the row. See [the rule](./ref/c1).",
          // On the card from the start, so the comment may tag them.
          to: [REVIEWER],
          links: [{ key: "c1", target: { kind: "card", card_id: targetKey } }],
        },
      ],
      [
        "hylla_card_comment",
        {
          card_key: key,
          author: "realapp-builder",
          // A mention is its person link; the typed `@${ORCH}` is only words.
          body: `The read refuses a file that changed: see [attachment.rs L540–585](./ref/r1). [@${REVIEWER}](./ref/p1) and @${ORCH}, please check the size limit.`,
          links: [
            {
              key: "r1",
              target: {
                kind: "file",
                path: source,
                lines: { start: 540, end: 585 },
              },
            },
            { key: "c1", target: { kind: "card", card_id: targetKey } },
            { key: "m1", target: { kind: "comment", node_id: rule.node_id } },
            { key: "p1", target: { kind: "person", name: REVIEWER } },
          ],
        },
      ],
      [
        "hylla_question_ask",
        {
          card_id: key,
          author: ORCH,
          title: "Same rule as [the other card](./ref/c1)?",
          body: "As [their comment](./ref/m1) says.",
          links: [
            { key: "c1", target: { kind: "card", card_id: targetKey } },
            { key: "m1", target: { kind: "comment", node_id: rule.node_id } },
          ],
        },
      ],
      [
        "hylla_card_outcome",
        {
          card_key: key,
          author: ORCH,
          body: "Done: [attachment.rs](./ref/f1) holds it.",
          links: [{ key: "f1", target: { kind: "file", path: source } }],
        },
      ],
    ]) as [{ node_id: string }, { node_id: string }];

    // The person trusts the file, as its open would ask them to; then the
    // file changes on its branch after the link was made.
    const read = await wd.invoke("hylla_kanban_card", { cardId: card.node_id });
    if (!("ok" in read)) throw new Error(`card read: ${read.err}`);
    const linked = (
      read.ok as {
        free_card: {
          comments: {
            id: string;
            links?: {
              target: { kind: string; attachment_id?: string };
            }[];
          }[];
        };
      }
    ).free_card.comments
      .find((c) => c.id === comment.node_id)
      ?.links?.find((l) => l.target.kind === "file")?.target.attachment_id;
    if (linked === undefined) throw new Error("the comment linked no file");
    const trusted = await wd.invoke("hylla_attachment_trust_set", {
      attachmentId: linked,
      decision: "trusted",
    });
    if (!("ok" in trusted)) throw new Error(`trust: ${trusted.err}`);
    writeFileSync(source, lines("pub fn read_verified(policy) {}"));
    git(project, "commit", "-q", "-am", "second");

    const stored = await wd.run<string | null>(
      "return window.localStorage.getItem('hylla-ui-theme-shadow');",
    );
    const before = await wd.size();
    let treeOff = false;
    try {
      await openCard(card.node_id);
      const entry = `${DETAIL} [data-entry-id="${comment.node_id}"]`;
      const row = `${entry} ul[aria-label="Links in this comment"]`;
      const drawn = await wd.until(
        "the comment's link row, with the file's state",
        () =>
          wd.run<{
            links: string[];
            people: string[];
            note: boolean;
            marked: string[];
          } | null>(
            `const row = document.querySelector(arguments[0]);
             if (!row || !row.textContent.includes("Changed since this link")) return null;
             const entry = document.querySelector(arguments[1]);
             return {
               links: [...row.querySelectorAll("a")].map((a) => a.textContent),
               people: [...row.querySelectorAll("li")].filter((li) => !li.querySelector("a")).map((li) => li.textContent),
               note: true,
               marked: [...entry.querySelectorAll("[data-at-name]")].map((m) => m.textContent),
             };`,
            row,
            entry,
          ),
        30_000,
      );
      expect(drawn).toEqual({
        links: [
          "attachment.rsL540–585lines 540 to 585",
          "Attachments ride the board",
          `Comment by ${ORCH} on Attachments ride the board`,
        ],
        people: [REVIEWER],
        note: true,
        marked: [`@${REVIEWER}`],
      });

      // The file tree off, so a narrow window gives the card most of its room.
      await wd.click(
        await wd.until("the sidebar switch", () =>
          wd.find('button[aria-label="Toggle sidebar"]'),
        ),
      );
      treeOff = true;
      const sizes = [
        { name: "desktop", width: 1280, height: 800 },
        { name: "narrow", width: 420, height: 860 },
      ] as const;
      for (const size of sizes) {
        await wd.setSize(size.width, size.height);
        for (const mode of ["light", "dark"] as const) {
          await theme(mode);
          expect(
            await axe(entry, [
              "color-contrast",
              "aria-allowed-role",
              "list",
              "listitem",
              "link-name",
            ]),
          ).toEqual([]);
          await wd.run(
            "document.querySelector(arguments[0]).scrollIntoView({ block: 'center' }); return true;",
            entry,
          );
          await shot(`look-${size.name}-${mode}-comment`);
          await wd.run(
            "document.querySelector(arguments[0] + ' ul[aria-label=\"Links in this outcome\"]')?.scrollIntoView({ block: 'center' }); return true;",
            DETAIL,
          );
          await shot(`look-${size.name}-${mode}-outcome`);
        }
      }
    } finally {
      const sidebar = await wd.find('button[aria-label="Toggle sidebar"]');
      if (treeOff && sidebar) await wd.click(sidebar);
      await wd.setSize(before.width, before.height);
      await wd.invoke("plugin:event|emit", {
        event: "hylla://prefs-changed",
        payload: { key: "theme", value: stored ?? "system" },
      });
    }
  }, 240_000);

  /** The element `script` returns, as WebDriver knows it, once there is one. */
  async function pick(
    what: string,
    script: string,
    ...args: unknown[]
  ): Promise<string> {
    await wd.until(
      what,
      () =>
        wd.run<boolean | null>(
          `for (const m of document.querySelectorAll("[data-realapp-pick]")) m.removeAttribute("data-realapp-pick");
           const el = (() => { ${script} })();
           if (!el) return null;
           el.setAttribute("data-realapp-pick", "");
           return true;`,
          ...args,
        ),
      30_000,
    );
    const found = await wd.find("[data-realapp-pick]");
    if (found === null) throw new Error(`${what} went away`);
    return found;
  }

  it("says a link by its words, never its address, and says plainly what is gone", async () => {
    const project = path.join(root, "gone-project");
    mkdirSync(project, { recursive: true });
    const notes = path.join(project, "notes.txt");
    writeFileSync(notes, "first\nsecond\n");
    git(project, "init", "-q", "-b", "main");
    git(project, "add", "-A");
    git(project, "commit", "-q", "-m", "first");

    const targetKey = `realapp-gone-target-${stamp}`;
    const sourceKey = `realapp-gone-source-${stamp}`;
    // One serve session, in order: the target is on the board before what
    // links it.
    const [target, source] = workWrites([
      [
        "hylla_card_create",
        {
          card_id: targetKey,
          author: ORCH,
          column: "backlog",
          title: `Gone target ${stamp}`,
          body: "Archived soon.",
        },
      ],
      [
        "hylla_card_create",
        {
          card_id: sourceKey,
          author: ORCH,
          column: "backlog",
          title: `Gone source ${stamp}`,
          body: "Go to [the target](./ref/c1) or read [the notes](./ref/f1).",
          links: [
            { key: "c1", target: { kind: "card", card_id: targetKey } },
            { key: "f1", target: { kind: "file", path: notes } },
          ],
        },
      ],
      [
        "hylla_question_ask",
        {
          card_id: sourceKey,
          author: ORCH,
          title: "Same rule as [the target](./ref/c1)?",
          body: "Asked once.",
          links: [{ key: "c1", target: { kind: "card", card_id: targetKey } }],
        },
      ],
    ]) as [{ node_id: string }, { node_id: string }];

    // (1) The question's details are named by the link's label.
    await openCard(source.node_id);
    const names = await wd.until(
      "the question's details",
      () =>
        wd.run<string[] | null>(
          `const b = [...document.querySelectorAll(arguments[0] + ' [aria-label^="Details of question"]')];
           return b.length > 0 ? b.map((x) => x.getAttribute("aria-label")) : null;`,
          DETAIL,
        ),
      30_000,
    );
    expect(names).toEqual([
      `Details of question by ${ORCH}: Same rule as the target?`,
    ]);

    // (3) The refusal to delete a linked card says the question in plain words.
    await openCard(target.node_id);
    // The list, opened from the keyboard: the in-app driver's click is the
    // element's own, which a menu opened on a press never sees.
    await wd.until("Card actions", () =>
      wd.run<boolean | null>(
        `const b = document.querySelector(arguments[0]);
         if (!b) return null;
         b.focus();
         return true;`,
        `${DETAIL} button[aria-label="Card actions"]`,
      ),
    );
    await wd.press("");
    await wd.click(
      await pick(
        "Delete…",
        `return [...document.querySelectorAll('[role="menuitem"]')].find((m) => m.textContent.trim() === "Delete…") ?? null;`,
      ),
    );
    await wd.click(
      await pick(
        "Delete card",
        `return [...document.querySelectorAll('[role="alertdialog"] button')].find((b) => b.textContent.trim() === "Delete card") ?? null;`,
      ),
    );
    const refusal = await wd.until(
      "the refusal",
      () =>
        wd.run<string | null>(
          `const a = [...document.querySelectorAll('[role="alert"]')].find((x) => x.textContent.includes("Still linked"));
           return a ? a.textContent : null;`,
        ),
      30_000,
    );
    expect(refusal).toContain(
      `the question “Same rule as the target?” on the card “Gone source ${stamp}”`,
    );
    expect(refusal).not.toContain("./ref/");
    await shot("fix-3-delete-refused");

    // A keyboard reader on the row's link to the target keeps their place in
    // the row when the target leaves the board, and is told why.
    await openCard(source.node_id);
    const row = `${DETAIL} ul[aria-label="Links in this card"]`;
    const onLink = await wd.until("the row's link to the target", () =>
      wd.run<boolean | null>(
        `const row = document.querySelector(arguments[0]);
         const a = row && [...row.querySelectorAll("a")].find((x) => x.textContent.includes(arguments[1]));
         if (!a) return null;
         a.focus();
         return document.activeElement === a;`,
        row,
        `Gone target ${stamp}`,
      ),
    );
    expect(onLink).toBe(true);
    workWrite("hylla_card_archive", { card_key: targetKey, author: ORCH });
    const place = await wd.until(
      "the reader's place once the target left",
      () =>
        wd.run<{ inRow: boolean; said: string } | null>(
          `const row = document.querySelector(arguments[0]);
           if (!row || !row.textContent.includes("not on the board")) return null;
           const live = row.parentElement.querySelector('[aria-live="polite"]');
           return { inRow: row.contains(document.activeElement), said: live ? live.textContent : "" };`,
          row,
        ),
      30_000,
    );
    expect(place).toEqual({ inRow: true, said: "That card left the board." });
    await shot("fix-1-place-kept");

    // (4) and (2): archived, the target is plain words in the row, and the
    // link in the text says which kind of thing is not on the board.
    await openCard(source.node_id);
    const drawn = await wd.until(
      "the row without the target",
      () =>
        wd.run<{ words: string; pressable: number } | null>(
          `const row = document.querySelector(arguments[0]);
           const li = row && [...row.querySelectorAll("li")].find((l) => l.textContent.includes("not on the board"));
           return li ? { words: li.textContent, pressable: li.querySelectorAll("a, button, [tabindex]").length } : null;`,
          row,
        ),
      30_000,
    );
    expect(drawn).toEqual({ words: "A card not on the board", pressable: 0 });
    await wd.run(
      "document.querySelector(arguments[0]).scrollIntoView({ block: 'center' }); return true;",
      row,
    );
    await shot("fix-4-row-not-on-board");
    await wd.click(
      await wd.until("the link in the text", () =>
        wd.find(`${DETAIL} a[data-hylla-ref="card"]`),
      ),
    );
    const notice = await wd.until(
      "the notice",
      () =>
        wd.run<string | null>(
          `return document.querySelector('[data-testid="kanban-link-missed"]')?.textContent ?? null;`,
        ),
      30_000,
    );
    expect(notice).toContain("That card isn't on the board.");
    await shot("fix-2-notice");

    // (5) A linked file deleted from disk: plain words, the system's behind More.
    const read = await wd.invoke("hylla_kanban_card", {
      cardId: source.node_id,
    });
    if (!("ok" in read)) throw new Error(`card read: ${read.err}`);
    const fileId = (
      read.ok as {
        free_card: {
          links?: { target: { kind: string; attachment_id?: string } }[];
        };
      }
    ).free_card.links?.find((l) => l.target.kind === "file")?.target
      .attachment_id;
    if (fileId === undefined) throw new Error("the card linked no file");
    const trusted = await wd.invoke("hylla_attachment_trust_set", {
      attachmentId: fileId,
      decision: "trusted",
    });
    if (!("ok" in trusted)) throw new Error(`trust: ${trusted.err}`);
    rmSync(notes);
    await openCard(source.node_id);
    await wd.click(
      await pick(
        "the file in the row",
        `const row = document.querySelector(arguments[0]);
         return row ? [...row.querySelectorAll("a")].find((a) => a.textContent.includes("notes.txt")) ?? null : null;`,
        row,
      ),
    );
    // A link reads the version it pinned, never today's file: deleted from
    // disk, the linked version still shows, with nothing refused.
    const pinned = await wd.until(
      "the linked version, full size",
      () =>
        wd.run<{ text: string; alerts: number } | null>(
          `const v = document.querySelector('[data-testid="link-full-view"]');
           const c = v?.querySelector(".cm-content");
           if (!c || !c.textContent.includes("second")) return null;
           return { text: c.textContent, alerts: v.querySelectorAll('[role="alert"]').length };`,
        ),
      30_000,
    );
    expect(pinned).toEqual({ text: "firstsecond", alerts: 0 });
    await shot("fix-5-file-gone");
    await wd.press(""); // Escape
  }, 240_000);

  /** Axe in the real page, every rule, on `selector`. */
  async function axeAll(selector: string): Promise<unknown[]> {
    const require = createRequire(import.meta.url);
    const source = readFileSync(require.resolve("axe-core/axe.min.js"), "utf8");
    await wd.run(`${source}; return true;`);
    return wd.runAsync<unknown[]>(
      `const done = arguments[arguments.length - 1];
       window.axe.run(document.querySelector(arguments[0]))
         .then((r) => done(r.violations.map((v) => ({ id: v.id, nodes: v.nodes.map((n) => n.html) }))))
         .catch((e) => done([{ id: "axe failed", nodes: [String(e)] }]));`,
      selector,
    );
  }

  /**
   * `[[` typed as a person types it, one trusted key each through AppKit:
   * WebDriver's Send Keys puts a whole string in with one input event, which
   * no keyboard does.
   */
  async function typeBrackets(): Promise<void> {
    for (let i = 0; i < 2; i++) {
      await wd.nativeInput(NATIVE_REPORT, {
        kind: "key",
        chars: "[",
        key_code: KVK_LEFT_BRACKET,
        window: "main",
      });
    }
  }

  /**
   * In the box `form` writes with: types `lead`, then `[[`, asks for
   * `title`, and picks the card shown with Return. Returns the box's text.
   */
  async function linkCard(
    form: string,
    lead: string,
    title: string,
  ): Promise<string> {
    const box = `${form} textarea`;
    const query = `${form} [data-link-picker] [role="combobox"]`;
    await wd.type(await wd.until("the box", () => wd.find(box)), lead);
    await typeBrackets();
    await wd.type(
      await wd.until("the picker's query", () => wd.find(query), 30_000),
      title,
    );
    await wd.until(
      `${title}, chosen`,
      () =>
        wd.run<boolean | null>(
          `const q = document.querySelector(arguments[0]);
           const o = q && document.getElementById(q.getAttribute("aria-activedescendant") ?? "");
           return (o && o.textContent.includes(arguments[1]) && !document.querySelector(arguments[2])) || null;`,
          query,
          title,
          SEARCHING,
        ),
      30_000,
    );
    await wd.press(""); // Return
    return wd.until("the link in the box", () =>
      wd.run<string | null>(
        // The box shows the link as its words, marked; the text keeps it.
        `const b = document.querySelector(arguments[0]);
         return b && document.querySelector(arguments[1] + " [data-link-shown]") && !document.querySelector("[data-link-picker]") ? b.value : null;`,
        box,
        form,
      ),
    );
  }

  /** The board as the desktop reads it now. */
  async function board(): Promise<{
    free_cards: {
      id: string;
      title: string;
      links?: { key: string; target: { kind: string; id?: string } }[];
      questions: {
        answers: {
          body: string;
          links?: { key: string; target: { kind: string; id?: string } }[];
        }[];
      }[];
    }[];
  }> {
    const read = await wd.invoke("hylla_kanban_board", {});
    if (!("ok" in read)) throw new Error(`board: ${read.err}`);
    return read.ok as Awaited<ReturnType<typeof board>>;
  }

  it("a column change note links to the approving answer", async () => {
    const key = `realapp-approval-${stamp}`;
    const host = workWrite("hylla_card_create", {
      card_id: key,
      author: ORCH,
      column: "backlog",
      title: "Approve a column label",
      body: "The answer stays linked to the change it approves.",
    }) as { node_id: string };
    const question = workWrite("hylla_question_ask", {
      card_id: key,
      author: ORCH,
      title: "May I rename the column backlog to Later?",
      body: "A shorter label.",
    }) as { node_id: string };
    await openCard(host.node_id);
    const form = '[data-testid="kanban-answer-form"]';
    const fold = await wd.until("the reply fold", () =>
      wd.find(`${form} [data-testid="composer-fold"]`),
    );
    if (
      await wd.run<boolean>(
        "return document.querySelector(arguments[0]).hidden;",
        `${form} [data-composer-body]`,
      )
    )
      await wd.click(fold);
    const box = await wd.until("the reply box", () =>
      wd.find(`${form} textarea`),
    );
    await wd.type(box, "Yes");
    await wd.click(
      await pick(
        "Send reply",
        `return [...document.querySelectorAll(arguments[0] + ' button')].find((b) => b.textContent.trim() === "Send reply" || b.getAttribute("aria-label") === "Send reply") ?? null;`,
        form,
      ),
    );
    const answer = await wd
      .until("the person's saved answer", async () => {
        const card = workWrite("hylla_card_get", {
          card_id: key,
          include_threads: true,
        }) as {
          questions: {
            node_id: string;
            answers: { node_id: string; body: string }[];
          }[];
        };
        return (
          card.questions
            .find((q) => q.node_id === question.node_id)
            ?.answers.find((a) => a.body === "Yes")?.node_id ?? null
        );
      })
      .catch(async (e: unknown) => {
        const state = await wd.run<unknown>(
          `const form = document.querySelector(arguments[0]);
         return { box: form?.querySelector('textarea')?.value ?? null, alerts: [...document.querySelectorAll('[role="alert"],[data-tone="error"]')].map((a) => a.textContent), active: document.activeElement?.tagName, forms: document.querySelectorAll(arguments[0]).length };`,
          form,
        );
        throw new Error(
          `${String(e)}: ${JSON.stringify(state)}; card ${JSON.stringify(workWrite("hylla_card_get", { card_id: key, include_threads: true }))}`,
        );
      });
    workWrite("hylla_board_column_change", {
      change: { action: "rename", name: "backlog", label: "Later" },
      approved_by: answer,
      author: ORCH,
    });
    await openCard(host.node_id);
    const link = await wd.until("the approval answer link", () =>
      wd.find(`${DETAIL} a[data-hylla-ref="comment"]`),
    );
    expect(
      await wd.run<string>(
        "return document.querySelector(arguments[0]).textContent;",
        DETAIL,
      ),
    ).not.toContain("hylla.work@");
    const focusedAnswer = () =>
      wd.run<boolean>(
        `return document.activeElement?.getAttribute("data-entry-id") === arguments[0];`,
        answer,
      );
    expect(await focusedAnswer()).toBe(false);
    await shot("column-approval-answer-link");
    await wd.click(link);
    await wd
      .until("focus on the approving answer", async () =>
        (await focusedAnswer()) ? true : null,
      )
      .catch(async () => {
        const state = await wd.run<unknown>(
          `const entry = [...document.querySelectorAll('[data-entry-id]')].find((e) => e.getAttribute('data-entry-id') === arguments[0]);
         return { active: { tag: document.activeElement?.tagName, entry: document.activeElement?.getAttribute('data-entry-id'), name: document.activeElement?.getAttribute('aria-label') }, hidden: entry?.closest('[hidden]') !== null, linked: [...document.querySelectorAll('[data-question-linked]')].map((e) => e.getAttribute('data-question-id')), entries: [...document.querySelectorAll('[data-entry-id]')].map((e) => e.getAttribute('data-entry-id')) };`,
          answer,
        );
        throw new Error(
          `answer link did not focus its target: ${JSON.stringify(state)}`,
        );
      });
    await shot("column-approval-answer-reached");
  }, 60_000);

  it("a reply and a new card each send the card link they picked", async () => {
    const targetKey = `realapp-sent-target-${stamp}`;
    const hostKey = `realapp-sent-host-${stamp}`;
    // One serve session: the app is first asked once all three are in.
    const [target, host] = workWrites([
      [
        "hylla_card_create",
        {
          card_id: targetKey,
          author: ORCH,
          column: "backlog",
          title: `Sent target ${stamp}`,
          body: "Linked from a reply and a new card.",
        },
      ],
      [
        "hylla_card_create",
        {
          card_id: hostKey,
          author: ORCH,
          column: "backlog",
          title: `Sent host ${stamp}`,
          body: "Asks a question.",
        },
      ],
      [
        "hylla_question_ask",
        {
          card_id: hostKey,
          author: ORCH,
          title: "Which card?",
          body: "Link it.",
        },
      ],
    ]) as [{ node_id: string }, { node_id: string }];
    const card = [{ key: "r1", target: { kind: "card", id: target.node_id } }];

    await openCard(host.node_id);
    const reply = '[data-testid="kanban-answer-form"]';
    // The board's light read opens the card before its question is read, so
    // the reply form comes a moment later, folded. Looked for at once, it was
    // missing, never opened, and its hidden box could not take focus.
    const fold = await wd.until(
      "the reply's fold",
      () => wd.find(`${reply} [data-testid="composer-fold"]`),
      30_000,
    );
    const body = `${reply} [data-composer-body]`;
    if (
      await wd.run<boolean>(
        "return document.querySelector(arguments[0]).hidden;",
        body,
      )
    )
      await wd.click(fold);
    await wd.until("the reply box, open", () =>
      wd.run<boolean | null>(
        "return document.querySelector(arguments[0]).hidden ? null : true;",
        body,
      ),
    );
    expect(await linkCard(reply, "That one: ", `Sent target ${stamp}`)).toBe(
      `That one: Sent target ${stamp}`,
    );
    await wd.click(
      await pick(
        "Send reply",
        `return [...document.querySelectorAll(arguments[0] + ' button:not([aria-disabled="true"])')].find((b) => b.textContent.trim() === "Send reply" || b.getAttribute("aria-label") === "Send reply") ?? null;`,
        reply,
      ),
    );
    const answered = await wd.until(
      "the reply, saved with its link",
      async () =>
        (await board()).free_cards
          .find((c) => c.id === host.node_id)
          ?.questions[0]?.answers.find((a) => a.body.startsWith("That one"))
          ?.links ?? null,
      30_000,
    );
    expect(answered).toEqual(card);
    await shot("sent-1-reply");

    await showBoard();
    await wd.click(
      await wd.until("New card", () =>
        wd.find('[data-testid="kanban-new-card-open"]'),
      ),
    );
    const newForm = '[data-testid="kanban-new-card-form"]';
    const title = `Made with a link ${stamp}`;
    await wd.type(
      await pick(
        "the Title box",
        `const label = [...document.querySelectorAll(arguments[0] + ' label')].find((l) => l.textContent === "Title");
         return label ? document.getElementById(label.htmlFor) : null;`,
        newForm,
      ),
      title,
    );
    expect(await linkCard(newForm, "After ", `Sent target ${stamp}`)).toBe(
      `After Sent target ${stamp}`,
    );
    await shot("sent-2-new-card");
    await wd.click(
      await wd.until("Create card", () =>
        wd.find(`${newForm} button[type="submit"]`),
      ),
    );
    const made = await wd.until(
      "the new card, saved with its link",
      async () =>
        (await board()).free_cards.find((c) => c.title === title)?.links ??
        null,
      30_000,
    );
    expect(made).toEqual(card);
  }, 240_000);

  it("links a file's lines from a comment through the [[ picker, and ArrowDown then Return picks a card", async () => {
    const project = path.join(root, "pick-project");
    mkdirSync(path.join(project, "src"), { recursive: true });
    const source = path.join(project, "src", "attachment.rs");
    writeFileSync(
      source,
      Array.from({ length: 600 }, (_, i) => `// line ${i + 1}`).join("\n"),
    );
    git(project, "init", "-q", "-b", "main");
    git(project, "add", "-A");
    git(project, "commit", "-q", "-m", "first");
    const opened = await wd.invoke("hylla_open_project_set", {
      dir: project,
      chosen: true,
    });
    if (!("ok" in opened)) throw new Error(`open project: ${opened.err}`);

    const [, card] = workWrites([
      [
        "hylla_card_create",
        {
          card_id: `realapp-pick-target-${stamp}`,
          author: ORCH,
          column: "backlog",
          title: `Attachments ride the board ${stamp}`,
          body: "The rule every file follows.",
        },
      ],
      [
        "hylla_card_create",
        {
          card_id: `realapp-pick-${stamp}`,
          author: ORCH,
          column: "backlog",
          title: `Links: the picker ${stamp}`,
          body: "Link the lines that refuse a changed file.",
        },
      ],
    ]) as [unknown, { node_id: string }];

    const form = '[data-testid="kanban-comment-form"]';
    const box = `${form} textarea`;
    const query = `${form} [data-link-picker] [role="combobox"]`;
    const stored = await wd.run<string | null>(
      "return window.localStorage.getItem('hylla-ui-theme-shadow');",
    );
    const before = await wd.size();
    const sizes = [
      { name: "wide", width: 1280, height: 800 },
      { name: "narrow", width: 420, height: 860 },
    ] as const;
    /** Every size and theme, shot as `look-<state>-<size>-<mode>`. */
    async function looks(state: string, keep: string): Promise<void> {
      for (const size of sizes) {
        await wd.setSize(size.width, size.height);
        for (const mode of ["light", "dark"] as const) {
          await theme(mode);
          await wd.run(
            "document.querySelector(arguments[0])?.scrollIntoView({ block: 'center' }); return true;",
            keep,
          );
          await shot(`look-${state}-${size.name}-${mode}`);
        }
      }
      await wd.setSize(before.width, before.height);
    }
    try {
      await openCard(card.node_id);
      // The box opens folded (DL-605 item 3): the person opens it.
      const fold = await wd.find(`${form} [data-testid="composer-fold"]`);
      if (fold !== null) {
        const folded = await wd.run<boolean>(
          "return document.querySelector(arguments[0])?.hidden ?? false;",
          `${form} [data-composer-body]`,
        );
        if (folded) await wd.click(fold);
      }
      await wd.type(
        await wd.until("the comment box", () => wd.find(box)),
        "See ",
      );
      await typeBrackets();
      const onQuery = await wd.until(
        "the picker's query, holding focus",
        () =>
          wd.run<{
            box: string;
            haspopup: string | null;
            expanded: boolean;
          } | null>(
            `const q = document.querySelector(arguments[0]);
             if (!q || document.activeElement !== q) return null;
             const b = document.querySelector(arguments[1]);
             return { box: b.value, haspopup: b.getAttribute("aria-haspopup"), expanded: b.hasAttribute("aria-expanded") };`,
            query,
            box,
          ),
        30_000,
      );
      expect(onQuery).toEqual({
        box: "See [[",
        haspopup: "listbox",
        expanded: false,
      });
      await wd.until("the picker's rows", () =>
        wd.run<boolean | null>(
          `return document.querySelectorAll(arguments[0] + ' [data-link-picker] [role="option"]').length > 0 || null;`,
          form,
        ),
      );
      expect(await axeAll(form)).toEqual([]);
      await looks("picker-open", "[data-link-picker]");

      // Files are one of the picker's modes (DL-687): its File tab.
      await wd.click(
        await wd.until("the File tab", () =>
          wd.find('[data-link-picker] [role="tab"][data-link-mode-tab="file"]'),
        ),
      );
      await wd.until("the File tab chosen", () =>
        wd.run<boolean | null>(
          `return document.querySelector('[data-link-picker]')?.getAttribute("data-link-mode") === "file" || null;`,
        ),
      );
      await wd.type(
        await wd.until("the query", () => wd.find(query)),
        "attachment",
      );
      await wd.until("the file found", () =>
        wd.run<boolean | null>(
          `const o = [...document.querySelectorAll(arguments[0] + ' [data-link-picker] [role="option"]')];
           return (o.length > 0 && o[0].textContent.includes("attachment.rssrc") && !document.querySelector(arguments[1])) || null;`,
          form,
          SEARCHING,
        ),
      );
      const selected = await wd.run<{ role: string | null; text: string }>(
        `const q = document.querySelector(arguments[0]);
         const o = document.getElementById(q.getAttribute("aria-activedescendant"));
         return { role: o?.getAttribute("role") ?? null, text: o?.textContent ?? "" };`,
        query,
      );
      expect(selected.role).toBe("option");
      expect(selected.text).toContain("attachment.rssrc");
      await looks("picker-filtered", "[data-link-picker]");

      // Return in the query picks the file: the line chooser opens.
      await wd.press("");
      const chooser = await wd.until(
        "the line chooser",
        () =>
          wd.run<string | null>(
            `const f = document.querySelector('[data-link-picker] fieldset');
             return f && f.textContent.includes("Pinned to commit") ? f.textContent : null;`,
          ),
        30_000,
      );
      expect(chooser).toContain("Lines of attachment.rs");
      expect(chooser).toContain("on main.");
      expect(chooser).toContain("Adds to this card's files.");
      // Escape goes back to the list on the file, and Return opens it again.
      await wd.press("");
      const back = await wd.until("the list, the file chosen", () =>
        wd.run<string | null>(
          `const q = document.querySelector(arguments[0]);
           if (!q || document.activeElement !== q) return null;
           return document.getElementById(q.getAttribute("aria-activedescendant") ?? "")?.textContent ?? null;`,
          query,
        ),
      );
      expect(back).toContain("attachment.rs");
      await wd.press("");
      await wd.until("the line chooser again", () =>
        wd.run<boolean | null>(
          `return !!document.querySelector('[data-link-picker] fieldset') || null;`,
        ),
      );
      const field = (name: string) =>
        wd
          .until(name, () =>
            wd.run<boolean | null>(
              `for (const m of document.querySelectorAll("[data-realapp-field]")) m.removeAttribute("data-realapp-field");
             const l = [...document.querySelectorAll('[data-link-picker] label')].find((x) => x.textContent === arguments[0]);
             const i = l && document.getElementById(l.htmlFor);
             if (!i) return null;
             i.setAttribute("data-realapp-field", "");
             return true;`,
              name,
            ),
          )
          .then(() => wd.find("[data-realapp-field]") as Promise<string>);
      await wd.type(await field("First line"), "540");
      await wd.type(await field("Last line"), "585");
      await looks("chooser", "[data-link-picker]");

      await wd.click(
        await pick(
          "Link these lines",
          `return [...document.querySelectorAll('[data-link-picker] button')].find((b) => b.textContent.trim() === "Link these lines") ?? null;`,
        ),
      );
      const linked = await wd.until(
        "the link in the box, focus back on it",
        () =>
          wd.run<string | null>(
            `const b = document.querySelector(arguments[0]);
           return document.activeElement === b && !document.querySelector("[data-link-picker]") ? b.value : null;`,
            box,
          ),
      );
      // The box shows the link as its words, marked; the text keeps the link.
      expect(linked).toBe("See attachment.rs L540–585");
      expect(
        await wd.run<string[]>(
          `return [...document.querySelectorAll(arguments[0] + " [data-link-shown]")].map((m) => m.textContent);`,
          form,
        ),
      ).toEqual(["attachment.rs L540–585"]);

      await wd.click(
        await pick(
          "Send comment",
          `return [...document.querySelectorAll(arguments[0] + ' button')].find((b) => b.textContent.trim() === "Send comment" || b.getAttribute("aria-label") === "Send comment") ?? null;`,
          form,
        ),
      );
      const entry = await wd.until(
        "the comment, its link drawn and its file in the row",
        () =>
          wd.run<{ link: string; row: string[] } | null>(
            `const e = [...document.querySelectorAll('[data-testid="kanban-card-detail"] [data-entry-id]')]
               .find((x) => x.textContent.includes("See "));
             const a = e?.querySelector('a[data-hylla-ref="file"]');
             const row = e?.querySelector('ul[aria-label="Links in this comment"]');
             if (!a || !row) return null;
             e.setAttribute("data-realapp-entry", "");
             return { link: a.textContent, row: [...row.querySelectorAll("a")].map((x) => x.textContent) };`,
          ),
        30_000,
      );
      expect(entry.link).toContain("attachment.rs L540–585");
      expect(entry.row).toEqual(["attachment.rsL540–585lines 540 to 585"]);
      await looks("rendered", "[data-realapp-entry]");

      // A second link, picked by the keys alone.
      await wd.type(await wd.until("the box again", () => wd.find(box)), "x ");
      await typeBrackets();
      // Its rows drawn first: a key pressed on an empty list moves nothing.
      await wd.until("the picker again, with its rows", () =>
        wd.run<boolean | null>(
          `const q = document.querySelector(arguments[0]);
           return (q && document.activeElement === q && document.getElementById(q.getAttribute("aria-activedescendant") ?? "") !== null) || null;`,
          query,
        ),
      );
      await wd.press("");
      await wd.press("");
      const again = await wd.until("the card linked", () =>
        wd.run<string | null>(
          `const b = document.querySelector(arguments[0]);
           const m = document.querySelector(arguments[1] + " [data-link-shown]");
           return m && !document.querySelector("[data-link-picker]") ? b.value + "|" + m.textContent : null;`,
          box,
          form,
        ),
      );
      // The box shows "x " then the card's words, and nothing of its link.
      const [shown, words] = again.split("|");
      expect(words).not.toBe("");
      expect(shown).toBe(`x ${words}`);
    } finally {
      await wd.setSize(before.width, before.height);
      await wd.invoke("plugin:event|emit", {
        event: "hylla://prefs-changed",
        payload: { key: "theme", value: stored ?? "system" },
      });
    }
  }, 300_000);

  const COMMENT = '[data-testid="kanban-comment-form"]';
  const COMMENT_BOX = `${COMMENT} textarea`;
  const COMMENT_QUERY = `${COMMENT} [data-link-picker] [role="combobox"]`;

  /** Opens `cardId` with its comment box unfolded, as a person opens it. */
  async function openComment(cardId: string): Promise<void> {
    await openCard(cardId);
    const fold = await wd.find(`${COMMENT} [data-testid="composer-fold"]`);
    if (fold !== null) {
      const folded = await wd.run<boolean>(
        "return document.querySelector(arguments[0])?.hidden ?? false;",
        `${COMMENT} [data-composer-body]`,
      );
      if (folded) await wd.click(fold);
    }
    await wd.until("the comment box", () => wd.find(COMMENT_BOX));
  }

  /** `[[` typed at the box's end, and the query holding `words`, its row chosen. */
  async function askPicker(lead: string, words: string): Promise<void> {
    await wd.type(await wd.until("the box", () => wd.find(COMMENT_BOX)), lead);
    await typeBrackets();
    await wd.type(
      await wd.until(
        "the picker's query",
        () => wd.find(COMMENT_QUERY),
        30_000,
      ),
      words,
    );
    await wd.until(
      `${words}, chosen`,
      () =>
        wd.run<boolean | null>(
          `const q = document.querySelector(arguments[0]);
           const o = q && document.getElementById(q.getAttribute("aria-activedescendant") ?? "");
           return (o && o.textContent.includes(arguments[1]) && !document.querySelector(arguments[2])) || null;`,
          COMMENT_QUERY,
          words,
          SEARCHING,
        ),
      30_000,
    );
  }

  /** The picker's rows whose text holds `words`. */
  const rowsWith = (words: string) =>
    wd.run<number>(
      `return [...document.querySelectorAll(arguments[0] + ' [data-link-picker] [role="option"]')]
         .filter((o) => o.textContent.includes(arguments[1])).length;`,
      COMMENT,
      words,
    );

  it("Show N more loads the next rows and adds them under the first", async () => {
    const words = `Paged ${stamp}`;
    // The host last in the same serve session as the 55 it links from.
    const host = workWrites([
      ...Array.from(
        { length: 55 },
        (_, i) =>
          [
            "hylla_card_create",
            {
              card_id: `realapp-paged-${stamp}-${i}`,
              author: ORCH,
              column: "backlog",
              title: `${words} ${String(i).padStart(2, "0")}`,
              body: "One of many.",
            },
          ] as const,
      ),
      [
        "hylla_card_create",
        {
          card_id: `realapp-paged-host-${stamp}`,
          author: ORCH,
          column: "backlog",
          title: `Host of a long list ${stamp}`,
          body: "Links from a long list.",
        },
      ],
    ]).at(-1) as { node_id: string };
    await openComment(host.node_id);
    await askPicker("See ", words);
    const first = await wd.until(
      "the first page and its count",
      () =>
        wd.run<{ shown: string; more: string } | null>(
          `const p = document.querySelector('[data-link-picker]');
           const said = p && [...p.querySelectorAll("p")].find((x) => x.textContent.startsWith("Showing "));
           const b = p && [...p.querySelectorAll("button")].find((x) => x.textContent.startsWith("Show ") && x.textContent.endsWith(" more"));
           return said && b ? { shown: said.textContent, more: b.textContent } : null;`,
        ),
      30_000,
    );
    expect(first).toEqual({ shown: "Showing 50 of 55", more: "Show 5 more" });
    const rowTexts = () =>
      wd.run<string[]>(
        `return [...document.querySelectorAll('[data-link-picker] [role="option"]')]
           .map((o) => o.textContent).filter((t) => t.includes(arguments[0]));`,
        words,
      );
    const firstPage = await rowTexts();
    expect(firstPage).toHaveLength(50);
    await shot("more-1-first-page");
    await wd.click(
      await pick(
        "Show 5 more",
        `return [...document.querySelectorAll('[data-link-picker] button')].find((b) => b.textContent === "Show 5 more") ?? null;`,
      ),
    );
    await wd.until(
      "all 55 rows",
      async () => ((await rowsWith(words)) === 55 ? true : null),
      30_000,
    );
    // Added under the first page, which stays as it was, and nothing left
    // to show.
    const all = await rowTexts();
    expect(all.slice(0, 50)).toEqual(firstPage);
    expect(new Set(all).size).toBe(55);
    expect(
      await wd.run<boolean>(
        `return [...document.querySelectorAll('[data-link-picker] p')].some((x) => x.textContent.startsWith("Showing "));`,
      ),
    ).toBe(false);
    await shot("more-2-all-shown");
    await wd.press(""); // Escape: closes, keeps the query as text
  }, 240_000);

  it("refuses a card archived while the picker is open, in plain words, and takes it off the list", async () => {
    const title = `Archived meanwhile ${stamp}`;
    const targetKey = `realapp-archived-${stamp}`;
    const [, host] = workWrites([
      [
        "hylla_card_create",
        {
          card_id: targetKey,
          author: ORCH,
          column: "backlog",
          title,
          body: "Archived while someone links it.",
        },
      ],
      [
        "hylla_card_create",
        {
          card_id: `realapp-archived-host-${stamp}`,
          author: ORCH,
          column: "backlog",
          title: `Host of an archived link ${stamp}`,
          body: "Links a card that leaves.",
        },
      ],
    ]) as [unknown, { node_id: string }];
    await openComment(host.node_id);
    await askPicker("See ", title);
    workWrite("hylla_card_archive", { card_key: targetKey, author: ORCH });
    await wd.press(""); // Return on the chosen row
    const said = await wd.until(
      "the refusal",
      () =>
        wd.run<{
          words: string;
          tone: string | null;
          box: string;
          rows: number;
          open: boolean;
        } | null>(
          `const a = document.querySelector('[data-link-picker] [role="alert"]');
           if (!a) return null;
           return {
             words: a.textContent,
             tone: a.getAttribute("data-tone"),
             box: document.querySelector(arguments[0]).value,
             rows: [...document.querySelectorAll('[data-link-picker] [role="option"]')].filter((o) => o.textContent.includes(arguments[1])).length,
             open: !!document.querySelector(arguments[2]),
           };`,
          COMMENT_BOX,
          title,
          COMMENT_QUERY,
        ),
      30_000,
    );
    expect(said).toEqual({
      words: "That card is no longer on the board. Pick another.",
      tone: "error",
      box: "See [[",
      rows: 0,
      open: true,
    });
    await shot("archived-1-refused");
    await wd.press(""); // Escape
  }, 240_000);

  it("puts a space before a link picked after a paste replaced the text", async () => {
    const title = `After a paste ${stamp}`;
    const [, host] = workWrites([
      [
        "hylla_card_create",
        {
          card_id: `realapp-paste-target-${stamp}`,
          author: ORCH,
          column: "backlog",
          title,
          body: "Linked after a paste.",
        },
      ],
      [
        "hylla_card_create",
        {
          card_id: `realapp-paste-host-${stamp}`,
          author: ORCH,
          column: "backlog",
          title: `Host of a paste ${stamp}`,
          body: "Text pasted over all.",
        },
      ],
    ]) as [unknown, { node_id: string }];
    await openComment(host.node_id);
    await askPicker("See ", title);
    // A paste over all the text, as the editor puts one in: one insert over
    // the whole selection. Never the clipboard: it is the person's own.
    await wd.run(
      `const b = document.querySelector(arguments[0]);
       b.focus();
       b.select();
       document.execCommand("insertText", false, "PASTED over all");
       return true;`,
      COMMENT_BOX,
    );
    expect(
      await wd.run<string>(
        "return document.querySelector(arguments[0]).value;",
        COMMENT_BOX,
      ),
    ).toBe("PASTED over all");
    // Back in the picker, still open on the row chosen, Return picks it.
    await wd.run(
      "document.querySelector(arguments[0]).focus(); return true;",
      COMMENT_QUERY,
    );
    await wd.press(""); // Return
    const box = await wd.until("the link in the box", () => linkInBox());
    expect(box).toEqual({ box: `PASTED over all ${title}`, words: [title] });
    await shot("paste-1-spaced");
  }, 240_000);

  /**
   * The comment box's text and the words of each link it shows marked, once
   * a link is in and the picker is closed; null until then. The box shows a
   * link as its words; the text sent keeps the link.
   */
  function linkInBox(): Promise<{ box: string; words: string[] } | null> {
    return wd.run<{ box: string; words: string[] } | null>(
      `const marks = [...document.querySelectorAll(arguments[1] + " [data-link-shown]")];
       if (marks.length === 0 || document.querySelector("[data-link-picker]")) return null;
       return { box: document.querySelector(arguments[0]).value, words: marks.map((m) => m.textContent) };`,
      COMMENT_BOX,
      COMMENT,
    );
  }

  /** Return on the row chosen, and the picker closed by the pick. */
  async function returnAndClose(): Promise<void> {
    await wd.press(""); // Return
    await wd.until("the picker closed", async () =>
      (await wd.find("[data-link-picker]")) === null ? true : null,
    );
  }

  it("Return typed before the query's own list lands links no card of the old list", async () => {
    const title = `Asked for at once ${stamp}`;
    const [, host] = workWrites([
      [
        "hylla_card_create",
        {
          card_id: `realapp-quick-target-${stamp}`,
          author: ORCH,
          column: "backlog",
          title,
          body: "Asked for by a quick typist.",
        },
      ],
      [
        "hylla_card_create",
        {
          card_id: `realapp-quick-host-${stamp}`,
          author: ORCH,
          column: "backlog",
          title: `Host of a quick Return ${stamp}`,
          body: "Return lands before the list does.",
        },
      ],
    ]) as [unknown, { node_id: string }];
    await openComment(host.node_id);
    await wd.type(await wd.until("the box", () => wd.find(COMMENT_BOX)), "Q ");
    await typeBrackets();
    const q = await wd.until("the query", () => wd.find(COMMENT_QUERY), 30_000);
    // The empty query's list is on screen first, its first row chosen.
    await wd.until("the first list", () =>
      wd.run<boolean | null>(
        `return document.querySelectorAll('[data-link-picker] [role="option"]').length > 0 || null;`,
      ),
    );
    await wd.type(q, title);
    await wd.press(RETURN); // at once, as a quick typist does
    const early = await wd.run<{ box: string; open: boolean }>(
      `return { box: document.querySelector(arguments[0]).value, open: !!document.querySelector(arguments[1]) };`,
      COMMENT_BOX,
      COMMENT_QUERY,
    );
    // Either the page had already landed and its row was picked, or nothing
    // was: never a row of the list the words did not ask for.
    if (early.open) {
      expect(early.box).toBe("Q [[");
      await wd.until(
        `${title}, chosen`,
        () =>
          wd.run<boolean | null>(
            `const q = document.querySelector(arguments[0]);
             const o = q && document.getElementById(q.getAttribute("aria-activedescendant") ?? "");
             return (o && o.textContent.includes(arguments[1]) && !document.querySelector(arguments[2])) || null;`,
            COMMENT_QUERY,
            title,
            SEARCHING,
          ),
        30_000,
      );
      await returnAndClose();
    }
    const box = await wd.until("the link in the box", () => linkInBox());
    expect(box).toEqual({ box: `Q ${title}`, words: [title] });
    await shot("quick-1-right-card");
  }, 240_000);

  /** AppKit's virtual keys for Space and Escape. */
  const KVK_SPACE = 49;
  const KVK_ESCAPE = 53;
  const PREVIEW = '[data-testid="link-preview"]';
  const FULL = '[data-testid="link-full-view"]';

  /** One trusted key through AppKit, as a person presses it. */
  async function key(chars: string, keyCode: number): Promise<void> {
    await wd.nativeInput(NATIVE_REPORT, {
      kind: "key",
      chars,
      key_code: keyCode,
      window: "main",
    });
  }

  /** Where focus is: a test id, a tag, or `body`. */
  const focusIs = () =>
    wd.run<string>(
      `const a = document.activeElement;
       if (!a || a === document.body) return "body";
       return a.getAttribute("data-testid") ?? a.getAttribute("aria-label") ?? a.tagName;`,
    );

  /**
   * Every size and theme of what is on screen, shot as `look-<state>-…`;
   * `check` runs at each size before its shots.
   */
  async function looks(
    state: string,
    keep: string,
    check?: (size: "wide" | "narrow") => Promise<void>,
  ): Promise<void> {
    const before = await wd.size();
    for (const size of [
      { name: "wide", width: 1280, height: 800 },
      { name: "narrow", width: 420, height: 860 },
    ] as const) {
      await wd.setSize(size.width, size.height);
      await check?.(size.name);
      for (const mode of ["light", "dark"] as const) {
        await theme(mode);
        await wd.until(`${keep} in view`, () =>
          wd.run<boolean | null>(
            "return document.querySelector(arguments[0]) ? true : null;",
            keep,
          ),
        );
        await shot(`look-${state}-${size.name}-${mode}`);
      }
    }
    await wd.setSize(before.width, before.height);
    await wd.until("the visual tour's original viewport restored", async () =>
      (await wd.run<boolean>(
        "return innerWidth === arguments[0] && innerHeight === arguments[1];",
        before.width,
        before.height,
      ))
        ? true
        : null,
    );
  }

  /** AppKit's virtual key for Tab. */
  const KVK_TAB = 48;

  /**
   * Space held: the repeats a held key sends, each `repeat: true`, to what
   * holds focus. The native input sends one press and its release only, so
   * the repeats are the page's own events; whether the preview is open is
   * read after each one.
   */
  const heldSpace = (repeats: number) =>
    wd.run<boolean[]>(
      `const open = [];
       for (let i = 0; i < arguments[1]; i++) {
         const at = document.activeElement ?? document.body;
         at.dispatchEvent(new KeyboardEvent("keydown", { key: " ", code: "Space", keyCode: 32, repeat: true, bubbles: true, cancelable: true }));
         open.push(document.querySelector(arguments[0]) !== null);
       }
       return open;`,
      PREVIEW,
      repeats,
    );

  /** Axe, every rule, on `selector`, the code's own palette left out. */
  async function axeView(selector: string): Promise<unknown[]> {
    const require = createRequire(import.meta.url);
    const source = readFileSync(require.resolve("axe-core/axe.min.js"), "utf8");
    await wd.run(`${source}; return true;`);
    return wd.runAsync<unknown[]>(
      `const done = arguments[arguments.length - 1];
       window.axe.run({ include: [arguments[0]], exclude: [arguments[0] + " .cm-line > span"] })
         .then((r) => done(r.violations.map((v) => ({ id: v.id, nodes: v.nodes.map((n) => n.html) }))))
         .catch((e) => done([{ id: "axe failed", nodes: [String(e)] }]));`,
      selector,
    );
  }

  it("Space previews a linked file's pinned lines, asking trust first, focused or hovered; Return opens it full size", async () => {
    const project = path.join(root, "preview-project");
    mkdirSync(path.join(project, "src"), { recursive: true });
    const source = path.join(project, "src", "attachment.rs");
    writeFileSync(
      source,
      Array.from({ length: 600 }, (_, i) =>
        i === 539
          ? "    pub fn read_verified(&self, policy: &AttachPolicy) -> Result<Vec<u8>, WorkError> {"
          : `    // line ${i + 1}`,
      ).join("\n"),
    );
    git(project, "init", "-q", "-b", "main");
    git(project, "add", "-A");
    git(project, "commit", "-q", "-m", "first");
    // The project being worked in, so the file is pinned to its commit
    // where it lies, not copied in from outside another open project.
    const opened = await wd.invoke("hylla_open_project_set", {
      dir: project,
      chosen: true,
    });
    if (!("ok" in opened)) throw new Error(`open project: ${opened.err}`);
    const cardKey = `realapp-preview-${stamp}`;
    const [card] = workWrites([
      [
        "hylla_card_create",
        {
          card_id: cardKey,
          author: ORCH,
          column: "backlog",
          title: `Links: Space preview ${stamp}`,
          body: "Preview the lines.",
        },
      ],
      // Linked by an agent: not trusted until the person says so (DL-420).
      [
        "hylla_card_comment",
        {
          card_key: cardKey,
          author: ORCH,
          body: "See [attachment.rs L540–585](./ref/r1) here.",
          links: [
            {
              key: "r1",
              target: {
                kind: "file",
                path: source,
                lines: { start: 540, end: 585 },
              },
            },
          ],
        },
      ],
    ]) as [{ node_id: string }];
    const LINK = `${DETAIL} [data-entry-id] a[data-hylla-ref="file"]`;
    /** Terminals this test opened: ended when it ends. */
    const terminals: number[] = [];
    /**
     * The test file's editor tab, and whether a space was typed in it: both are
     * undone when the test ends, so a rerun on the same app finds no dirty
     * editor of an earlier run.
     */
    let scratchTab: string | null = null;
    let codeSpaced = false;
    const stored = await wd.run<string | null>(
      "return window.localStorage.getItem('hylla-ui-theme-shadow');",
    );
    try {
      await openCard(card.node_id);
      await wd.until("the file link", () => wd.find(LINK), 30_000);
      const focusLink = () =>
        wd.run<boolean>(
          `const a = document.querySelector(arguments[0]);
           a.scrollIntoView({ block: "center" });
           a.focus();
           return document.activeElement === a;`,
          LINK,
        );
      expect(await focusLink()).toBe(true);

      // T7: Space on the focused link asks first; no code is drawn.
      await key(" ", KVK_SPACE);
      const asked = await wd.until(
        "the trust question in the preview",
        () =>
          wd.run<{ code: boolean; words: string } | null>(
            `const p = document.querySelector(arguments[0]);
             if (!p || !p.textContent.includes("Trust this folder?")) return null;
             return { code: !!p.querySelector("[data-linked-code], .cm-content"), words: p.textContent };`,
            PREVIEW,
          ),
        30_000,
      );
      expect(asked.code).toBe(false);
      expect(asked.words).toContain("Commit");
      await wd.until("Don't open focused", async () =>
        (await focusIs()) === "file-trust-deny" ? true : null,
      );
      // The opening Space's keyup pressed nothing: still asking.
      expect(await wd.find(PREVIEW)).not.toBeNull();
      expect(await axeView(PREVIEW)).toEqual([]);
      await looks("trust-prompt", PREVIEW);
      await key("\u001b", KVK_ESCAPE);
      await wd.until("the question closed", async () =>
        (await wd.find(PREVIEW)) === null ? true : null,
      );

      // T7 by hover: the pointer over the link, focus on nothing. WebDriver
      // has no native pointer move here, so the page's own pointer event is
      // sent; the Space is AppKit's.
      const hover = () =>
        wd.run<boolean>(
          `const a = document.querySelector(arguments[0]);
           a.dispatchEvent(new PointerEvent("pointerover", { bubbles: true }));
           document.activeElement?.blur();
           return document.activeElement === document.body;`,
          LINK,
        );
      expect(await hover()).toBe(true);
      await key(" ", KVK_SPACE);
      await wd.until("the trust question by hover", () =>
        wd.run<boolean | null>(
          `const p = document.querySelector(arguments[0]);
           return p && p.textContent.includes("Trust this folder?") && !p.querySelector("[data-linked-code]") ? true : null;`,
          PREVIEW,
        ),
      );
      // Trusted from the question itself: the pinned lines, focus on them.
      await wd.click(
        await wd.until("Trust folder and open", () =>
          wd.find('[data-testid="file-trust-allow"]'),
        ),
      );
      const region = await wd.until(
        "the pinned lines",
        () =>
          wd.run<{ marked: number; label: string } | null>(
            `const r = document.querySelector(arguments[0] + " [data-linked-code]");
             if (!r) return null;
             return { marked: r.querySelectorAll("[data-linked-line]").length, label: r.getAttribute("aria-label") };`,
            PREVIEW,
          ),
        30_000,
      );
      expect(region).toEqual({
        marked: 46,
        label: "Lines 540 to 585 of attachment.rs, highlighted",
      });
      expect(await axeView(PREVIEW)).toEqual([]);
      await looks("preview", PREVIEW);
      await key(" ", KVK_SPACE);
      await wd.until("the preview closed by Space", async () =>
        (await wd.find(PREVIEW)) === null ? true : null,
      );

      // T6: Space on the focused link: one preview, focus on the code, the
      // page not scrolled; Space closes it, focus back on the link.
      let beforeLayout: string | null = null;
      await wd.until(
        "the window and sidebar settled after the visual tour",
        async () => {
          const now = await wd.run<string>(`
          const b = document.querySelector('[data-testid="kanban-card-body"]');
          const r = b.getBoundingClientRect();
          return JSON.stringify([innerWidth,innerHeight,r.left,r.top,r.width,r.height,b.scrollHeight]);
        `);
          const settled = now === beforeLayout;
          beforeLayout = now;
          return settled ? true : null;
        },
      );
      expect(await focusLink()).toBe(true);
      const scrolled = await wd.run<number>(
        `return document.querySelector(arguments[0]).getBoundingClientRect().top;`,
        LINK,
      );
      await key(" ", KVK_SPACE);
      await wd.until("focus on the code", async () =>
        (await focusIs()) === "Lines 540 to 585 of attachment.rs, highlighted"
          ? true
          : null,
      );
      expect(
        await wd.run<number>(
          "return document.querySelectorAll(arguments[0]).length;",
          PREVIEW,
        ),
      ).toBe(1);
      expect(
        await wd.run<number>(
          `return document.querySelector(arguments[0]).getBoundingClientRect().top;`,
          LINK,
        ),
      ).toBe(scrolled);
      // P2: the opening Space's release pressed nothing: no full view, the
      // preview still open.
      expect(await wd.find(FULL)).toBeNull();
      expect(await wd.find(PREVIEW)).not.toBeNull();
      // The focus ring is not read here: this app runs in the background,
      // and WebKit matches no `:focus` in a window that is not active, so no
      // ring draws. `board-link-view.spec.ts` reads it, in WebKit too.
      // P3: Space held after the press that opened it: open after every
      // repeat, never flickering shut.
      expect(await heldSpace(8)).toEqual(Array(8).fill(true));
      // Tab: the code, then Close, then Open full size, then the code again.
      const focusName = () =>
        wd.run<string>(
          `const a = document.activeElement;
           return a?.getAttribute("aria-label") ?? a?.textContent?.trim() ?? "";`,
        );
      const tabbed: string[] = [];
      for (let i = 0; i < 3; i++) {
        await key("\t", KVK_TAB);
        tabbed.push(await focusName());
      }
      expect(tabbed).toEqual([
        "Close",
        "Open full size",
        "Lines 540 to 585 of attachment.rs, highlighted",
      ]);
      await key(" ", KVK_SPACE);
      await wd.until("the preview closed, focus on the link", () =>
        wd.run<boolean | null>(
          `return !document.querySelector(arguments[0]) && document.activeElement === document.querySelector(arguments[1]) ? true : null;`,
          PREVIEW,
          LINK,
        ),
      );

      // T12 and P9: by hover, Space opens it and Space closes it, and the
      // next Space opens nothing: the closed preview forgot the pointer.
      expect(await hover()).toBe(true);
      await key(" ", KVK_SPACE);
      await wd.until("the preview by hover", () => wd.find(PREVIEW));
      await key(" ", KVK_SPACE);
      await wd.until("the hover preview closed", async () =>
        (await wd.find(PREVIEW)) === null ? true : null,
      );
      expect(await focusIs()).toBe("body");
      await key(" ", KVK_SPACE);
      expect(await wd.find(PREVIEW)).toBeNull();
      // P10: a held Space after closing opens nothing either.
      expect(await heldSpace(8)).toEqual(Array(8).fill(false));

      // Return on the link: the full view, read-only, of the pinned bytes.
      expect(await focusLink()).toBe(true);
      await key("\r", KVK_RETURN);
      const full = await wd.until(
        "the full view",
        () =>
          wd.run<{ marked: number; readOnly: boolean } | null>(
            `const v = document.querySelector(arguments[0]);
             const c = v?.querySelector(".cm-content");
             if (!c) return null;
             return { marked: v.querySelectorAll(".cm-linked-line").length, readOnly: c.getAttribute("aria-readonly") === "true" };`,
            FULL,
          ),
        30_000,
      );
      expect(full.marked).toBeGreaterThan(0);
      expect(full.readOnly).toBe(true);
      expect(await wd.find(PREVIEW)).toBeNull();
      // Focus on the code, as a person's keys need it.
      await wd.until("the code focused", async () =>
        (await wd.run<boolean>(
          "return document.activeElement?.matches(arguments[0]) ?? false;",
          `${FULL} .cm-content`,
        ))
          ? true
          : null,
      );
      expect(await axeView(FULL)).toEqual([]);
      // Resized while open, it takes the layout of the window it is in now:
      // full screen and wrapped when narrow, a window over the card when wide.
      await looks("full-view", FULL, async (size) => {
        const laid = await wd.until(`the ${size} layout`, () =>
          wd.run<{ full: boolean; wrapped: boolean; width: number } | null>(
            `const v = document.querySelector(arguments[0]);
             if (!v) return null;
             const full = v.hasAttribute("data-full-screen");
             if (full !== (arguments[1] === "narrow")) return null;
             return { full, wrapped: !!v.querySelector(".cm-lineWrapping"), width: window.innerWidth };`,
            FULL,
            size,
          ),
        );
        expect(laid.wrapped).toBe(size === "narrow");
        if (size === "narrow") expect(laid.width).toBeLessThan(640);
      });
      await key("\u001b", KVK_ESCAPE);
      await wd.until("the full view closed, focus on the link", () =>
        wd.run<boolean | null>(
          `return !document.querySelector(arguments[0]) && document.activeElement === document.querySelector(arguments[1]) ? true : null;`,
          FULL,
          LINK,
        ),
      );

      // T8-T11: the pointer over the link and focus in something of its
      // own: Space is that thing's, and no preview opens.
      const SPACED = "[data-realapp-space]";
      /**
       * Marks what `pick` returns, puts the pointer over the link and focus
       * in the mark; returns the mark's text, or null when there is none.
       */
      const focusUnderHover = async (pick: string) => {
        const got = await wd.run<
          | { text: string; expanded: string | null }
          | { missing: string; at?: string }
        >(
          `document.querySelectorAll(arguments[1]).forEach((e) => e.removeAttribute("data-realapp-space"));
           const link = document.querySelector(arguments[0]);
           if (!link) return { missing: "the link" };
           const el = (() => { ${pick} })();
           if (!el) return { missing: "the element" };
           el.setAttribute("data-realapp-space", "");
           link.dispatchEvent(new PointerEvent("pointerover", { bubbles: true }));
           el.focus();
           if (document.activeElement !== el)
             return { missing: "focus", at: document.activeElement?.outerHTML.slice(0, 120), inert: !!el.closest("[inert]"), editable: el.isContentEditable,
               disabled: 'disabled' in el ? el.disabled : null, connected: el.isConnected,
               visibility: getComputedStyle(el).visibility, display: getComputedStyle(el).display,
               clientRects: el.getClientRects().length, pageVisibility: document.visibilityState };
           return { text: el.value ?? el.textContent ?? "", expanded: el.getAttribute("aria-expanded") };`,
          LINK,
          SPACED,
        );
        if ("missing" in got)
          throw new Error(`no focus under hover: ${JSON.stringify(got)}`);
        return got;
      };
      /**
       * What Space did there, once the page has answered it. Every answer to
       * Space here, a preview included, is made in the page's handling of
       * its key-down and key-up, and drawn in the frame after: so the page is
       * read two frames after it has seen the key let go, which a listener
       * ahead of every other handler records.
       */
      const afterSpace = async () => {
        await wd.run(
          `window.__realappSpaceUp = false;
           window.__realappSpaceSeen = null;
           const up = (e) => {
             if (e.key !== " ") return;
             window.removeEventListener("keyup", up, true);
             window.__realappSpaceUp = true;
             window.__realappSpaceSeen?.();
           };
           window.addEventListener("keyup", up, true);
           return true;`,
        );
        await key(" ", KVK_SPACE);
        return wd.runAsync<{
          previews: number;
          text: string;
          expanded: string | null;
          kept: boolean;
        }>(
          `const done = arguments[arguments.length - 1];
           const read = () => {
             const el = document.querySelector(arguments[1]);
             return {
               previews: document.querySelectorAll(arguments[0]).length,
               text: el?.value ?? el?.textContent ?? "",
               expanded: el?.getAttribute("aria-expanded") ?? null,
               kept: !!el && (document.activeElement === el || el.contains(document.activeElement)),
             };
           };
           const settle = () =>
             requestAnimationFrame(() => requestAnimationFrame(() => done(read())));
           if (window.__realappSpaceUp) settle();
           else window.__realappSpaceSeen = settle;`,
          PREVIEW,
          SPACED,
        );
      };
      /** Takes back the one space typed, so the drafts are as they were. */
      const untype = () =>
        wd.run(
          `const el = document.querySelector(arguments[0]);
           el.focus();
           if ("value" in el) el.setSelectionRange(el.value.length - 1, el.value.length);
           document.execCommand("delete");
           return true;`,
          SPACED,
        );
      const visible = (css: string) =>
        `return [...document.querySelectorAll(${JSON.stringify(css)})].find((e) => e.offsetParent !== null && !e.closest('[role="dialog"]')) ?? null;`;

      // T8: the comment box types the space. Unfolded first, as a person
      // opens it to write.
      const fold = await wd.find(`${COMMENT} [data-testid="composer-fold"]`);
      if (
        fold !== null &&
        (await wd.run<boolean>(
          "return document.querySelector(arguments[0])?.hidden ?? false;",
          `${COMMENT} [data-composer-body]`,
        ))
      )
        await wd.click(fold);
      await wd.until("the comment box", () => wd.find(COMMENT_BOX));
      const box = await focusUnderHover(visible(COMMENT_BOX));
      const boxAfter = await afterSpace();
      expect(boxAfter).toMatchObject({ previews: 0, kept: true });
      expect(boxAfter.text).toBe(`${box?.text} `);
      await untype();

      // An input, the `[[` picker's query (a cmdk combobox), types the space.
      await wd.run(
        "document.querySelector(arguments[0]).focus(); return true;",
        COMMENT_BOX,
      );
      await typeBrackets();
      await wd.until(
        "the picker's query",
        () => wd.find(COMMENT_QUERY),
        30_000,
      );
      const field = await focusUnderHover(visible(COMMENT_QUERY));
      const fieldAfter = await afterSpace();
      expect(fieldAfter).toMatchObject({ previews: 0, kept: true });
      expect(fieldAfter.text).toBe(`${field?.text} `);
      // Esc closes the picker; the box's `[[` is taken back.
      await key("\u001b", KVK_ESCAPE);
      await wd.until("the picker closed", async () =>
        (await wd.find(COMMENT_QUERY)) === null ? true : null,
      );
      await focusUnderHover(visible(COMMENT_BOX));
      await untype();
      await untype();

      // T11 and T16: a focused button presses, here the details arrow.
      const arrow = await focusUnderHover(
        visible(
          `${DETAIL} button[aria-label="Show details"], ${DETAIL} button[aria-label="Hide details"]`,
        ),
      );
      expect(arrow?.expanded).toMatch(/^(true|false)$/);
      const arrowAfter = await afterSpace();
      expect(arrowAfter).toMatchObject({ previews: 0, kept: true });
      expect(arrowAfter.expanded).toBe(
        arrow?.expanded === "true" ? "false" : "true",
      );
      // Pressed back, so the card is as it was.
      await afterSpace();

      // T9: the code editor types the space. A file of its own, opened from
      // the file list, so no file the links name is touched.
      const scratch = path.join(project, "space.rs");
      writeFileSync(scratch, "fn main() {}\n");
      await withLinksDiagnostic(
        wd,
        {
          home: HOME as string,
          paths: [root, project, scratch],
          cardId: card.node_id,
        },
        () => openScratchFile(wd, root, project, scratch),
      );
      // Clicked into, as a person starts typing in it. An earlier run's
      // editor can still be open, laid out and holding the same text, so
      // this run's is found by its path and is the only one marked.
      const editorBox = await wd.until("its editor", async () =>
        (await wd.run<boolean>(
          `document.querySelectorAll("[data-realapp-editor]").forEach((e) => e.removeAttribute("data-realapp-editor"));
           const pane = [...document.querySelectorAll("[data-editor-path]")].find((e) => e.getAttribute("data-editor-path") === arguments[0]);
           const c = pane?.querySelector(".cm-content");
           c?.setAttribute("data-realapp-editor", "");
           return !!c && c.isContentEditable && c.textContent.includes("fn main");`,
          scratch,
        ))
          ? wd.find("[data-realapp-editor]")
          : null,
      );
      scratchTab = await wd.run<string | null>(
        `const t = [...document.querySelectorAll('[data-tab-active="true"][data-tab-kind="editor"]')]
           .find((t) => t.querySelector("[data-tab-activation]")?.getAttribute("title")?.includes("space.rs"));
         return t?.getAttribute("data-tab-id") ?? null;`,
      );
      expect(scratchTab).not.toBeNull();
      await wd.click(editorBox);
      // Opening a file can hand focus back to the file list a moment later:
      // focus is taken once it stays.
      const code = await wd.until("focus kept in the editor", async () => {
        const got = await focusUnderHover(
          `return document.querySelector("[data-realapp-editor]");`,
        ).catch(() => null);
        await new Promise((r) => setTimeout(r, 300));
        const kept = await wd.run<boolean>(
          `return document.activeElement === document.querySelector("[data-realapp-editor]");`,
        );
        return got !== null && kept ? got : null;
      });
      const codeAfter = await afterSpace();
      codeSpaced = true;
      expect(codeAfter).toMatchObject({ previews: 0, kept: true });
      expect(codeAfter.text.length).toBe((code?.text.length ?? 0) + 1);

      // T10: the terminal keeps the key: no preview, focus still in it.
      await wd.click(
        await wd.until("the palette button", async () =>
          (await wd.run<boolean>(
            `const b = [...document.querySelectorAll("button")].find((b) =>
               (b.getAttribute("aria-label") || b.title || b.textContent.trim()) === "Command palette");
             b?.setAttribute("data-realapp-palette", "");
             return b !== undefined;`,
          ))
            ? wd.find("[data-realapp-palette]")
            : null,
        ),
      );
      const palette = await wd.until("the palette", () =>
        wd.find(OPEN_PALETTE),
      );
      await wd.type(palette, "New terminal");
      await wd.until('"New terminal" offered', async () =>
        (await wd.run<boolean>(
          `return [...document.querySelectorAll('[role="option"]')].some((o) => (o.textContent ?? "").includes("New terminal"));`,
        ))
          ? true
          : null,
      );
      const sessions = async () => {
        const said = await wd.invoke("pty_sessions", {});
        if (!("ok" in said)) throw new Error(`pty_sessions: ${said.err}`);
        return (said.ok as { id: number }[]).map((s) => s.id);
      };
      const before = new Set(await sessions());
      await wd.press(RETURN);
      const terminal = await wd.until("the new terminal session", async () => {
        const fresh = (await sessions()).filter((id) => !before.has(id));
        for (const id of fresh) if (!terminals.includes(id)) terminals.push(id);
        return fresh.length === 1 ? fresh[0] : null;
      });
      const typing = `(${terminalTypingSurface.toString()})(${terminal})`;
      await wd.until(
        "the active terminal's visible typing surface",
        () =>
          wd.run<boolean | null>(
            `if (document.querySelector(arguments[0])) return null;
           return ${typing} !== null || null;`,
            OPEN_PALETTE,
          ),
        30_000,
      );
      await focusUnderHover(`return ${typing};`);
      expect(await afterSpace()).toMatchObject({ previews: 0, kept: true });
    } finally {
      // The terminal ends with the test, so no later step types into it.
      for (const id of terminals)
        await wd.invoke("pty_end", { id }).catch(() => undefined);
      if (scratchTab !== null) {
        const tab = scratchTab;
        await wd.run(
          `document.querySelector('[data-tab-id="' + arguments[0] + '"] [data-tab-activation]')?.click();
           return true;`,
          tab,
        );
        if (codeSpaced) {
          // The space is taken back where it was typed: the editor keeps
          // its caret while another tab has focus.
          await wd.until("the scratch editor focused", async () =>
            (await wd.run<boolean>(
              `const c = document.querySelector("[data-realapp-editor]");
               c?.focus();
               return !!c && document.activeElement === c;`,
            ))
              ? true
              : null,
          );
          await wd.press(""); // Backspace
          await wd.until("the space taken back", async () =>
            (await wd.run<string | null>(
              `return document.querySelector("[data-realapp-editor]")?.textContent ?? null;`,
            )) === "fn main() {}"
              ? true
              : null,
          );
        }
        // Undo can leave the tab marked unsaved; Revert drops nothing then.
        await wd.run(
          `document.querySelector('[data-tab-id="' + arguments[0] + '"] button[aria-label="Close tab"]')?.click();
           return true;`,
          tab,
        );
        await wd.until("the scratch tab closed", async () => {
          const left = await wd.run<"asked" | "open" | "gone">(
            `const ask = document.querySelector('[data-testid="close-unsaved-ask"]');
             if (ask) {
               [...ask.querySelectorAll("button")].find((b) => b.textContent.trim() === "Revert")?.click();
               return "asked";
             }
             return document.querySelector('[data-tab-id="' + arguments[0] + '"]') ? "open" : "gone";`,
            tab,
          );
          return left === "gone" ? true : null;
        });
        await wd.run(
          `document.querySelectorAll("[data-realapp-editor]").forEach((e) => e.removeAttribute("data-realapp-editor"));
           return true;`,
        );
      }
      await wd.invoke("plugin:event|emit", {
        event: "hylla://prefs-changed",
        payload: { key: "theme", value: stored ?? "system" },
      });
    }
  }, 420_000);
});
