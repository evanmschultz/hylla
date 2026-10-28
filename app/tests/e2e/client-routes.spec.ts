import {
  mkdirSync,
  readFileSync,
  realpathSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import path from "node:path";
import { BACKEND_URL } from "./backend";
import { collectBrowserErrors } from "./console-collectors";
import { expect, type Page, type TestInfo, test } from "./protocol-capture";
import { workWrite } from "./work-writes";

/**
 * The app's own client, on its HTTP arm, against the real devserver: every
 * route its offline tests used to answer for themselves. Each call is the
 * real route on the real stores; what the client sent is read off the
 * browser's own requests, and what the stores hold is read back through the
 * routes the screens read. The Tauri arm of the same calls runs on the real
 * app (`src-tauri/tests/real_app_board_control.rs`).
 *
 * The board, settings and folders are shared with every other spec, so each
 * test makes its own cards, rows, names and folders.
 */

const ORCH = "e2e-orchestrator";
/**
 * The current name of the board's declared default recipient: the shipped
 * `orchestrator` (`board_recipients.json`) is an alias of `orch`
 * (`board_aliases.json`), and a write is stored under the current name.
 */
const TO = "orch";
const CLIENT = "/src/lib/hylla/client.ts";

function openDir(): string {
  const dir = process.env.HYLLA_E2E_OPEN_DIR;
  if (dir === undefined) {
    throw new Error(
      "HYLLA_E2E_OPEN_DIR is unset: playwright.config.ts declares the devserver's open folder",
    );
  }
  return realpathSync(dir);
}

const made: string[] = [];
test.afterEach(() => {
  for (const dir of made.splice(0))
    rmSync(dir, { recursive: true, force: true });
});

/** A name no other test, viewport or retry uses. */
function stamp(info: TestInfo): string {
  const random = Math.floor(Math.random() * 1_000_000);
  return `${info.project.name}-${Date.now().toString(36)}-${random}`
    .toLowerCase()
    .replace(/[^a-z0-9-]+/g, "-");
}

/** A folder of this test's own in the devserver's open folder; `git` makes it a repository. */
function folder(info: TestInfo, kind: string, git: boolean): string {
  const dir = path.join(openDir(), `client-${kind}-${stamp(info)}`);
  mkdirSync(git ? path.join(dir, ".git") : dir, { recursive: true });
  made.push(dir);
  return dir;
}

/**
 * `count` columns of this test's own, so the cards it makes and moves change
 * no other spec's columns or places.
 */
async function ownColumns(
  page: Page,
  info: TestInfo,
  count: number,
): Promise<string[]> {
  const names = Array.from(
    { length: count },
    (_, i) => `e2e-client-${i}-${stamp(info)}`,
  );
  for (const name of names) {
    const res = await page.request.post(`${BACKEND_URL}/board_column`, {
      data: { op: "add", name },
    });
    expect(res.ok(), `add column ${name}: ${res.status()}`).toBe(true);
  }
  return names;
}

/**
 * A card the person makes in `column`. The orchestrator's own serve reads the
 * shipped columns only, so a card in a test's own column is the person's;
 * the orchestrator then writes on it by its key.
 */
async function personCard(
  page: Page,
  key: string,
  column: string,
): Promise<string> {
  const res = await page.request.post(`${BACKEND_URL}/card_create`, {
    data: { key, title: `Card ${key}`, body: "", column, to: [TO] },
  });
  expect(res.ok(), `create ${key}: ${await res.text()}`).toBe(true);
  return ((await res.json()) as { node_id: string }).node_id;
}

/** Removes the columns `ownColumns` made, once the test's cards are gone. */
async function dropColumns(page: Page, names: string[]): Promise<void> {
  for (const name of names) {
    const res = await page.request.post(`${BACKEND_URL}/board_column`, {
      data: { op: "remove", name },
    });
    expect(res.ok(), `remove column ${name}: ${await res.text()}`).toBe(true);
  }
}

/** Every request the page makes to `pathname`, as sent. */
function requestsTo(page: Page, pathname: string): URL[] {
  const seen: URL[] = [];
  page.on("request", (r) => {
    const url = new URL(r.url());
    if (url.pathname === pathname) seen.push(url);
  });
  return seen;
}

test.describe("the client's HTTP arm against the real backend", () => {
  test("graph, trust and workflow-event reads", async ({ page }, testInfo) => {
    const errors = collectBrowserErrors(page);
    const events = requestsTo(page, "/workflow_events");
    await page.goto("/kanban.html");
    const trustPath = `/tmp/hylla-client-trust-${stamp(testInfo)}`;
    const got = await page.evaluate(
      async ({ backend, module, trustPath }) => {
        const mod = await import(module);
        const client = mod.createHyllaClient({
          transport: { kind: "http", baseUrl: backend },
        });
        const head = await client.graphHead(null);
        const artifacts = await client.listArtifacts();
        const view = await client.graphView({
          scope:
            artifacts.length > 0
              ? { Artifact: artifacts[0].artifact }
              : "Corpus",
          kinds: [],
          include_concept_groups: false,
        });
        await client.trustSet(trustPath, "dir", "trusted");
        const listing = await client.trustList();
        const capped = await client.trustList(1);
        const trust = {
          stored: await client.trustCheck(trustPath),
          unknown: await client.trustCheck("/no/such/ancestor/anywhere"),
          row: listing.items.find(
            (r: { path: string }) => r.path === trustPath,
          ),
          rows: listing.items.length,
          capped,
          revoked: await client.trustRevoke(trustPath),
          again: await client.trustRevoke(trustPath),
        };
        const filtered = await client.workflowEvents({
          runId: "run-client-routes",
          limit: 1,
        });
        const all = await client.workflowEvents();
        return { head, view, trust, filtered, all };
      },
      { backend: BACKEND_URL, module: CLIENT, trustPath },
    );

    expect(typeof got.head.node_count).toBe("number");
    expect(typeof got.head.max_snapshot).toBe("number");
    expect(got.view.node_total).toBe(got.view.nodes.length);
    expect(got.view.edge_total).toBe(got.view.edges.length);
    expect(got.view.truncated).toBe(false);
    if (got.view.nodes.length > 0) {
      expect(Object.keys(got.view.nodes[0])).not.toContain("core");
      expect(typeof got.view.nodes[0].has_children).toBe("boolean");
    }

    expect(got.trust.stored).toBe("trusted");
    expect(got.trust.unknown).toBe("unknown");
    expect(got.trust.row).toMatchObject({ kind: "dir", decision: "trusted" });
    expect(got.trust.row.decided_at).toBeGreaterThan(0);
    if (got.trust.rows > 1) {
      expect(got.trust.capped.items).toHaveLength(1);
      expect(got.trust.capped.truncated).toBe(true);
    }
    expect([got.trust.revoked, got.trust.again]).toEqual([true, false]);

    // The wire is snake_case and a limit a string; no option sends no query.
    // The board page polls the log too, always from a mark, so its reads
    // carry `after` and are left out.
    const mine = events.filter((u) => !u.searchParams.has("after"));
    expect(mine.map((u) => u.search)).toEqual([
      "?run_id=run-client-routes&limit=1",
      "",
    ]);
    expect(got.filtered.items).toEqual([]);
    expect(typeof got.filtered.truncated).toBe("boolean");
    expect(Array.isArray(got.all.items)).toBe(true);
    expect(errors, errors.join("\n")).toHaveLength(0);
  });

  test("model settings and harness profiles", async ({ page }, testInfo) => {
    const errors = collectBrowserErrors(page, { withSource: true });
    const id = `e2e_${stamp(testInfo).replace(/-/g, "_")}`;
    const name = `e2e-client-${stamp(testInfo)}`;
    await page.goto("/kanban.html");
    const got = await page.evaluate(
      async ({ backend, module, id, name }) => {
        const mod = await import(module);
        const client = mod.createHyllaClient({
          transport: { kind: "http", baseUrl: backend },
        });
        const refusal = async (call: () => Promise<unknown>) => {
          try {
            await call();
            return null;
          } catch (e) {
            const err = e as {
              name: string;
              kind: string;
              status?: number;
              message: string;
            };
            return {
              name: err.name,
              kind: err.kind,
              status: err.status,
              message: err.message,
            };
          }
        };
        const wire = {
          algo_id: id,
          setting: {
            model: "openai/client-routes",
            reasoning_effort: "low",
            max_input_tokens: 32768,
            embedding_dim: 1024,
            tokenizer: "http_exact",
            fallback_policy: "resummarize",
            margin: 128,
          },
          updated_at: 0,
        };
        await client.modelSettingsCreate(wire);
        const listed = await client.modelSettingsList();
        const conflict = await refusal(() => client.modelSettingsCreate(wire));
        const bad = await refusal(() =>
          client.modelSettingsUpsert({
            ...wire,
            setting: { ...wire.setting, fallback_policy: "nope" },
          }),
        );
        await client.modelSettingsDelete(id);
        const absent = await refusal(() => client.modelSettingsDelete(id));
        const after = await client.modelSettingsList();

        const profile = {
          name,
          argv: ["sh", "-c", "two words"],
          env: {},
          env_names: ["PATH", "HOME"],
          cwd: null,
          config_dir: "cfg",
          mcp_seed: { mcpServers: {} },
          output_mode: "json",
          timeout_ms: 120_000,
          api_auth_mode: "subscription",
          api_key_env_var: null,
          api_base_url: null,
          updated_at: 0,
        };
        await client.harnessUpsert(profile);
        const stored = (await client.harnessList()).find(
          (p: { name: string }) => p.name === name,
        );
        await client.harnessDelete(name);
        const gone = await refusal(() => client.harnessDelete(name));
        const left = (await client.harnessList()).some(
          (p: { name: string }) => p.name === name,
        );
        return {
          stored: listed.find((r: { algo_id: string }) => r.algo_id === id),
          conflict,
          bad,
          absent,
          kept: after.some((r: { algo_id: string }) => r.algo_id === id),
          profile: stored,
          gone,
          left,
        };
      },
      { backend: BACKEND_URL, module: CLIENT, id, name },
    );

    expect(got.stored?.setting.model).toBe("openai/client-routes");
    expect(got.conflict).toMatchObject({
      name: "HyllaClientError",
      kind: "http",
      status: 409,
    });
    expect(got.bad).toMatchObject({ kind: "http", status: 400 });
    expect(got.bad?.message).toMatch(/nope/);
    expect(got.absent).toMatchObject({ kind: "http", status: 404 });
    expect(got.kept).toBe(false);
    // An argument holding a space stays one argument: three in, three out.
    expect(got.profile?.argv).toEqual(["sh", "-c", "two words"]);
    expect(got.profile?.env_names).toEqual(["PATH", "HOME"]);
    expect(got.gone).toMatchObject({ kind: "http", status: 404 });
    expect(got.left).toBe(false);
    const unexpected = errors.filter((e) => !/\b(400|404|409)\b/.test(e));
    expect(unexpected, unexpected.join("\n")).toHaveLength(0);
  });

  test("card writes, answers, deletes and the refusals that name what changed", async ({
    page,
  }, testInfo) => {
    const errors = collectBrowserErrors(page, { withSource: true });
    const key = `e2e-client-${stamp(testInfo)}`;
    const [first, second] = await ownColumns(page, testInfo, 2);
    const asked = { node_id: await personCard(page, key, first) };
    const question = workWrite("hylla_question_ask", {
      card_id: key,
      author: ORCH,
      title: "May I go ahead?",
      body: "One question.",
    }) as { node_id: string };
    await page.goto("/kanban.html");
    const got = await page.evaluate(
      async ({
        backend,
        module,
        key,
        asked,
        question,
        orch,
        to,
        first,
        second,
      }) => {
        const mod = await import(module);
        const client = mod.createHyllaClient({
          transport: { kind: "http", baseUrl: backend },
        });
        const refusal = async (call: () => Promise<unknown>) => {
          try {
            await call();
            return null;
          } catch (e) {
            const err = e as {
              kind: string;
              status?: number;
              message: string;
            };
            return { kind: err.kind, status: err.status, message: err.message };
          }
        };
        const answer = await client.kanbanCardAnswer(
          asked,
          question,
          "Yes, go ahead.",
          [orch],
        );
        const twice = await refusal(() =>
          client.kanbanCardAnswer(asked, question, "Again.", [orch]),
        );
        const answered = (await client.kanbanCard(asked)).free_card;

        type Read = {
          version: string;
          comments: { id: string }[];
          questions: { id: string; answers: { id: string }[] }[];
        };
        const threadOf = (card: Read) => [
          ...card.comments.map((c) => c.id),
          ...card.questions.flatMap((q) => [
            q.id,
            ...q.answers.map((a) => a.id),
          ]),
        ];

        const made = await client.kanbanCardCreate({
          key: `${key}-made`,
          title: `Made ${key}`,
          body: "",
          column: first,
          to: [to],
          attachments: [],
        });
        const comment = await client.kanbanCardComment(
          made.node_id,
          `${key}-note`,
          "A note.",
          [to],
          [],
        );
        let card = (await client.kanbanCard(made.node_id)).free_card;
        const shown = card.version;
        const moved = await client.kanbanCardMove(made.node_id, shown, second);
        const staleMove = await refusal(() =>
          client.kanbanCardMove(made.node_id, shown, first),
        );
        const staleDelete = await refusal(() =>
          client.kanbanCardDelete(made.node_id, shown, [comment.node_id]),
        );
        card = (await client.kanbanCard(made.node_id)).free_card;
        const deleted = await client.kanbanCardDelete(
          made.node_id,
          moved.version,
          threadOf(card),
        );
        const after = await client.kanbanCard(made.node_id);
        const mark = await client.kanbanBoardMark();
        const left = (await client.kanbanCard(asked)).free_card;
        await client.kanbanCardDelete(asked, left.version, threadOf(left));
        return {
          answer,
          twice,
          answered,
          comment,
          card,
          moved,
          staleMove,
          staleDelete,
          deleted,
          after,
          mark,
        };
      },
      {
        backend: BACKEND_URL,
        module: CLIENT,
        key,
        asked: asked.node_id,
        question: question.node_id,
        orch: ORCH,
        to: TO,
        first,
        second,
      },
    );
    await dropColumns(page, [first, second]);

    expect(got.answer.answer_id).toBeTruthy();
    expect(got.answer.run_id).toBeNull();
    expect(got.twice).toMatchObject({ kind: "http", status: 409 });
    const q = got.answered.questions.find(
      (x: { id: string }) => x.id === question.node_id,
    );
    expect(q.answers.map((a: { body: string }) => a.body)).toEqual([
      "Yes, go ahead.",
    ]);
    expect(q.answers[0].to).toEqual([ORCH]);

    expect(got.card.to).toEqual([TO]);
    const note = got.card.comments.find(
      (c: { id: string }) => c.id === got.comment.node_id,
    );
    expect(note).toMatchObject({ body: "A note.", to: [TO] });
    expect(got.moved.column).toBe(second);
    // A refusal says what the other writer changed, not only that the card did.
    expect(got.staleMove).toMatchObject({ kind: "http", status: 409 });
    expect(got.staleMove?.message).toContain(`moved it to ${second}`);
    expect(got.staleMove?.message).toContain("was not changed");
    expect(got.staleDelete).toMatchObject({ kind: "http", status: 409 });
    expect(got.staleDelete?.message).toContain(`moved it to ${second}`);
    expect(got.staleDelete?.message).toContain("was not deleted");
    expect(got.deleted.nodes_closed).toBeGreaterThanOrEqual(2);
    expect(got.after).toEqual({ card: null, free_card: null });
    expect(typeof got.mark.mark).toBe("string");
    const unexpected = errors.filter((e) => !/\b409\b/.test(e));
    expect(unexpected, unexpected.join("\n")).toHaveLength(0);
  });

  test("a linked file: its facts, trust, reading it, and saving a new one in parts", async ({
    page,
  }, testInfo) => {
    const errors = collectBrowserErrors(page, { withSource: true });
    const key = `e2e-client-file-${stamp(testInfo)}`;
    const repo = folder(testInfo, "repo", true);
    const loose = folder(testInfo, "loose", false);
    const linked = path.join(repo, "notes.md");
    writeFileSync(linked, "# Notes\n\nLinked by client-routes.spec.ts.\n");
    const [column] = await ownColumns(page, testInfo, 1);
    const card = { node_id: await personCard(page, key, column) };
    // Attached by an orchestrator working in the repository, so the file is
    // linked where it lies rather than copied.
    workWrite(
      "hylla_card_attach",
      { card_key: key, author: ORCH, paths: [linked] },
      repo,
    );
    await page.goto("/kanban.html");
    const got = await page.evaluate(
      async ({ backend, module, card, key, repo, loose, to, column }) => {
        const mod = await import(module);
        const client = mod.createHyllaClient({
          transport: { kind: "http", baseUrl: backend },
        });
        const refusal = async (call: () => Promise<unknown>) => {
          try {
            await call();
            return null;
          } catch (e) {
            const err = e as {
              kind: string;
              status?: number;
              message: string;
              body?: Record<string, unknown>;
            };
            return {
              kind: err.kind,
              status: err.status,
              message: err.message,
              body: err.body,
            };
          }
        };
        const read = (await client.kanbanCard(card)).free_card;
        const file = read.attachments[0];
        const facts = await client.attachmentTrust(file.attachment_id);
        const asked = await refusal(() =>
          client.attachmentRead(file.attachment_id, file.size),
        );
        const trusted = await client.attachmentTrustSet(
          file.attachment_id,
          "trusted",
        );
        const bytes = new TextDecoder().decode(
          await client.attachmentRead(file.attachment_id, file.size),
        );
        // "Trusted" trusts the folder, on the one trusted-folders list
        // (DL-677 item 3, DL-680 item 1); no per-file row is kept for it.
        const decisions = await client.fileTrustList();
        const folders = await client.trustList();
        const revoked = await client.trustRevoke(trusted.trusted_folder);
        const again = await client.trustRevoke(trusted.trusted_folder);
        const untrusted = await client.attachmentTrust(file.attachment_id);

        const total = mod.SAVE_PART_BYTES + 10;
        const big = new Uint8Array(total).map((_, i) => i % 251);
        const nowhere = await refusal(() =>
          client.attachmentSave(loose, new Blob([big]), "big.bin"),
        );
        const saved = await client.attachmentSave(
          repo,
          new Blob([big]),
          "big.bin",
        );
        const small = await client.attachmentSave(
          repo,
          new Blob([new TextEncoder().encode("small\n")]),
          "small.txt",
        );
        const made = await client.kanbanCardCreate({
          key: `${key}-saved`,
          title: "Saved files",
          body: "",
          column,
          to: [to],
          attachments: [saved.path],
        });
        const note = await client.kanbanCardComment(
          made.node_id,
          `${key}-note`,
          "See the file.",
          [to],
          [],
        );
        const onCard = await client.cardAttach(made.node_id, null, [
          small.path,
        ]);
        const onNote = await client.cardAttach(made.node_id, note.node_id, [
          small.path,
        ]);
        const after = (await client.kanbanCard(made.node_id)).free_card;
        // Both cards go, so the test's column can.
        await client.kanbanCardDelete(
          made.node_id,
          after.version,
          after.comments.map((c: { id: string }) => c.id),
        );
        const linkedCard = (await client.kanbanCard(card)).free_card;
        await client.kanbanCardDelete(card, linkedCard.version, []);
        return {
          file,
          facts,
          asked,
          trusted,
          bytes,
          fileDecision: decisions.find(
            (d: { path: string }) => d.path === facts.path,
          ),
          folderRow: folders.items.find(
            (d: { path: string }) => d.path === trusted.trusted_folder,
          ),
          revoked,
          again,
          untrusted,
          nowhere,
          saved,
          note,
          onCard,
          onNote,
          after,
        };
      },
      {
        backend: BACKEND_URL,
        module: CLIENT,
        card: card.node_id,
        key,
        repo,
        loose,
        to: TO,
        column,
      },
    );
    await dropColumns(page, [column]);

    expect(got.facts).toMatchObject({
      attachment_id: got.file.attachment_id,
      file_name: "notes.md",
      path: linked,
      state: "unknown",
    });
    // An unknown file is held back with its facts, and read once trusted.
    expect(got.asked).toMatchObject({ kind: "http", status: 403 });
    expect(got.asked?.body?.trust).toMatchObject({
      state: "unknown",
      file_name: "notes.md",
    });
    expect(got.trusted.state).toBe("trusted");
    expect(got.bytes).toBe(readFileSync(linked, "utf8"));
    // The answer trusts the file's folder, on the one trusted-folders list,
    // and leaves no per-file row (DL-677 item 3, DL-680 item 1).
    expect(got.facts.folder).toBe(repo);
    expect(got.trusted.trusted_folder).toBe(repo);
    expect(got.folderRow).toMatchObject({
      path: repo,
      kind: "dir",
      decision: "trusted",
    });
    expect(got.fileDecision).toBeUndefined();
    // Undone on that list, the file is asked about again.
    expect([got.revoked, got.again]).toEqual([true, false]);
    expect(got.untrusted.state).toBe("unknown");
    expect(got.untrusted.trusted_folder).toBeUndefined();

    // Outside a repository nothing is chosen yet: the refusal names the folder.
    expect(got.nowhere).toMatchObject({ kind: "http", status: 409 });
    expect(got.nowhere?.body?.choose_folder_for).toBe(loose);
    // Larger than one part: sent in parts, saved whole.
    expect(got.saved.size).toBe(2 * 1024 * 1024 + 10);
    expect(
      got.saved.path.startsWith(path.join(repo, ".hylla", "attachments")),
    ).toBe(true);
    const onDisk = readFileSync(got.saved.path);
    expect(onDisk.length).toBe(got.saved.size);
    expect(onDisk.every((b, i) => b === i % 251)).toBe(true);
    expect(got.after.to).toEqual([TO]);
    expect(
      got.after.attachments.map((a: { file_name: string }) => a.file_name),
    ).toEqual(["big.bin", "small.txt"]);
    expect(got.onCard).toHaveLength(1);
    expect(got.onNote).toHaveLength(1);
    const comment = got.after.comments.find(
      (c: { id: string }) => c.id === got.note.node_id,
    );
    expect(comment?.to).toEqual([TO]);
    expect(
      comment?.attachments?.map((a: { file_name: string }) => a.file_name),
    ).toEqual(["small.txt"]);
    const unexpected = errors.filter((e) => !/\b(403|409)\b/.test(e));
    expect(unexpected, unexpected.join("\n")).toHaveLength(0);
  });
});
