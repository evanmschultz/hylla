import { type ChildProcess, spawn, spawnSync } from "node:child_process";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import path from "node:path";
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { cliEnv, serveFolder, workWrite, workWrites } from "../e2e/work-writes";
import { WebDriver } from "./webdriver";

/**
 * WHAT THE PERSON WRITES ON THE REAL DESKTOP APP REACHES WHOM THEY PICK
 * (DL-554), and the card says how far it got (DL-439 item 7). The screen is
 * the real WKWebView over real IPC; the session it reaches is the product's
 * own `hylla serve --board-channel`, started here as a long-running child on
 * the app's own data dir, as the orchestrator's session runs it.
 *
 * Opt-in, as every test that opens a window is: it needs a desktop built with
 * the `wdio` feature, running in the background on a data dir of its own
 * (`lanes.py app <job> --wdio`). Without that it reports SKIP. Run it between
 * `lanes.py focus-check <job>` calls.
 *
 *   HYLLA_REALAPP_WEBDRIVER  the app's WebDriver, http://127.0.0.1:<port>
 *   HYLLA_REALAPP_DATA_DIR   the app's HYLLA_DATA_DIR
 *   HYLLA_REALAPP_CLI        the `hylla` binary built from the same tree
 *   HYLLA_REALAPP_SHOTS      where screenshots go (optional; read them)
 *
 * The in-app driver sends keys as synthetic DOM events, which never move
 * focus, so Tab order is read from the page here and pressed for real in the
 * Playwright tier (`tests/e2e/board-send.spec.ts`).
 */

const WEBDRIVER = process.env.HYLLA_REALAPP_WEBDRIVER;
const DATA = process.env.HYLLA_REALAPP_DATA_DIR;
const CLI = process.env.HYLLA_REALAPP_CLI;
const SHOTS = process.env.HYLLA_REALAPP_SHOTS;
const declared =
  WEBDRIVER !== undefined && DATA !== undefined && CLI !== undefined;

const ORCH = "realapp-orchestrator";
const BUILDER = "realapp-builder";
const CHANNEL_METHOD = "notifications/claude/channel";
const POLL_MS = 200;
const WCAG = ["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"];

interface ChannelEvent {
  at: number;
  content: string;
  meta: Record<string, string>;
}

/** The orchestrator's session: the product's serve, watching the board. */
class Channel {
  readonly events: ChannelEvent[] = [];
  private readonly replies = new Map<number, Record<string, unknown>>();
  private nextId = 1;
  private constructor(private readonly child: ChildProcess) {
    let buffered = "";
    child.stdout?.setEncoding("utf8");
    child.stdout?.on("data", (chunk: string) => {
      buffered += chunk;
      for (
        let nl = buffered.indexOf("\n");
        nl >= 0;
        nl = buffered.indexOf("\n")
      ) {
        const line = buffered.slice(0, nl);
        buffered = buffered.slice(nl + 1);
        if (!line.startsWith("{")) continue;
        const msg = JSON.parse(line) as {
          id?: number;
          method?: string;
          params?: { content: string; meta: Record<string, string> };
        };
        if (msg.method === CHANNEL_METHOD && msg.params)
          this.events.push({ at: Date.now(), ...msg.params });
        else if (typeof msg.id === "number") this.replies.set(msg.id, msg);
      }
    });
  }

  static async start(name = ORCH): Promise<Channel> {
    const child = spawn(CLI as string, ["serve", "--board-channel", name], {
      env: cliEnv(),
      cwd: serveFolder(),
      stdio: ["pipe", "pipe", "inherit"],
    });
    const channel = new Channel(child);
    await channel.call("initialize", {
      protocolVersion: "2025-11-25",
      capabilities: {},
      clientInfo: { name: "realapp-board-send", version: "0.1.0" },
    });
    channel.send({ jsonrpc: "2.0", method: "notifications/initialized" });
    return channel;
  }

  private send(msg: unknown): void {
    this.child.stdin?.write(`${JSON.stringify(msg)}\n`);
  }

  /** One request; its reply, or a throw with the server's own error. */
  async call(method: string, params: unknown): Promise<unknown> {
    const id = this.nextId++;
    this.send({ jsonrpc: "2.0", id, method, params });
    const deadline = Date.now() + 60_000;
    while (!this.replies.has(id)) {
      if (Date.now() > deadline) throw new Error(`${method}: no reply in 60s`);
      await new Promise((r) => setTimeout(r, 50));
    }
    const reply = this.replies.get(id) as { error?: unknown; result?: unknown };
    if (reply.error !== undefined)
      throw new Error(`${method} refused: ${JSON.stringify(reply.error)}`);
    return reply.result;
  }

  /** The events about one card. */
  about(cardKey: string): ChannelEvent[] {
    return this.events.filter((e) => e.meta.card_id === cardKey);
  }

  stop(): void {
    this.child.stdin?.end();
    this.child.kill();
  }

  /** Stops the session and waits until its process has ended. */
  async ended(): Promise<void> {
    if (this.child.exitCode !== null || this.child.signalCode !== null) return;
    const gone = new Promise<void>((resolve) =>
      this.child.once("exit", () => resolve()),
    );
    this.stop();
    await gone;
  }
}

/** Polls `check` until it is not null, or throws naming `what`. */
async function until<T>(
  what: string,
  check: () => T | null,
  ms = 30_000,
): Promise<T> {
  const deadline = Date.now() + ms;
  for (;;) {
    const got = check();
    if (got !== null) return got;
    if (Date.now() > deadline) throw new Error(`${what}: not within ${ms} ms`);
    await new Promise((r) => setTimeout(r, 50));
  }
}

function settingsSet(key: string, value: unknown): void {
  const set = spawnSync(
    CLI as string,
    ["settings", "set", key, JSON.stringify(value)],
    { env: cliEnv(), cwd: serveFolder(), encoding: "utf8", timeout: 60_000 },
  );
  if (set.status !== 0)
    throw new Error(`settings set ${key}: ${set.stderr ?? ""}`);
}

describe.skipIf(!declared)(
  "sending from the board on the real desktop app",
  () => {
    let wd: WebDriver;
    let channel: Channel;
    const stamp = Date.now().toString(36);
    /** Send to event, per kind, in ms: shown, never gated (DL-546 item 4). */
    const timings: Record<string, number> = {};

    async function shot(name: string): Promise<void> {
      if (!SHOTS) return;
      mkdirSync(SHOTS, { recursive: true });
      writeFileSync(path.join(SHOTS, `${name}.png`), await wd.screenshot());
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
       window.axe.run(document.querySelector(arguments[0]), { runOnly: { type: "tag", values: arguments[1] } })
         .then((r) => done(r.violations.map((v) => ({ id: v.id, nodes: v.nodes.map((n) => n.html) }))))
         .catch((e) => done([{ id: "axe failed", nodes: [String(e)] }]));`,
        selector,
        WCAG,
      );
    }

    /** Marks the first element `script` finds with `attr` and returns it. */
    async function mark(
      what: string,
      script: string,
      ...args: unknown[]
    ): Promise<string> {
      const attr = `data-realapp-${what.replace(/[^a-z]/gi, "-").toLowerCase()}`;
      return wd.until(what, () =>
        wd
          .run<boolean>(
            `document.querySelector("[${attr}]")?.removeAttribute("${attr}");
           const el = (() => { ${script} })();
           el?.setAttribute("${attr}", "");
           return el != null;`,
            ...args,
          )
          .then((found) => (found ? wd.find(`[${attr}]`) : null)),
      );
    }

    /**
     * Whom a form's "To" row addresses, in order: its chips, or, where a
     * narrow window folds the row to one button, the names it carries. Null
     * where shown chips disagree with the row.
     */
    const chips = (form: string) =>
      wd.run<string[] | null>(
        `const to = document.querySelector(arguments[0] + " [data-composer-to]");
         if (!to) return [];
         const names = JSON.parse(to.getAttribute("data-recipients") ?? "[]");
         const shown = [...to.querySelectorAll("[data-recipient]")].map((c) => c.getAttribute("data-recipient"));
         const folded = to.hasAttribute("data-composer-to-folded");
         return JSON.stringify(folded ? [] : names) === JSON.stringify(shown) ? names : null;`,
        `[data-testid="${form}"]`,
      );

    /** One entry's delivery lines, by its words. */
    const delivery = (words: string) =>
      wd.run<string[] | null>(
        `const e = [...document.querySelectorAll('[data-testid="kanban-card-detail"] [data-entry-id]')]
         .find((x) => (x.textContent ?? "").includes(arguments[0]));
       return e ? [...e.querySelectorAll("[data-delivery-state]")].map((l) => l.textContent.trim()) : null;`,
        words,
      );

    /** Everyone one entry's delivery lines are about, whatever their state. */
    const deliveredNames = (words: string) =>
      wd.run<string[]>(
        `const e = [...document.querySelectorAll('[data-testid="kanban-card-detail"] [data-entry-id]')]
         .find((x) => (x.textContent ?? "").includes(arguments[0]));
       return e ? [...e.querySelectorAll("[data-delivery-state]")].flatMap((l) => JSON.parse(l.getAttribute("data-delivery-names") ?? "[]")) : [];`,
        words,
      );

    /** Polls until one entry's delivery lines name both the orchestrator and the builder. */
    const bothNamed = (words: string) =>
      wd.until("both named", async () => {
        const names = await deliveredNames(words);
        return names.includes(ORCH) && names.includes(BUILDER) ? true : null;
      });

    /**
     * The board itself, as a person reaches it: a card left open is gone back
     * from, card by card (‹ is history back, DL-607), and a search left open
     * is closed, so the header's row is whole.
     */
    async function showBoard(): Promise<void> {
      const shownCard = () =>
        wd.run<string | null>(
          `return document.querySelector('[data-testid="kanban-card-detail"]')?.dataset.cardId ?? null;`,
        );
      for (let id = await shownCard(); id !== null; id = await shownCard()) {
        await wd.click(
          await wd.until("Back", () =>
            wd.find('[data-testid="kanban-card-back"]'),
          ),
        );
        const was = id;
        await wd.until("that card gone back from", async () =>
          (await shownCard()) !== was ? true : null,
        );
      }
      const search = await wd.find('[data-testid="kanban-search-close"]');
      if (search) await wd.click(search);
      if (await wd.find("[data-board-page]")) return;
      const tab = await wd.hyllaTab("Board");
      if (!(await wd.find("[data-board-page]"))) await wd.click(tab);
      await wd.until("the board in the page", () =>
        wd.find("[data-board-page]"),
      );
    }

    /**
     * Opens the card and its box, `form` the box the card shows once read
     * whole: the comment box, or the reply box of a card with an open
     * question. A card read between its writes shows a comment box, and the
     * question's arrival then swaps it for the reply box (`replyTarget`), so
     * a card with a question opens only once the board shows that question,
     * and the fold is looked for only inside the box expected.
     */
    async function openCard(
      id: string,
      form: "kanban-comment-form" | "kanban-answer-form",
    ): Promise<void> {
      const asks = form === "kanban-answer-form";
      await showBoard();
      const card = `[data-board-card-id="${id}"]${asks ? ":has([data-open-questions])" : ""}`;
      const opener = await wd.until(
        asks
          ? "the card and its question on the board"
          : "the card on the board",
        () => wd.find(card),
        30_000,
      );
      await wd.run(
        `document.querySelector(arguments[0])?.scrollIntoView({ block: "center" });`,
        card,
      );
      await wd.click(opener);
      await wd.until("the card open", () =>
        wd.find('[data-testid="kanban-card-detail"]'),
      );
      const staleActions = await wd.run<boolean>(`
        const p = document.querySelector('[data-testid="kanban-card-detail"]');
        return !!p?.querySelector('[data-testid="kanban-thread-stale"]') &&
          !!p.querySelector('[data-respond][aria-disabled="true"]');
      `);
      if (staleActions) await shot("respond-stale-disabled");
      await wd.until("the whole thread ready", () =>
        wd.run<boolean | null>(`
        const p = document.querySelector('[data-testid="kanban-card-detail"]');
        return p && !p.querySelector('[data-testid="kanban-thread-loading"], [data-testid="kanban-thread-stale"]') ? true : null;
      `),
      );
      // Its box opens folded (DL-605 item 3): opened, as the person opens it
      // to write.
      const fold = `[data-testid="kanban-card-detail"] [data-testid="${form}"] [data-testid="composer-fold"]`;
      const folded = await wd.until(`the ${form} fold`, () => wd.find(fold));
      if (
        (await wd.run<string | null>(
          `return document.querySelector(arguments[0])?.getAttribute("aria-expanded") ?? null;`,
          fold,
        )) === "false"
      )
        await wd.click(folded);
      await wd.until("the box open", async () =>
        (await wd.run<string | null>(
          `return document.querySelector(arguments[0])?.getAttribute("aria-expanded") ?? null;`,
          fold,
        )) === "true"
          ? true
          : null,
      );
    }

    /** Types into a form's box and presses its Send; returns when it was pressed. */
    async function send(form: string, text: string): Promise<number> {
      const box = await wd.until(`the ${form} box`, () =>
        wd.find(`[data-testid="${form}"] textarea`),
      );
      await wd.type(box, text);
      await wd.until("the typed text", async () =>
        (await wd.run<string | null>(
          `return document.querySelector(arguments[0])?.value ?? null;`,
          `[data-testid="${form}"] textarea`,
        )) === text
          ? true
          : null,
      );
      const button = await wd.until("Send ready", () =>
        wd.find(
          `[data-testid="${form}"] button[type="submit"]:not([aria-disabled="true"])`,
        ),
      );
      const pressed = Date.now();
      await wd.click(button);
      return pressed;
    }

    /**
     * The comment box addressed to the orchestrator alone. The orchestrator's
     * cards name no one, so a reply starts with the card's author ticked
     * (card 98ade94c item 4, as the developer ruled it).
     */
    async function startsWithOrchestrator(): Promise<void> {
      await wd.until("the author's chip", async () =>
        JSON.stringify(await chips("kanban-comment-form")) ===
        JSON.stringify([ORCH])
          ? true
          : null,
      );
    }

    /** A card the orchestrator made, which the builder then commented on. */
    function mint(what: string): { key: string; id: string } {
      const key = `realapp-send-${what}-${stamp}`;
      const card = workWrite("hylla_card_create", {
        card_id: key,
        author: ORCH,
        column: "backlog",
        title: `Real app send ${what}`,
        body: "Minted by board-send.test.ts.",
      }) as { node_id: string };
      workWrites(
        [
          [
            "hylla_card_comment",
            { card_id: key, agent_id: BUILDER, body: "Built it." },
          ],
        ],
        { cardKey: key, agentId: BUILDER },
      );
      return { key, id: card.node_id };
    }

    beforeAll(async () => {
      process.env.HYLLA_WORK_DB = path.join(DATA as string, "work.db");
      process.env.HYLLA_E2E_HYLLA_BIN = CLI;
      settingsSet("board.recipients", { default: [ORCH] });
      settingsSet("board.channel", { poll_interval_ms: POLL_MS });
      channel = await Channel.start();
      wd = await WebDriver.open(WEBDRIVER as string);
      await wd.until("the IPC bridge in the page", async () =>
        (await wd.run<boolean>(
          "return typeof window.__TAURI_INTERNALS__?.invoke === 'function'",
        ))
          ? true
          : null,
      );
    }, 120_000);

    afterAll(async () => {
      channel?.stop();
      await wd?.close();
      // Shown, never gated.
      console.log(`send-to-event ms: ${JSON.stringify(timings)}`);
    });

    it("keeps an uncertain comment while its thread read is held and recovers on release", async () => {
      const card = mint("uncertain-retry");
      await openCard(card.id, "kanban-comment-form");
      const before = await wd.invoke("hylla_board_sync_settings");
      if (!("ok" in before)) throw new Error(JSON.stringify(before));
      const declaration = before.ok as Record<string, unknown>;
      const text = `Native lost confirmation ${stamp} 界🙂`;
      const originalLimits = await wd.invoke("hylla_attachment_limits_get");
      if (!("ok" in originalLimits) || originalLimits.ok === null)
        throw new Error(JSON.stringify(originalLimits));
      const approveFixtureSetting = async (tool: string, value: unknown) => {
        console.log(Date.now(), "refused-retry stage: propose", tool);
        const result = (await channel.call("tools/call", {
          name: tool,
          arguments: value,
        })) as {
          content?: { text?: string }[];
          structuredContent?: Record<string, unknown>;
        };
        const proposal =
          result.structuredContent ??
          JSON.parse(result.content?.[0]?.text ?? "null");
        expect(proposal).toMatchObject({
          status: "waiting_for_approval",
          applied: false,
        });
        if (
          typeof proposal.card_node_id !== "string" ||
          typeof proposal.question_id !== "string"
        )
          throw new Error(JSON.stringify(proposal));
        const approved = await wd.invoke("hylla_card_answer", {
          request: {
            card_id: proposal.card_node_id,
            question_id: proposal.question_id,
            decision: "approve",
            text: "Approve this owned fixture setting.",
            to: [ORCH],
          },
        });
        if (!("ok" in approved)) throw new Error(JSON.stringify(approved));
        expect(approved.ok).toHaveProperty("answer_id");
        console.log(Date.now(), "refused-retry stage: approved", tool);
        const read = await wd.invoke("hylla_kanban_card", {
          cardId: proposal.card_node_id,
        });
        if (!("ok" in read)) throw new Error(JSON.stringify(read));
        expect(JSON.stringify(read.ok)).toContain('"approved":true');
        console.log(
          Date.now(),
          "refused-retry stage: decision read back",
          tool,
        );
      };
      const setSync = async (value: Record<string, unknown>) => {
        await approveFixtureSetting("hylla_settings_board_sync_set", value);
        const read = await wd.invoke("hylla_board_sync_settings");
        expect(read).toEqual({ ok: value });
      };
      const setLimits = async (value: unknown) => {
        await approveFixtureSetting(
          "hylla_settings_attachment_limits_set",
          value,
        );
        expect(await wd.invoke("hylla_attachment_limits_get")).toEqual({
          ok: value,
        });
        console.log(Date.now(), "refused-retry stage: limit read back");
      };
      const folder = await wd.invoke("workspace_current_dir");
      if (!("ok" in folder) || typeof folder.ok !== "string")
        throw new Error(JSON.stringify(folder));
      mkdirSync(path.join(folder.ok, ".git"), { recursive: true });
      await wd.until("owned attachment project", async () => {
        await wd.run("window.dispatchEvent(new Event('focus')); return true;");
        const project = await wd.invoke("hylla_open_project");
        return "ok" in project && project.ok !== null ? true : null;
      });
      const failures: unknown[] = [];
      const originalSize = await wd.size();
      try {
        await setLimits({ max_bytes: 1_048_576 });
        await wd.run(`
        const file = new File([new Uint8Array([137,80,78,71,13,10,26,10,1,2,3,4])], 'retry-native.png', { type: 'image/png' });
        const event = new Event('paste', { bubbles: true, cancelable: true });
        Object.defineProperty(event, 'clipboardData', { value: { files: [file], types: ['Files'] } });
        document.querySelector('[data-testid="kanban-comment-form"] textarea').dispatchEvent(event);
        return true;
      `);
        await wd.until("uploaded attachment", async () =>
          (
            await wd.run<string>(
              "return document.querySelector('[data-testid=kanban-comment-form]')?.textContent ?? ''",
            )
          ).includes("retry-native.png")
            ? true
            : null,
        );
        await setSync({ ...declaration, comment_timeout_ms: 100 });
        const armed = await wd.runAsync<{ ok?: boolean; error?: string }>(
          `
          const card = arguments[0], done = arguments[arguments.length - 1];
          const core = window.__TAURI_INTERNALS__;
          let listener;
          const timer = setTimeout(() => done({ error: 'native fault arm was not acknowledged' }), 5000);
          const handler = core.transformCallback(async (event) => {
            if (event.payload !== card) return;
            clearTimeout(timer);
            if (listener !== undefined) await core.invoke('plugin:event|unlisten', { event: 'wdio-comment-confirmation-armed', eventId: listener });
            done({ ok: true });
          });
          core.invoke('plugin:event|listen', { event: 'wdio-comment-confirmation-armed', target: { kind: 'Any' }, handler })
            .then(async (id) => {
              listener = id;
              await core.invoke('plugin:event|emit', { event: 'wdio-hold-comment-confirmation', payload: card });
            }).catch((error) => { clearTimeout(timer); done({ error: String(error) }); });
        `,
          card.id,
        );
        expect(armed).toEqual({ ok: true });
        console.log(Date.now(), "refused-retry stage: armed");
        await send("kanban-comment-form", text);
        const event = await until(
          "the real committed comment event",
          () =>
            channel
              .about(card.key)
              .find((entry) => entry.content.includes(text)) ?? null,
        );
        const persisted = await channel.call("tools/call", {
          name: "hylla_board_entry_get",
          arguments: { entry_id: event.meta.item_id },
        });
        expect(JSON.stringify(persisted)).toContain(text);
        console.log(Date.now(), "refused-retry stage: persisted");
        await wd.until("uncertain native response", async () =>
          (
            await wd.run<string>(
              "return document.querySelector('[data-testid=kanban-comment-form]')?.textContent ?? ''",
            )
          ).includes("No reply yet")
            ? true
            : null,
        );
        const heldAt = Date.now();
        const held = await wd.until(
          "uncertain comment waits for its held thread",
          async () =>
            wd.run<{ words: string; stale: string; held: boolean } | null>(`
            const form = document.querySelector('[data-testid="kanban-comment-form"]');
            const button = form?.querySelector('button[type="submit"]');
            const stale = document.querySelector('[data-testid="kanban-thread-stale"]')?.textContent;
            if (!stale || !form?.textContent.includes('No reply yet')) return null;
            return { words: form.querySelector('textarea')?.value, stale,
              held: button?.disabled === true || button?.getAttribute('aria-disabled') === 'true' };
          `),
        );
        expect(held.words).toBe(text);
        expect(held.held).toBe(true);
        expect(held.stale).toContain("Sending waits");
        console.log("held-thread observation", {
          elapsedMs: Date.now() - heldAt,
          ...held,
        });
        await shot("send-held-thread-before-release");
        for (const [width, height] of [
          [originalSize.width, originalSize.height],
          [360, 640],
          [640, 360],
        ]) {
          await wd.setSize(width, height);
          const actualSize = await wd.size();
          console.log("held-thread viewport", {
            requested: { width, height },
            actualSize,
          });
          await wd.until("requested page viewport arrives", async () => {
            const viewport = await wd.run<{ width: number; height: number }>(
              "return { width: innerWidth, height: innerHeight }",
            );
            return viewport.width === width && viewport.height === height
              ? true
              : null;
          });
          await wd.until("held guidance layout settles", async () => {
            const before = await wd.run<string>(
              "return document.querySelector('[data-testid=kanban-comment-form]')?.getBoundingClientRect().toJSON ? JSON.stringify(document.querySelector('[data-testid=kanban-comment-form]').getBoundingClientRect().toJSON()) : ''",
            );
            await new Promise((resolve) => setTimeout(resolve, 250));
            const after = await wd.run<string>(
              "return JSON.stringify(document.querySelector('[data-testid=kanban-comment-form]')?.getBoundingClientRect().toJSON())",
            );
            return before === after && before !== "" ? true : null;
          });
          await shot(`send-held-thread-${width}x${height}`);
          const guidance = await wd.run<
            { text: string; visibleLines: number }[]
          >(`
          const form = document.querySelector('[data-testid="kanban-comment-form"]');
          const paragraphs = [...(form?.querySelectorAll('[role="alert"] [data-slot="alert-description"]') ?? [])];
          return paragraphs.map(p => {
            const range = document.createRange();
            const sentence = [...p.childNodes].find(node =>
              node.nodeType === Node.TEXT_NODE && node.textContent?.includes('Hylla cannot tell if it was saved.')
            );
            if (!sentence) return { text: p.textContent ?? '', visibleLines: 0 };
            range.selectNodeContents(sentence);
            const lines = [...range.getClientRects()];
            const visibleLines = lines.filter(line => {
              let left = Math.max(0, line.left), right = Math.min(innerWidth, line.right);
              let top = Math.max(0, line.top), bottom = Math.min(innerHeight, line.bottom);
              for (let node = p; node; node = node.parentElement) {
                const style = getComputedStyle(node), rect = node.getBoundingClientRect();
                if (/(hidden|clip|auto|scroll)/.test(style.overflowX)) {
                  left = Math.max(left, rect.left + node.clientLeft);
                  right = Math.min(right, rect.left + node.clientLeft + node.clientWidth);
                }
                if (/(hidden|clip|auto|scroll)/.test(style.overflowY)) {
                  top = Math.max(top, rect.top + node.clientTop);
                  bottom = Math.min(bottom, rect.top + node.clientTop + node.clientHeight);
                }
              }
              return right > left && bottom - top >= line.height - 1;
            }).length;
            return { text: p.textContent ?? '', visibleLines };
          });
        `);
          console.log("held-thread guidance visibility", guidance);
          expect(
            guidance.some((p) => p.text.trim() !== "" && p.visibleLines > 0),
          ).toBe(true);
          expect(await axe('[data-testid="kanban-comment-form"]')).toEqual([]);
          const reachable = await wd.run<boolean>(`
            const button = document.querySelector('[data-testid="kanban-comment-form"] button[type="submit"]');
            if (!button) return false;
            button.scrollIntoView({ block: 'center', behavior: 'instant' });
            const rect = button.getBoundingClientRect();
            return rect.top >= 0 && rect.bottom <= innerHeight &&
              button.contains(document.elementFromPoint(rect.left + rect.width / 2, rect.top + rect.height / 2));
          `);
          expect(reachable).toBe(true);
          await shot(`send-held-thread-send-reachable-${width}x${height}`);
        }
        await wd.setSize(originalSize.width, originalSize.height);
        expect(
          channel
            .about(card.key)
            .filter((entry) => entry.content.includes(text)),
        ).toHaveLength(1);
        const releasedAt = Date.now();
        const released = await wd.invoke("plugin:event|emit", {
          event: "wdio-release-comment-confirmation",
          payload: null,
        });
        if ("err" in released) throw new Error(JSON.stringify(released));
        await wd.until(
          "explicit release confirms the saved comment",
          async () =>
            (await wd.run<string | null>(
              "return document.querySelector('[data-testid=kanban-comment-form] textarea')?.value ?? null",
            )) === ""
              ? true
              : null,
        );
        console.log("held-thread recovery", {
          elapsedMs: Date.now() - releasedAt,
        });
        await shot("send-held-thread-after-release");
      } catch (error) {
        await shot("send-refused-retry-failure");
        console.log(
          "refused-retry failure state",
          await wd.run(`
          const form = document.querySelector('[data-testid="kanban-comment-form"]');
          return {
            text: form?.textContent ?? null,
            words: form?.querySelector('textarea')?.value ?? null,
            alerts: [...(form?.querySelectorAll('[role="alert"]') ?? [])].map((a) => a.textContent),
            files: form?.querySelector('[data-testid="kanban-comment-files"]')?.textContent ?? null,
          };
        `),
        );
        failures.push(error);
      } finally {
        for (const cleanup of [
          () => wd.setSize(originalSize.width, originalSize.height),
          () => setSync(declaration),
          () => setLimits(originalLimits.ok),
          async () => {
            const released = await wd.invoke("plugin:event|emit", {
              event: "wdio-release-comment-confirmation",
              payload: null,
            });
            if ("err" in released) throw new Error(JSON.stringify(released));
          },
        ]) {
          try {
            await cleanup();
          } catch (error) {
            failures.push(error);
          }
        }
      }
      if (failures.length > 0)
        throw new AggregateError(
          failures,
          "Held-thread case or cleanup failed",
        );
      await wd.until(
        "saved native confirmation clears the retained text",
        async () =>
          (await wd.run<string | null>(
            "return document.querySelector('[data-testid=kanban-comment-form] textarea')?.value ?? null",
          )) === ""
            ? true
            : null,
      );
    }, 180_000);

    it.each([
      true,
      false,
    ])("recovers a failed held-thread read without another write or reopening; isolated=%s", async (isolated) => {
      const card = mint(`failed-thread-${isolated}`);
      await openCard(card.id, "kanban-comment-form");
      if (isolated) await channel.ended();
      try {
        const armed = await wd.runAsync<{ ok?: boolean; error?: string }>(
          `
        const card = arguments[0], done = arguments[arguments.length - 1];
        const core = window.__TAURI_INTERNALS__;
        window.__failedThreadRead = null;
        const failedHandler = core.transformCallback(event => {
          if (event.payload === card) window.__failedThreadRead = card;
        });
        let armListener;
        const timer = setTimeout(() => done({ error: 'card-read fault arm not acknowledged' }), 5000);
        const armHandler = core.transformCallback(async event => {
          if (event.payload !== card) return;
          clearTimeout(timer);
          await core.invoke('plugin:event|unlisten', { event: 'wdio-card-read-failure-armed', eventId: armListener });
          done({ ok: true });
        });
        core.invoke('plugin:event|listen', { event: 'wdio-card-read-failed', target: { kind: 'Any' }, handler: failedHandler })
          .then(id => {
            window.__failedThreadListener = id;
            return core.invoke('plugin:event|listen', { event: 'wdio-card-read-failure-armed', target: { kind: 'Any' }, handler: armHandler });
          }).then(async id => {
            armListener = id;
            await core.invoke('plugin:event|emit', { event: 'wdio-fail-next-card-read', payload: card });
          }).catch(error => { clearTimeout(timer); done({ error: String(error) }); });
      `,
          card.id,
        );
        expect(armed).toEqual({ ok: true });
        const text = `Held thread retry ${stamp}`;
        try {
          workWrites(
            [
              [
                "hylla_card_comment",
                { card_id: card.key, agent_id: BUILDER, body: text },
              ],
            ],
            { cardKey: card.key, agentId: BUILDER },
          );
          await wd.until("native card-read rejection observed", async () =>
            (await wd.run<string | null>(
              "return window.__failedThreadRead",
            )) === card.id
              ? true
              : null,
          );
          const markAtFailure = await wd.invoke("hylla_kanban_board_mark");
          if (!("ok" in markAtFailure))
            throw new Error(JSON.stringify(markAtFailure));
          console.log("failed-thread mark after rejection", markAtFailure.ok);
          await wd.until("held thread recovers without a new write", async () =>
            wd
              .run<boolean>(
                `
            return !document.querySelector('[data-testid="kanban-thread-stale"]') &&
              document.body.textContent.includes(arguments[0]);
          `,
                text,
              )
              .then((ok) => (ok ? true : null)),
          );
          const markAtRecovery = await wd.invoke("hylla_kanban_board_mark");
          if (!("ok" in markAtRecovery))
            throw new Error(JSON.stringify(markAtRecovery));
          console.log("failed-thread mark at recovery", {
            isolated,
            mark: markAtRecovery.ok,
          });
          if (isolated) expect(markAtRecovery.ok).toEqual(markAtFailure.ok);
          await shot(`send-failed-thread-recovered-${isolated}`);
        } finally {
          const cleanup = await wd.runAsync(`
          const done = arguments[arguments.length - 1];
          window.__TAURI_INTERNALS__.invoke('plugin:event|unlisten', {
            event: 'wdio-card-read-failed', eventId: window.__failedThreadListener
          }).then(() => done(true), error => done({ error: String(error) }));
        `);
          expect(cleanup).toBe(true);
        }
      } finally {
        if (isolated) {
          channel = await Channel.start();
          const live = await channel.call("tools/list", {});
          expect(live).toHaveProperty("tools");
        }
      }
    }, 180_000);

    it("keeps a real draft clash whole in narrow layouts", async () => {
      const card = mint("draft-clash");
      await openCard(card.id, "kanban-comment-form");
      const originalSize = await wd.size();
      const mine = `Local draft ${stamp}`;
      const theirs = `Other device draft ${stamp}. Keep these words distinct from the local text. Read both choices before replacing either draft.`;
      try {
        const box = await wd.until("comment box", () =>
          wd.find('[data-testid="kanban-comment-form"] textarea'),
        );
        await wd.type(box, mine);
        const saved = await wd.until("local draft persisted", async () => {
          const read = await wd.invoke("hylla_draft_get", {
            request: { card_id: card.id },
          });
          if (!("ok" in read)) throw new Error(JSON.stringify(read));
          const draft = read.ok as { text?: string; version?: string } | null;
          return draft?.text === mine && typeof draft.version === "string"
            ? draft
            : null;
        });
        const localChanged = `${mine} with newer local words`;
        await wd.type(box, " with newer local words");
        const replaced = await wd.invoke("hylla_draft_save", {
          request: {
            card_id: card.id,
            text: theirs,
            to: [ORCH],
            links: [],
            base: saved.version,
          },
        });
        expect(replaced).toMatchObject({
          ok: { outcome: "saved", draft: { text: theirs } },
        });
        await wd.until("real draft conflict", () =>
          wd.find('[data-testid="draft-clash"]'),
        );
        for (const [width, height] of [
          [360, 640],
          [640, 360],
        ]) {
          await wd.setSize(width, height);
          await wd.until("draft clash viewport settles", async () => {
            const size = await wd.run<{ width: number; height: number }>(
              "return { width: innerWidth, height: innerHeight }",
            );
            return size.width === width && size.height === height ? true : null;
          });
          await wd.until("draft clash is not internally capped", async () =>
            wd
              .run<boolean>(`
            const clash = document.querySelector('[data-testid="draft-clash"]');
            const edge = clash?.closest('[data-composer-said-edge]');
            return !!clash && !!edge && edge.style.maxHeight === '';
          `)
              .then((ok) => (ok ? true : null)),
          );
          expect(
            await wd.run<string>(
              "return document.querySelector('[data-testid=draft-clash] blockquote')?.textContent ?? ''",
            ),
          ).toBe(theirs);
          for (const words of ["Keep my text", "Use the other device's text"]) {
            const reachable = await wd.run<boolean>(
              `
              const clash = document.querySelector('[data-testid="draft-clash"]');
              const button = [...(clash?.querySelectorAll('button') ?? [])].find(b => b.textContent.trim() === arguments[0]);
              if (!button) return false;
              button.scrollIntoView({ block: 'center', behavior: 'instant' });
              const rect = button.getBoundingClientRect();
              return rect.top >= 0 && rect.bottom <= innerHeight && button.contains(document.elementFromPoint(rect.left + rect.width / 2, rect.top + rect.height / 2));
            `,
              words,
            );
            expect(reachable).toBe(true);
          }
          await shot(`draft-clash-${width}x${height}`);
          expect(await axe('[data-testid="kanban-comment-form"]')).toEqual([]);
        }
        expect(
          await wd.run<string>(
            "return document.querySelector('[data-testid=kanban-comment-form] textarea')?.value ?? ''",
          ),
        ).toBe(localChanged);
      } finally {
        await wd.setSize(originalSize.width, originalSize.height);
      }
    }, 180_000);

    it("starts the comment box at the card's own recipients, and the card says Delivered, then Received once acknowledged", async () => {
      const card = mint("comment");
      await openCard(card.id, "kanban-comment-form");
      // The orchestrator's card names no one, so a reply starts with its
      // author ticked (card 98ade94c item 4).
      await startsWithOrchestrator();
      await shot("send-1-to-chip");

      const TEXT = `Does this reach you? ${stamp}`;
      const pressed = await send("kanban-comment-form", TEXT);
      const event = await until(
        "the comment's channel event",
        () =>
          channel.about(card.key).find((e) => e.content.includes(TEXT)) ?? null,
      );
      timings.comment = event.at - pressed;
      expect(event.meta).toMatchObject({
        kind: "comment",
        card_id: card.key,
        to: ORCH,
      });
      expect(event.meta.item_id).toBeTruthy();

      await wd.until("Delivered", async () =>
        JSON.stringify(await delivery(TEXT)) ===
        JSON.stringify([`Delivered to ${ORCH}`])
          ? true
          : null,
      );
      await shot("send-2-delivered");

      await channel.call("tools/call", {
        name: "hylla_card_ack",
        arguments: { card_key: card.key, item_id: event.meta.item_id },
      });
      await wd.until("Received", async () =>
        JSON.stringify(await delivery(TEXT)) ===
        JSON.stringify([`Received by ${ORCH}`])
          ? true
          : null,
      );
      await shot("send-3-received");
      // The times, on request.
      await wd.click(
        await mark(
          "the delivery times arrow",
          `const e = [...document.querySelectorAll('[data-testid="kanban-card-detail"] [data-entry-id]')]
           .find((x) => (x.textContent ?? "").includes(arguments[0]));
         return e?.querySelector('[data-testid="delivery"] button');`,
          TEXT,
        ),
      );
      await wd.until("the times", async () =>
        (await wd.run<number>(
          `const e = [...document.querySelectorAll('[data-testid="kanban-card-detail"] [data-entry-id]')]
           .find((x) => (x.textContent ?? "").includes(arguments[0]));
         return e?.querySelectorAll('[data-testid="delivery"] time').length ?? 0;`,
          TEXT,
        )) === 3
          ? true
          : null,
      );
      await shot("send-3b-received-times");
      expect(await axe('[data-testid="kanban-card-detail"]')).toEqual([]);
      // One comment, one event: nothing else on this card was addressed here.
      expect(channel.about(card.key)).toHaveLength(1);
    }, 180_000);

    it("sends a typed @name as plain text, refusing nothing and reaching no one it names, never even a session whose name it starts with (DL-681 item 2)", async () => {
      // A second session whose name is the first part of what is typed.
      const short = `realapp-valv${stamp}`;
      const other = await Channel.start(short);
      try {
        const card = mint("accent");
        await openCard(card.id, "kanban-comment-form");
        await startsWithOrchestrator();
        const inThread = (text: string) =>
          wd.until(`"${text}" in the thread`, () =>
            wd.run<boolean | null>(
              `return [...document.querySelectorAll('[data-testid="kanban-card-detail"] [data-entry-id]')]
                 .some((x) => (x.textContent ?? "").includes(arguments[0])) || null;`,
              text,
            ),
          );
        const TEXT = `@${short}é ping, mail me@example.com`;
        await send("kanban-comment-form", TEXT);
        await inThread(TEXT);
        expect(
          await wd.run<string | null>(
            `return document.querySelector('[data-testid="kanban-comment-form"] [role="alert"]')?.textContent ?? null;`,
          ),
        ).toBeNull();
        // Shown as typed: no name in it is marked as a mention.
        expect(
          await wd.run<number>(
            `const e = [...document.querySelectorAll('[data-testid="kanban-card-detail"] [data-entry-id]')]
               .find((x) => (x.textContent ?? "").includes(arguments[0]));
             return e?.querySelectorAll("[data-at-name]").length ?? -1;`,
            TEXT,
          ),
        ).toBe(0);
        await shot("send-accent-plain-text");
        expect(await axe('[data-testid="kanban-card-detail"]')).toEqual([]);
        // Nothing reached the session whose name it starts with.
        await new Promise((r) => setTimeout(r, 4 * POLL_MS));
        expect(other.about(card.key)).toEqual([]);

        // The list of who may be picked stays inside the window, clear of its
        // edge: from Add, or from the one button a narrow pane folds the row to.
        // Radix opens it on the pointer's press, which the driver's click does
        // not send: pressed in the page, as a mouse presses it.
        await wd.until("Add", () =>
          wd.run<boolean | null>(
            `const b = document.querySelector('[data-testid="kanban-comment-form"] [data-testid="composer-to-add"], [data-testid="kanban-comment-form"] [data-testid="composer-to-folded"]');
             b?.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true, cancelable: true, button: 0, pointerType: "mouse" }));
             return b ? true : null;`,
          ),
        );
        const room = await wd.until("the menu", () =>
          wd.run<number | null>(
            `const m = document.querySelector('[role="menu"]');
             return m ? window.innerWidth - m.getBoundingClientRect().right : null;`,
          ),
        );
        await shot("send-accent-add-menu");
        expect(room).toBeGreaterThanOrEqual(8);
        await wd.run(
          `document.querySelector('[role="menu"]')?.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true })); return true;`,
        );
        await wd.until("the menu closed", async () =>
          (await wd.run<boolean>(
            `return document.querySelector('[role="menu"]') === null;`,
          ))
            ? true
            : null,
        );
      } finally {
        other.stop();
      }
    }, 180_000);

    it("Respond addresses one, Respond all the others who wrote, and the Tab order runs entry, Respond, then each chip's ×, Add and the box", async () => {
      const card = mint("respond");
      await openCard(card.id, "kanban-comment-form");
      const built = `[...document.querySelectorAll('[data-testid="kanban-card-detail"] [data-entry-id]')].find((x) => (x.textContent ?? "").includes("Built it."))`;

      await mark(
        "Respond",
        `return ${built}?.querySelector('button[aria-label="Respond to ${BUILDER}"]');`,
      );
      // Pressed in the page, not with the driver's Element Click: that focuses
      // the element it clicked AFTER the click (tauri-plugin-wdio-webdriver
      // 1.4.0, `click_element`), which would undo the app's own move of focus
      // into the box.
      await wd.run(
        `document.querySelector("[data-realapp-respond]").click(); return true;`,
      );
      await wd.until("one chip", async () =>
        JSON.stringify(await chips("kanban-comment-form")) ===
        JSON.stringify([BUILDER])
          ? true
          : null,
      );
      // Focus moved into the box by the app, not left on the button pressed.
      // Named when it is elsewhere, so a red says where it went.
      expect(
        await wd.run<string>(
          `const a = document.activeElement;
           if (a === document.querySelector('[data-testid="kanban-comment-form"] textarea')) return "the box";
           return a ? a.tagName + " " + (a.getAttribute("aria-label") ?? a.getAttribute("data-testid") ?? (a.textContent ?? "").trim().slice(0, 40)) : "nothing";`,
        ),
      ).toBe("the box");
      await shot("send-4-respond-one");

      /**
       * The sequential focus order of the card, as a browser builds it with no
       * positive tabindex: what Tab visits, by role and name.
       */
      const order = await wd.run<string[]>(
        `const detail = document.querySelector('[data-testid="kanban-card-detail"]');
       const dock = document.querySelector('[data-testid="kanban-comment-form"]');
       const focusable = 'a[href], button, input, textarea, select, [tabindex]';
       const shown = (el) => el.getClientRects().length > 0 && !el.closest('[hidden], [inert], [aria-hidden="true"]');
       const name = (el) => el.getAttribute("aria-label") ?? (el.textContent ?? "").trim().slice(0, 30);
       const entry = ${built};
       const seq = [...document.querySelectorAll(focusable)]
         .filter((el) => (detail.contains(el) || dock?.contains(el)) && el.tabIndex >= 0 && !el.disabled && shown(el));
       const from = seq.findIndex((el) => entry.compareDocumentPosition(el) & Node.DOCUMENT_POSITION_FOLLOWING || entry.contains(el));
       const inDock = seq.filter((el) => dock.contains(el));
       return [name(seq[from]), name(seq[from + 1]), "|", ...inDock.slice(0, 6).map((el) => el.tagName === "TEXTAREA" ? "the box" : name(el))];`,
      );
      // The entry's own bar first, its fold arrow, as on every fold bar; then
      // what sits on the bar.
      expect(order.slice(0, 2)).toEqual([
        `Hide comment by ${BUILDER}`,
        `Respond to ${BUILDER}`,
      ]);
      // The pinned box's own line first, its fold arrow and the Rendered /
      // Raw switch on it; then who it goes to, then the box: the order they
      // are drawn in. In a pane too narrow for the chip and Add on one line,
      // the row is one button naming everyone.
      const folded = await wd.run<boolean>(
        `return document.querySelector('[data-testid="kanban-comment-form"] [data-composer-to]').hasAttribute("data-composer-to-folded");`,
      );
      expect(order.slice(2, folded ? 8 : 9)).toEqual([
        "|",
        "Hide comment box",
        "Rendered",
        "Raw",
        ...(folded
          ? [`To ${BUILDER}. Change who gets this`]
          : [`Remove ${BUILDER}`, "Add recipient"]),
        "the box",
      ]);

      // Respond all: everyone who wrote on the card but the person.
      await wd.click(
        await mark(
          "Respond all",
          `return ${built}?.querySelector('button[aria-label^="Respond all"]');`,
        ),
      );
      await wd.until("two chips", async () => {
        const names = await chips("kanban-comment-form");
        return names !== null &&
          names.length === 2 &&
          names.includes(ORCH) &&
          names.includes(BUILDER)
          ? true
          : null;
      });
      // The "To" and every name on it are in sight in the pinned area, on one
      // line, and drawn on top: none scrolled away under the thread. Polled:
      // a window kept in the background draws, and so lays out, late.
      const lost = () =>
        wd.run<string[]>(
          `const row = document.querySelector('[data-testid="kanban-comment-form"] [data-composer-to]');
           const area = row.closest("[data-card-dock]").getBoundingClientRect();
           const parts = [row.querySelector("span"), ...row.querySelectorAll("button")];
           const top = parts[0].getBoundingClientRect();
           return parts.flatMap((p) => {
             const r = p.getBoundingClientRect();
             const hit = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2);
             const ok = r.top >= area.top - 1 && r.bottom <= Math.min(area.bottom, innerHeight) + 1
               && r.top < top.bottom && hit !== null && p.contains(hit);
             const hitWhat = hit === null ? "nothing" : hit.outerHTML.slice(0, 60);
             return ok ? [] : [(p.getAttribute("aria-label") ?? p.textContent).trim() + " at " + Math.round(r.top) + "-" + Math.round(r.bottom) + " in " + Math.round(area.top) + "-" + Math.round(area.bottom) + ", on top: " + hitWhat];
           });`,
        );
      const inSight = async (): Promise<string[]> => {
        let missing: string[] = [];
        await wd
          .until(
            "the To row in sight",
            async () => {
              missing = await lost();
              return missing.length === 0 ? true : null;
            },
            10_000,
          )
          .catch(() => undefined);
        return missing;
      };
      const pinnedHeight = () =>
        wd.run<number>(
          `return document.querySelector('[data-testid="kanban-comment-form"]').closest("[data-card-dock]").clientHeight;`,
        );
      // In the app's first window, 800 by 600, shown and not gated: the card's
      // header leaves the pinned area too little height for the "To" row and
      // the box together, which is the header's to settle, not the row's.
      console.log(
        `800x600: pinned area ${await pinnedHeight()} px; To row out of sight: ${JSON.stringify(await inSight())}`,
      );
      await shot("send-5a-respond-all-800x600");
      // A window a laptop gives it: the "To" row is held in sight.
      const was = await wd.size();
      await wd.setSize(1280, 900);
      try {
        await wd.until("the taller window", async () =>
          (await wd.run<number>("return innerHeight;")) > 700 ? true : null,
        );
        expect(await chips("kanban-comment-form")).toEqual(
          expect.arrayContaining([ORCH, BUILDER]),
        );
        expect(await inSight()).toEqual([]);
        console.log(`1280x900: pinned area ${await pinnedHeight()} px`);
        await shot("send-5-respond-all");
      } finally {
        await wd.setSize(was.width, was.height);
      }
      expect(await axe('[data-testid="kanban-card-detail"]')).toEqual([]);

      // Sent to both: one event reaches the orchestrator.
      const TEXT = `To you both ${stamp}`;
      const pressed = await send("kanban-comment-form", TEXT);
      const event = await until(
        "the reply-all's channel event",
        () =>
          channel.about(card.key).find((e) => e.content.includes(TEXT)) ?? null,
      );
      timings.respond_all = event.at - pressed;
      expect(event.meta.kind).toBe("comment");
      // The delivery lines name both, and the builder has no session here.
      await bothNamed(TEXT);
      await shot("send-6-respond-all-sent");
    }, 180_000);

    it("Respond all, then Expand: the board moves to the main area with who it goes to and the text kept", async () => {
      const card = mint("expand");
      await openCard(card.id, "kanban-comment-form");
      const built = `[...document.querySelectorAll('[data-testid="kanban-card-detail"] [data-entry-id]')].find((x) => (x.textContent ?? "").includes("Built it."))`;
      await mark(
        "Respond all",
        `return ${built}?.querySelector('button[aria-label^="Respond all"]');`,
      );
      await wd.run(
        `document.querySelector("[data-realapp-respond-all]").click(); return true;`,
      );
      const all = await wd.until("Respond all's names", async () => {
        const names = await chips("kanban-comment-form");
        return names !== null && names.length === 2 ? names : null;
      });
      expect(all).toEqual(expect.arrayContaining([ORCH, BUILDER]));
      const TEXT = `Kept through the move ${stamp}`;
      await wd.type(
        await wd.until("the comment box", () =>
          wd.find('[data-testid="kanban-comment-form"] textarea'),
        ),
        TEXT,
      );
      // Writing in a short window: the header folds so the box and its "To"
      // row both show, each inside the pinned area and drawn on top.
      await wd.until("the header folded for writing", async () =>
        (await wd.run<string | null>(
          `return document.querySelector('[data-testid="kanban-card-detail"]')?.getAttribute("data-card-head") ?? null;`,
        )) === "hidden"
          ? true
          : null,
      );
      const hidden = () =>
        wd.run<string[]>(
          `const f = document.querySelector('[data-testid="kanban-comment-form"]');
           const area = f.closest("[data-card-dock]").getBoundingClientRect();
           const row = f.querySelector("[data-composer-to]");
           const parts = [["To", row.querySelector("span")], ...[...row.querySelectorAll("button")].map((b) => [b.getAttribute("aria-label"), b]), ["the box", f.querySelector("textarea")], ["Send", f.querySelector('button[type="submit"]')]];
           return parts.flatMap(([name, el]) => {
             const r = el.getBoundingClientRect();
             const hit = document.elementFromPoint(r.left + r.width / 2, r.top + Math.min(r.height / 2, 10));
             const ok = r.height > 0 && r.top >= area.top - 1 && r.bottom <= Math.min(area.bottom, innerHeight) + 1 && hit !== null && el.contains(hit);
             return ok ? [] : [name + " at " + Math.round(r.top) + "-" + Math.round(r.bottom) + " in " + Math.round(area.top) + "-" + Math.round(area.bottom)];
           });`,
        );
      let missing: string[] = [];
      await wd
        .until(
          "the To row and the box in sight",
          async () => {
            missing = await hidden();
            return missing.length === 0 ? true : null;
          },
          10_000,
        )
        .catch(() => undefined);
      await shot("send-5e-writing-800x600");
      expect(missing).toEqual([]);

      await wd.click(
        await wd.until("Expand board", () =>
          wd.find('aside button[aria-label="Expand board"]'),
        ),
      );
      await wd.until("the board in the main area", () =>
        wd.find('[data-main-view="board"] [data-testid="kanban-comment-form"]'),
      );
      expect(
        await wd.run<string | null>(
          `return document.querySelector('[data-testid="kanban-comment-form"] textarea')?.value ?? null;`,
        ),
      ).toBe(TEXT);
      expect(await chips("kanban-comment-form")).toEqual(all);
      await shot("send-5f-expanded");

      // Sent from the main area, to both.
      const button = await wd.until("Send", () =>
        wd.find('[data-testid="kanban-comment-form"] button[type="submit"]'),
      );
      const pressed = Date.now();
      await wd.click(button);
      const event = await until(
        "the moved comment's channel event",
        () =>
          channel.about(card.key).find((e) => e.content.includes(TEXT)) ?? null,
      );
      timings.after_expand = event.at - pressed;
      await bothNamed(TEXT);

      // Back to the sidebar, where the other cases start: by its button, or,
      // in a main area too narrow for the button, from the view's one menu.
      await wd.until("the board's menu", () =>
        wd.find('button[aria-label="More for board"]'),
      );
      const direct = await wd.find(
        'button[aria-label="Move board to sidebar"]',
      );
      if (direct !== null) await wd.click(direct);
      else {
        // The menu, opened from the keyboard: the in-app driver's click is
        // the element's own, which a menu opened on a press never sees.
        await wd.run(
          "document.querySelector(arguments[0])?.focus();",
          'button[aria-label="More for board"]',
        );
        await wd.press("");
        await wd.click(
          await wd.until("To sidebar in the menu", async () =>
            (await wd.run<boolean>(
              `const i = [...document.querySelectorAll('[role="menuitem"]')]
                 .find((i) => i.textContent.trim() === "To sidebar");
               i?.setAttribute("data-realapp-to-sidebar", "");
               return i !== undefined;`,
            ))
              ? wd.find("[data-realapp-to-sidebar]")
              : null,
          ),
        );
      }
      await wd.until("the board back in the sidebar", () =>
        wd.find('aside [data-feature-surface="kanban"]'),
      );
    }, 180_000);

    it("a new card and a reply each reach the session as their own event", async () => {
      await showBoard();
      await wd.click(
        await wd.until("New card", () =>
          wd.find('[data-testid="kanban-new-card-open"]'),
        ),
      );
      await wd.until("the new card's To", async () =>
        JSON.stringify(await chips("kanban-new-card-form")) ===
        JSON.stringify([ORCH])
          ? true
          : null,
      );
      const TITLE = `Made on the desktop ${stamp}`;
      const title = await mark(
        "the Title box",
        `const label = [...document.querySelectorAll('[data-testid="kanban-new-card"] label')].find((l) => l.textContent === "Title");
       return label ? document.getElementById(label.htmlFor) : null;`,
      );
      await wd.type(title, TITLE);
      await shot("send-7-new-card");
      const made = Date.now();
      await wd.click(
        await wd.until("Create card", () =>
          wd.find('[data-testid="kanban-new-card-form"] button[type="submit"]'),
        ),
      );
      const cardEvent = await until(
        "the card's channel event",
        () =>
          channel.events.find(
            (e) => e.meta.kind === "card" && e.content.includes(TITLE),
          ) ?? null,
      );
      timings.card = cardEvent.at - made;
      expect(cardEvent.meta.item_id).toBeTruthy();

      // A question the builder asked: the reply goes to the builder, then the default.
      const key = `realapp-send-ask-${stamp}`;
      const asked = workWrite("hylla_card_create", {
        card_id: key,
        author: ORCH,
        column: "backlog",
        title: "Real app send ask",
        body: "Minted by board-send.test.ts.",
      }) as { node_id: string };
      workWrite("hylla_question_ask", {
        card_id: key,
        author: BUILDER,
        title: "Ship it?",
        body: "Say yes or no.",
      });
      await openCard(asked.node_id, "kanban-answer-form");
      await wd.until("the reply's To", async () =>
        JSON.stringify(await chips("kanban-answer-form")) ===
        JSON.stringify([BUILDER, ORCH])
          ? true
          : null,
      );
      await shot("send-8-reply-to");
      const REPLY = `Yes, ship it ${stamp}.`;
      const replied = await send("kanban-answer-form", REPLY);
      const answerEvent = await until(
        "the reply's channel event",
        () => channel.about(key).find((e) => e.content.includes(REPLY)) ?? null,
      );
      timings.answer = answerEvent.at - replied;
      expect(answerEvent.meta.kind).toBe("answer");
      expect(answerEvent.meta.item_id).toBeTruthy();
      await shot("send-9-reply-sent");
    }, 180_000);

    it("a session that connects is in the picker once, stays while connected, and comes off once it ends (card 28e9f4e5 item 1)", async () => {
      const name = `realapp-picker-${stamp}`;
      const session = await Channel.start(name);
      try {
        await showBoard();
        await wd.click(
          await wd.until("New card", () =>
            wd.find('[data-testid="kanban-new-card-open"]'),
          ),
        );
        // Radix opens the list on the pointer's press, which the driver's
        // click does not send: pressed in the page, as a mouse presses it.
        const openList = () =>
          wd.until("Add", () =>
            wd.run<boolean | null>(
              `const b = document.querySelector('[data-testid="kanban-new-card-form"] [data-testid="composer-to-add"], [data-testid="kanban-new-card-form"] [data-testid="composer-to-folded"]');
               b?.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true, cancelable: true, button: 0, pointerType: "mouse" }));
               return b ? true : null;`,
            ),
          );
        // The names of the "Add" list's own entries, the first menu.
        const offered = () =>
          wd.run<string[] | null>(
            `const m = document.querySelector('[role="menu"]');
             return m ? [...m.querySelectorAll('[role^="menuitem"]')].map((i) => i.textContent.trim()) : null;`,
          );
        // Settled: no menu still fading in or out, so a picture shows the
        // state, never a frame between two.
        const settled = (what: string) =>
          wd.until(what, () =>
            wd.run<boolean | null>(
              `const ms = [...document.querySelectorAll('[role="menu"]')];
               return ms.every((m) => m.getAnimations().every((a) => a.playState === "finished")) || null;`,
            ),
          );
        const close = () =>
          wd.run(
            `for (const m of document.querySelectorAll('[role="menu"]')) m.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true })); return true;`,
          );
        // The one entry the sessions wait behind, pressed as a keyboard presses
        // it: the list turns to the sessions in place.
        const openSessions = async () => {
          await wd.run(
            `const t = document.querySelector('[role="menu"] [data-session-remove-open]');
             t?.focus();
             t?.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
             return true;`,
          );
          return wd.until("the session to take off", () =>
            wd.find(`[role="menu"] [data-session-remove="${name}"]`),
          );
        };
        const said = () =>
          wd.run<string | null>(
            `const p = document.querySelector('[data-testid="kanban-new-card-form"] [data-testid="composer-session-said"]');
             return p ? p.getAttribute("role") + ": " + p.textContent : null;`,
          );

        await openList();
        const items = await wd.until("the session in the list", async () => {
          const shown = await offered();
          return shown?.includes(name) ? shown : null;
        });
        // Listed once, with one entry for removing: the list never doubles.
        expect(items.filter((i) => i.includes(name))).toEqual([name]);
        expect(items).toContain("Take a session off the list…");
        expect(await axe('[role="menu"]')).toEqual([]);
        await settled("the list opened");
        await shot("picker-1-session-offered");

        // While it is connected it stays, and the person is told why.
        await wd.click(await openSessions());
        const refused = await wd.until("what the refusal said", said);
        expect(refused).toMatch(
          new RegExp(
            `^alert: ${name} is connected now, so it stays on the list\\. Close that session first\\.`,
          ),
        );
        await settled("the list closed");
        await shot("picker-2-session-connected");

        // Once it has ended, it comes off.
        await session.ended();
        await openList();
        await wd.click(await openSessions());
        await wd.until("what removing said", async () =>
          (await said())?.startsWith("status: ") ? true : null,
        );
        expect(await said()).toBe(
          `status: Took ${name} off the list. It comes back when it connects again.`,
        );
        await settled("the list closed");
        await shot("picker-3-session-removed");
        await openList();
        await wd.until("the list without the session", async () => {
          const shown = await offered();
          return shown !== null && !shown.includes(name) ? true : null;
        });
        await settled("the list opened again");
        await shot("picker-4-list-after");
        await close();
      } finally {
        session.stop();
      }
    }, 180_000);
  },
);
