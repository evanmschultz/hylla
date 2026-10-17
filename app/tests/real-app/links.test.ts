import { execFileSync } from "node:child_process";
import { randomUUID } from "node:crypto";
import { mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import path from "node:path";
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { cliEnv, serveFolder, workWrite } from "../e2e/work-writes";
import { WebDriver } from "./webdriver";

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
 * with the `wdio` feature, running in the background on a data dir and HOME
 * of its own (`lanes.py app <job> --wdio --env HOME=<dir>`). Without that it
 * reports SKIP.
 *
 *   HYLLA_REALAPP_WEBDRIVER  the app's WebDriver, http://127.0.0.1:<port>
 *   HYLLA_REALAPP_DATA_DIR   the app's HYLLA_DATA_DIR, which `hylla serve`
 *                            writes to as the orchestrator
 *   HYLLA_REALAPP_CLI        the `hylla` binary that serves it
 *   HYLLA_REALAPP_HOME       the app's HOME, which its file list opens on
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
/** Where the app writes AppKit's report on a native key. */
const NATIVE_REPORT = path.join(
  tmpdir(),
  `hylla-links-native-${process.pid}.json`,
);
const DETAIL = '[data-testid="kanban-card-detail"]';
const HYLLA_LINK = `${DETAIL} a[data-hylla-ref="card"]`;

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
      const back = await wd
        .until("the board, unfolded", () => wd.find("[data-board-page]"), 2_000)
        .catch(() => null);
      if (back === null) await wd.click(tab);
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

  /** Opens a card from the board and unfolds its details. */
  async function openCard(cardId: string): Promise<void> {
    await showBoard();
    await wd.click(
      await wd.until(
        "the card on the board",
        () => wd.find(`[data-board-card-id="${cardId}"]`),
        30_000,
      ),
    );
    await wd.until("the card open", async () =>
      (await shownCard()) === cardId ? true : null,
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
    const target = workWrite("hylla_card_create", {
      card_id: targetKey,
      author: ORCH,
      column: "backlog",
      title: `Real app link target ${stamp}`,
      body: "Where the link goes.",
    }) as { node_id: string };
    const source = workWrite("hylla_card_create", {
      card_id: `realapp-link-source-${stamp}`,
      author: ORCH,
      column: "backlog",
      title: `Real app link source ${stamp}`,
      body: "Go to [the target](./ref/c1).",
      links: [{ key: "c1", target: { kind: "card", card_id: targetKey } }],
    }) as { node_id: string };

    await openCard(source.node_id);
    expect(await wd.until("the card link", cardLink, 30_000)).toEqual({
      tag: "A",
      name: "the target",
    });
    await shot("links-1-card");

    // The same Markdown in a file: the file list opens on HOME.
    const row = (p: string) => `[role="tree"] [data-fs-path="${p}"]`;
    await wd.click(
      await wd.until("this run's folder", () => wd.find(row(root)), 30_000),
    );
    await wd.click(await wd.until("the file", () => wd.find(row(file))));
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
    workWrite("hylla_card_create", {
      card_id: targetKey,
      author: ORCH,
      column: "backlog",
      title: "Attachments ride the board",
      body: "The rule every file follows.",
    });
    const rule = workWrite("hylla_card_comment", {
      card_key: targetKey,
      author: ORCH,
      body: "A linked file is a pointer, never a copy.",
    }) as { node_id: string };
    const key = `realapp-row-${stamp}`;
    const card = workWrite("hylla_card_create", {
      card_id: key,
      author: ORCH,
      column: "backlog",
      title: `Links: the row under each item ${stamp}`,
      body: "Build the row. See [the rule](./ref/c1).",
      // On the card from the start, so the comment may tag them.
      to: [REVIEWER],
      links: [{ key: "c1", target: { kind: "card", card_id: targetKey } }],
    }) as { node_id: string };
    const comment = workWrite("hylla_card_comment", {
      card_key: key,
      author: "realapp-builder",
      body: `The read refuses a file that changed: see [attachment.rs L540–585](./ref/r1). @${ORCH} please check the size limit.`,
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
    }) as { node_id: string };
    workWrite("hylla_question_ask", {
      card_id: key,
      author: ORCH,
      title: "Same rule as [the other card](./ref/c1)?",
      body: "As [their comment](./ref/m1) says.",
      links: [
        { key: "c1", target: { kind: "card", card_id: targetKey } },
        { key: "m1", target: { kind: "comment", node_id: rule.node_id } },
      ],
    });
    workWrite("hylla_card_outcome", {
      card_key: key,
      author: ORCH,
      body: "Done: [attachment.rs](./ref/f1) holds it.",
      links: [{ key: "f1", target: { kind: "file", path: source } }],
    });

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
        marked: [`@${ORCH}`],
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
    const target = workWrite("hylla_card_create", {
      card_id: targetKey,
      author: ORCH,
      column: "backlog",
      title: `Gone target ${stamp}`,
      body: "Archived soon.",
    }) as { node_id: string };
    const sourceKey = `realapp-gone-source-${stamp}`;
    const source = workWrite("hylla_card_create", {
      card_id: sourceKey,
      author: ORCH,
      column: "backlog",
      title: `Gone source ${stamp}`,
      body: "Go to [the target](./ref/c1) or read [the notes](./ref/f1).",
      links: [
        { key: "c1", target: { kind: "card", card_id: targetKey } },
        { key: "f1", target: { kind: "file", path: notes } },
      ],
    }) as { node_id: string };
    workWrite("hylla_question_ask", {
      card_id: sourceKey,
      author: ORCH,
      title: "Same rule as [the target](./ref/c1)?",
      body: "Asked once.",
      links: [{ key: "c1", target: { kind: "card", card_id: targetKey } }],
    });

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

    // (4) and (2): archived, the target is plain words in the row, and the
    // link in the text says which kind of thing is not on the board.
    workWrite("hylla_card_archive", { card_key: targetKey, author: ORCH });
    await openCard(source.node_id);
    const row = `${DETAIL} ul[aria-label="Links in this card"]`;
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
    const gone = await wd.until(
      "the editor's refusal",
      () =>
        wd.run<{ said: boolean; hidden: boolean } | null>(
          `const a = [...document.querySelectorAll('[role="alert"]')].find((x) => x.textContent.includes("This file is gone or was moved."));
           if (!a) return null;
           const os = [...a.querySelectorAll("*")].find((x) => x.children.length === 0 && x.textContent.includes("os error"));
           return { said: true, hidden: os ? os.closest("[hidden]") !== null : true };`,
        ),
      30_000,
    );
    expect(gone).toEqual({ said: true, hidden: true });
    await shot("fix-5-file-gone");
  }, 240_000);
});
