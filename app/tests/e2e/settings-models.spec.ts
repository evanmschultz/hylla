import { expect, test, type Page, type TestInfo } from "@playwright/test";
import { execFile, spawn, type ChildProcess } from "node:child_process";
import { mkdtemp, rm, stat } from "node:fs/promises";
import { createServer as createHttpServer, type Server } from "node:http";
import { createConnection, createServer } from "node:net";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { promisify } from "node:util";
// The shipped DTOs, not a local copy: a copy drifts silently from the types the
// panel itself is written against.
import type { AlgoModelSetting, ModelSettingWire } from "@/lib/hylla";
import { collectBrowserErrors } from "./console-collectors";

/**
 * Em4f: per-algo model settings acceptance against the real hylla-fe-api
 * devserver and a worker-owned, run-scoped on-disk settings.db. The suite
 * builds and spawns the exact devserver binary on an ephemeral port, waits for
 * the live route, and tears down that exact child before removing its temp dir.
 *
 * This suite never installs a CORS response shim. Browser fetches cross origin
 * from Vite to hylla-fe-api and therefore depend on the devserver's native CORS
 * middleware. The Tauri-shaped bridge only maps invoke arguments to the live
 * `/model_settings` wire contract. It holds no rows and rewrites no responses.
 *
 * Every algorithm id is unique and canonical. Each Playwright worker owns its
 * port/process/database, so fully-parallel viewport projects cannot collide.
 */

const SETTINGS_URL = "/settings.html?tab=models";
const REPO_ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "../../..");
const execFileAsync = promisify(execFile);
const LOG_LIMIT = 64 * 1024;

/** Waits without blocking the Playwright worker event loop. */
function delay(ms: number): Promise<void> {
  return new Promise((resolveDelay) => setTimeout(resolveDelay, ms));
}

/** Reserves a currently free loopback port, then releases it for the child. */
async function freshPort(): Promise<number> {
  return new Promise((resolvePort, reject) => {
    const server = createServer();
    server.once("error", reject);
    server.listen(0, "127.0.0.1", () => {
      const address = server.address();
      if (!address || typeof address === "string") {
        server.close();
        reject(new Error("ephemeral TCP listener returned no numeric address"));
        return;
      }
      server.close((error) => {
        if (error) reject(error);
        else resolvePort(address.port);
      });
    });
  });
}

/** True only when a TCP listener accepts a connection on the exact child port. */
async function portIsOpen(port: number): Promise<boolean> {
  return new Promise((resolveOpen) => {
    const socket = createConnection({ host: "127.0.0.1", port });
    const done = (open: boolean) => {
      socket.destroy();
      resolveOpen(open);
    };
    socket.setTimeout(250);
    socket.once("connect", () => done(true));
    socket.once("error", () => done(false));
    socket.once("timeout", () => done(false));
  });
}

/** The declared corpus vector width; the fixture route answers at exactly it. */
const EMBED_DIM = 8;

/** A loopback openai-compat embeddings route plus its exact shutdown handle. */
interface EmbeddingsFixture {
  baseUrl: string;
  close: () => Promise<void>;
}

/**
 * Hosts the embeddings route the devserver's declaration names. Declaring a
 * route that answers nowhere would only defer the failure from startup to the
 * first ingest dial, so the arity contract is served here: one vector per
 * posted `input`, at the declared width. A width other than `dim` would open
 * the corpus index at one arity and answer at another, which fails silently.
 */
async function spawnEmbeddingsFixture(dim: number): Promise<EmbeddingsFixture> {
  const server: Server = createHttpServer((req, res) => {
    const chunks: Buffer[] = [];
    req.on("data", (chunk: Buffer) => chunks.push(chunk));
    req.on("end", () => {
      const reply = (status: number, body: unknown) => {
        const payload = JSON.stringify(body);
        res.writeHead(status, {
          "content-type": "application/json",
          "content-length": Buffer.byteLength(payload),
        });
        res.end(payload);
      };
      if (req.method !== "POST" || req.url !== "/v1/embeddings") {
        reply(404, {
          error: {
            message: `fixture serves POST /v1/embeddings only; got ${req.method} ${req.url}`,
          },
        });
        return;
      }
      let count: number | null = null;
      try {
        const input = (
          JSON.parse(Buffer.concat(chunks).toString("utf8")) as {
            input?: unknown;
          }
        ).input;
        if (Array.isArray(input)) count = input.length;
        else if (typeof input === "string") count = 1;
      } catch {
        count = null;
      }
      if (count === null) {
        reply(400, {
          error: { message: "request carried no decodable `input`" },
        });
        return;
      }
      reply(200, {
        object: "list",
        data: Array.from({ length: count }, () => ({
          object: "embedding",
          embedding: new Array(dim).fill(0.5),
        })),
      });
    });
  });

  await new Promise<void>((resolveListen, reject) => {
    server.once("error", reject);
    server.listen(0, "127.0.0.1", resolveListen);
  });
  const address = server.address();
  if (!address || typeof address === "string") {
    server.close();
    throw new Error("embeddings fixture listener returned no numeric address");
  }
  const baseUrl = `http://127.0.0.1:${address.port}/v1`;
  const close = () =>
    new Promise<void>((resolveClose, reject) => {
      server.close((error) => (error ? reject(error) : resolveClose()));
      server.closeAllConnections();
    });

  // Proves the route this exact declaration points at answers at the exact
  // declared width, so a broken responder fails here and not as a devserver
  // transport error much later.
  const probe = await fetch(`${baseUrl}/embeddings`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({
      model: "fixture/text-embedding-fixture",
      input: ["a", "b"],
    }),
    signal: AbortSignal.timeout(2_000),
  });
  const vectors =
    (probe.ok
      ? ((await probe.json()) as { data?: { embedding: number[] }[] }).data
      : undefined) ?? [];
  if (vectors.length !== 2 || vectors.some((v) => v.embedding.length !== dim)) {
    await close();
    throw new Error(
      `embeddings fixture answered ${vectors.length} vector(s) at width(s) ${vectors
        .map((v) => v.embedding.length)
        .join(",")}; expected 2 at ${dim}`,
    );
  }
  return { baseUrl, close };
}

/** Waits for the exact spawned process to exit, never matching by process name. */
async function waitForExit(
  child: ChildProcess,
  timeoutMs: number,
): Promise<{ code: number | null; signal: NodeJS.Signals | null }> {
  if (child.exitCode !== null || child.signalCode !== null) {
    return { code: child.exitCode, signal: child.signalCode };
  }
  return new Promise((resolveExit, reject) => {
    const timer = setTimeout(() => {
      child.off("exit", onExit);
      reject(
        new Error(
          `child ${child.pid ?? "<unknown>"} did not exit within ${timeoutMs}ms`,
        ),
      );
    }, timeoutMs);
    const onExit = (code: number | null, signal: NodeJS.Signals | null) => {
      clearTimeout(timer);
      resolveExit({ code, signal });
    };
    child.once("exit", onExit);
  });
}

/** Builds the current source and resolves Cargo's actual target directory. */
async function buildDevserver(): Promise<{ executable: string; log: string }> {
  const cargo = process.env.CARGO ?? "cargo";
  let buildLog = "";
  try {
    const built = await execFileAsync(
      cargo,
      [
        "build",
        "-p",
        "hylla-fe-api",
        "--features",
        "devserver",
        "--bin",
        "devserver",
      ],
      {
        cwd: REPO_ROOT,
        env: process.env,
        encoding: "utf8",
        maxBuffer: 10 * 1024 * 1024,
      },
    );
    buildLog += `${built.stdout}${built.stderr}`;
    const metadata = await execFileAsync(
      cargo,
      ["metadata", "--format-version", "1", "--no-deps"],
      {
        cwd: REPO_ROOT,
        env: process.env,
        encoding: "utf8",
        maxBuffer: 10 * 1024 * 1024,
      },
    );
    const targetDir = (
      JSON.parse(metadata.stdout) as { target_directory: string }
    ).target_directory;
    const executable = join(
      targetDir,
      "debug",
      process.platform === "win32" ? "devserver.exe" : "devserver",
    );
    const metadataOnDisk = await stat(executable);
    if (!metadataOnDisk.isFile()) {
      throw new Error(`Cargo output is not a regular file: ${executable}`);
    }
    return { executable, log: buildLog };
  } catch (error) {
    const detail = error as { stdout?: string; stderr?: string };
    throw new Error(
      `failed to build real hylla-fe-api devserver\n${buildLog}${detail.stdout ?? ""}${detail.stderr ?? ""}`,
      { cause: error },
    );
  }
}

/** One worker's exact real-backend process + durable settings database. */
class RealBackend {
  readonly origin: string;
  readonly settingsDb: string;
  private child: ChildProcess | null = null;
  private log = "";

  private constructor(
    private readonly executable: string,
    readonly runDir: string,
    readonly port: number,
    private readonly embeddings: EmbeddingsFixture,
    buildLog: string,
  ) {
    this.origin = `http://127.0.0.1:${port}`;
    this.settingsDb = join(runDir, "settings.db");
    this.appendLog(`[cargo build]\n${buildLog}`);
  }

  static async create(): Promise<RealBackend> {
    const built = await buildDevserver();
    const port = await freshPort();
    const runDir = await mkdtemp(join(tmpdir(), "hylla-em4f-"));
    const embeddings = await spawnEmbeddingsFixture(EMBED_DIM);
    const backend = new RealBackend(
      built.executable,
      runDir,
      port,
      embeddings,
      built.log,
    );
    try {
      await backend.start();
      return backend;
    } catch (startError) {
      // Startup already failed; surfacing a fixture-shutdown error here would
      // displace the real cause, and an unclosed listener would keep this
      // worker's event loop alive.
      await embeddings.close().catch(() => {});
      try {
        // `stop` targets the exact assigned child and proves the port absent;
        // only that proof authorizes removal of this exact run directory.
        await backend.stop({ allowAlreadyExited: true });
      } catch (stopError) {
        throw new AggregateError(
          [startError, stopError],
          `backend startup failed and exact-child cleanup also failed; preserved ${runDir}`,
        );
      }
      try {
        await rm(runDir, { recursive: true });
      } catch (removeError) {
        throw new AggregateError(
          [startError, removeError],
          `backend startup failed and run-directory cleanup also failed: ${runDir}`,
        );
      }
      throw startError;
    }
  }

  /** Bounded log tail included in every lifecycle failure. */
  private appendLog(chunk: string): void {
    this.log += chunk;
    if (this.log.length > LOG_LIMIT) {
      this.log = `[earlier output truncated]\n${this.log.slice(-LOG_LIMIT)}`;
    }
  }

  private evidence(message: string): Error {
    return new Error(
      `${message}\nbackend=${this.origin}\nsettings_db=${this.settingsDb}\n${this.log}`,
    );
  }

  /** Starts the exact built binary against this worker's same settings.db. */
  async start(): Promise<void> {
    if (this.child) throw this.evidence("backend child is already assigned");
    this.appendLog(`\n[start ${this.executable}]\n`);
    // This devserver is spawned by the spec, so nothing else can widen its
    // CORS allowlist — and the bin's undeclared one is the pinned :1420 pair,
    // which refuses MUTATING requests only. Under a port offset that yields a
    // suite where every GET works and every POST is refused.
    const viteOrigin = process.env.HYLLA_E2E_VITE_ORIGIN;
    const originArgs =
      viteOrigin === undefined ? [] : ["--allow-origin", viteOrigin];
    const child = spawn(
      this.executable,
      ["--settings-db", this.settingsDb, ...originArgs],
      {
        cwd: REPO_ROOT,
        env: {
          ...process.env,
          HYLLA_FE_API_ADDR: `127.0.0.1:${this.port}`,
          // The devserver refuses to start without a COMPLETE embedding route:
          // every leaf is declared because each absent one is its own typed
          // reject. Same values as hylla_test_support::embed_content_declaration,
          // so the two fixtures cannot drift apart.
          HYLLA_MODELS__EMBED_CONTENT__MODEL: "fixture/text-embedding-fixture",
          HYLLA_MODELS__EMBED_CONTENT__EMBEDDING_DIM: String(EMBED_DIM),
          HYLLA_MODELS__EMBED_CONTENT__MAX_INPUT_TOKENS: "8192",
          HYLLA_MODELS__EMBED_CONTENT__MARGIN: "0",
          HYLLA_MODELS__EMBED_CONTENT__TOKENIZER: "cl100k_base",
          HYLLA_MODELS__EMBED_CONTENT__FALLBACK_POLICY: "split",
          HYLLA_PROVIDERS__FIXTURE__BASE_URL: this.embeddings.baseUrl,
          HYLLA_PROVIDERS__FIXTURE__AUTH_MODE: "none",
          HYLLA_PROVIDERS__FIXTURE__TIMEOUT_MS: "30000",
          HYLLA_PROVIDERS__FIXTURE__CONNECT_TIMEOUT_MS: "5000",
        },
        stdio: ["ignore", "pipe", "pipe"],
      },
    );
    this.child = child;
    child.stdout?.on("data", (chunk) =>
      this.appendLog(`[stdout] ${String(chunk)}`),
    );
    child.stderr?.on("data", (chunk) =>
      this.appendLog(`[stderr] ${String(chunk)}`),
    );
    child.once("error", (error) =>
      this.appendLog(`[spawn error] ${error.stack ?? error.message}\n`),
    );

    const deadline = Date.now() + 30_000;
    while (Date.now() < deadline) {
      if (child.exitCode !== null || child.signalCode !== null) {
        throw this.evidence(
          `backend exited before readiness (code=${child.exitCode}, signal=${child.signalCode})`,
        );
      }
      let response: Response | undefined;
      try {
        response = await fetch(`${this.origin}/model_settings`, {
          signal: AbortSignal.timeout(500),
        });
      } catch {
        // Not ready yet; child-exit state is checked at the top of every poll.
      }
      if (response?.ok) {
        const dbMetadata = await stat(this.settingsDb);
        if (!dbMetadata.isFile()) {
          throw this.evidence(
            `settings DB is not a regular file: ${this.settingsDb}`,
          );
        }
        return;
      }
      await delay(50);
    }
    throw this.evidence("backend readiness timed out after 30000ms");
  }

  /**
   * Terminates this exact child, escalates a stuck child, and proves no listener
   * remains. Any escalation/unexpected prior exit is reported after cleanup.
   *
   * @param opts startup-failure cleanup may accept an already-exited child only
   * after the exact port is proven absent; ordinary teardown stays fail-loud.
   */
  async stop(opts?: { allowAlreadyExited?: boolean }): Promise<void> {
    const child = this.child;
    if (!child) {
      if (await portIsOpen(this.port)) {
        throw this.evidence(
          "backend child is absent but its port still accepts connections",
        );
      }
      return;
    }
    this.child = null;
    if (child.exitCode !== null || child.signalCode !== null) {
      if (await portIsOpen(this.port)) {
        throw this.evidence(
          "backend exited unexpectedly but its port remains open",
        );
      }
      if (opts?.allowAlreadyExited) return;
      throw this.evidence(
        `backend exited before teardown (code=${child.exitCode}, signal=${child.signalCode})`,
      );
    }

    let forced = false;
    if (!child.kill("SIGTERM")) {
      throw this.evidence(
        `failed to signal exact backend child pid=${child.pid ?? "<unknown>"}`,
      );
    }
    try {
      await waitForExit(child, 5_000);
    } catch {
      forced = true;
      child.kill("SIGKILL");
      await waitForExit(child, 5_000);
    }
    for (
      let attempt = 0;
      attempt < 20 && (await portIsOpen(this.port));
      attempt += 1
    ) {
      await delay(50);
    }
    if (await portIsOpen(this.port)) {
      throw this.evidence(
        `backend port ${this.port} still accepts connections after child exit`,
      );
    }
    if (forced) {
      throw this.evidence(
        `backend child pid=${child.pid ?? "<unknown>"} required SIGKILL`,
      );
    }
  }

  /** Reopens the same durable database on the same origin. */
  async restart(): Promise<void> {
    await this.stop();
    await this.start();
  }

  /** Fail-loud exact-child teardown plus exact run-directory cleanup. */
  async dispose(): Promise<void> {
    // Preserve the DB/log evidence if exact-child teardown or port-absence
    // verification fails; only a proven-stopped backend permits removal.
    await this.stop();
    await this.embeddings.close();
    await rm(this.runDir, { recursive: true });
  }
}

let backend: RealBackend;

/**
 * One editable control of the algo form, keyed by what that control writes.
 *
 * `key` names an IDENTITY, never a category: `"algo_id"` writes the ROW key,
 * which {@link AlgoModelSetting} deliberately does not declare, and any other
 * value must be a field it does. So a future row-level control cannot land on
 * the row-key leg by accident — it fails the type check until it declares its
 * own identity and {@link fillSetting} gives it its own branch.
 *
 * ONE declaration, two consumers: {@link fillSetting} ranges over it, and the
 * accessibility test holds it set-equal to the named controls
 * {@link renderedFormFields} reads off the live form — so a control added to the
 * panel reddens this spec with no edit here.
 */
interface AlgoField {
  label: string;
  kind: "text" | "number" | "token";
  key: keyof EditableSetting | "algo_id";
}

/**
 * Fields the form has no control for. The panel carries them through a save
 * untouched, so a round trip that never declares them must read them back absent.
 */
type UneditedField =
  | "max_batch_items"
  | "max_batch_bytes"
  | "request_dimensions";

/** Every field the form can write; `Required` makes the fixtures range over it. */
type EditableSetting = Required<Omit<AlgoModelSetting, UneditedField>>;

const ALGO_FIELDS: readonly AlgoField[] = [
  { label: "Algo id", kind: "text", key: "algo_id" },
  { label: "Model", kind: "text", key: "model" },
  { label: "Reasoning effort", kind: "token", key: "reasoning_effort" },
  { label: "Fallback policy", kind: "token", key: "fallback_policy" },
  { label: "Max input tokens", kind: "number", key: "max_input_tokens" },
  { label: "Max batch tokens", kind: "number", key: "max_batch_tokens" },
  { label: "Margin", kind: "number", key: "margin" },
  { label: "Tokenizer", kind: "text", key: "tokenizer" },
  { label: "Embedding dim", kind: "number", key: "embedding_dim" },
];

/** Installs the minimum Tauri shell and proxies only model-setting IPC live. */
async function installTauriBridge(page: Page): Promise<void> {
  await page.addInitScript((backend: string) => {
    const w = window as unknown as {
      __TAURI_INTERNALS__?: Record<string, unknown>;
      __TAURI_EVENT_PLUGIN_INTERNALS__?: Record<string, unknown>;
    };
    w.__TAURI_INTERNALS__ = w.__TAURI_INTERNALS__ ?? {};
    w.__TAURI_EVENT_PLUGIN_INTERNALS__ =
      w.__TAURI_EVENT_PLUGIN_INTERNALS__ ?? {};
    w.__TAURI_INTERNALS__.metadata = {
      currentWindow: { label: "settings" },
      currentWebview: { windowLabel: "settings", label: "settings" },
    };

    const checked = async (url: string, init?: RequestInit) => {
      const response = await fetch(url, init);
      if (!response.ok) {
        // Tauri IPC command Err values cross as strings, so preserve the live
        // backend detail exactly rather than wrapping it in an Error object
        // whose generic transport message would hide the conflict reason.
        return Promise.reject(`${response.status} ${await response.text()}`);
      }
      return response;
    };
    const callbacks = new Map<number, (data: unknown) => unknown>();

    w.__TAURI_INTERNALS__.invoke = async (
      cmd: string,
      payload?: Record<string, unknown>,
    ) => {
      switch (cmd) {
        case "hylla_model_settings_list":
          return (await checked(`${backend}/model_settings`)).json();
        case "hylla_model_settings_upsert": {
          const createOnly =
            payload?.createOnly === true ? "?create_only=true" : "";
          await checked(`${backend}/model_settings${createOnly}`, {
            method: "POST",
            headers: { "content-type": "application/json" },
            body: JSON.stringify(payload?.setting),
          });
          return null;
        }
        case "hylla_model_settings_delete": {
          const algoId = encodeURIComponent(String(payload?.algoId));
          const response = await fetch(
            `${backend}/model_settings?algo_id=${algoId}`,
            { method: "DELETE" },
          );
          if (response.status === 404) return false;
          if (!response.ok) {
            throw new Error(`${response.status} ${await response.text()}`);
          }
          return true;
        }
        case "secrets_get_all":
          return Array.isArray(payload?.accounts)
            ? payload.accounts.map(() => null)
            : [];
        case "secrets_get":
          return null;
        case "plugin:store|entries":
        case "plugin:store|keys":
        case "plugin:store|values":
          return [];
        case "plugin:store|get":
          return [null, false];
        case "plugin:store|length":
          return 0;
        case "plugin:store|has":
          return false;
        default:
          return null;
      }
    };
    w.__TAURI_INTERNALS__.transformCallback = (
      cb?: (data: unknown) => unknown,
      once = false,
    ) => {
      const id = Math.floor(Math.random() * 2 ** 31);
      callbacks.set(id, (data: unknown) => {
        if (once) callbacks.delete(id);
        return cb?.(data);
      });
      return id;
    };
    w.__TAURI_INTERNALS__.unregisterCallback = (id: number) =>
      callbacks.delete(id);
    w.__TAURI_INTERNALS__.runCallback = (id: number, data: unknown) =>
      callbacks.get(id)?.(data);
    w.__TAURI_INTERNALS__.callbacks = callbacks;
    w.__TAURI_EVENT_PLUGIN_INTERNALS__.unregisterListener = () => {};
  }, backend.origin);
}

/** Console errors carry their origin URL: `unexpectedErrors` sorts by request path. */
function collectPrefixedBrowserErrors(page: Page): string[] {
  return collectBrowserErrors(page, { withSource: true });
}

/** Only the named model-settings request/status is expected; all else is loud. */
function unexpectedErrors(errors: string[], expected: RegExp): string[] {
  return errors.filter(
    (message) =>
      !(message.includes("/model_settings") && expected.test(message)),
  );
}

/** Canonical, collision-resistant algorithm id for one project and test. */
function freshAlgoId(info: TestInfo, suffix = ""): string {
  const project = info.project.name.toLowerCase().replace(/[^a-z0-9]+/g, "_");
  const random = Math.floor(Math.random() * 1_000_000);
  const tail = suffix ? `_${suffix}` : "";
  return `e2e_${project}_${Date.now()}_${random}${tail}`;
}

/** Opens the real Models settings surface after the Tauri bridge is installed. */
async function openModels(page: Page): Promise<void> {
  await page.goto(SETTINGS_URL);
  await expect(page.getByTestId("algo-models-panel")).toBeVisible({
    timeout: 30_000,
  });
  await expect(page.getByTestId("algo-list")).not.toContainText("Loading", {
    timeout: 10_000,
  });
}

/** Reads one row directly from hylla-fe-api, outside the UI client. */
async function backendRow(
  page: Page,
  algoId: string,
): Promise<ModelSettingWire | undefined> {
  const response = await page.request.get(`${backend.origin}/model_settings`);
  expect(response.ok(), await response.text()).toBe(true);
  const rows = (await response.json()) as ModelSettingWire[];
  return rows.find((row) => row.algo_id === algoId);
}

/** Writes a seed through the real backend. */
async function backendUpsert(
  page: Page,
  algoId: string,
  setting: AlgoModelSetting,
): Promise<void> {
  const response = await page.request.post(`${backend.origin}/model_settings`, {
    data: { algo_id: algoId, setting, updated_at: 0 },
  });
  expect(response.status(), await response.text()).toBe(204);
}

/** Deletes one row directly; absent is also a clean teardown result. */
async function backendDelete(page: Page, algoId: string): Promise<void> {
  const response = await page.request.delete(
    `${backend.origin}/model_settings?algo_id=${encodeURIComponent(algoId)}`,
  );
  expect([204, 404]).toContain(response.status());
  expect(
    await backendRow(page, algoId),
    `teardown row ${algoId} must be absent`,
  ).toBeUndefined();
}

/** Selects one Radix token by its labelled trigger. */
async function selectToken(
  page: Page,
  label: string,
  token: string,
): Promise<void> {
  await page.getByLabel(label, { exact: true }).click();
  await page.getByRole("option", { name: token, exact: true }).click();
}

/**
 * Fills one control per {@link ALGO_FIELDS} entry, ranging over that declaration
 * rather than a written-out sequence. `algo_id` is skipped when the caller says
 * so; an edit reopens a row whose id the panel has already disabled.
 */
async function fillSetting(
  page: Page,
  algoId: string,
  setting: EditableSetting,
  includeAlgoId: boolean,
): Promise<void> {
  for (const field of ALGO_FIELDS) {
    if (field.key === "algo_id") {
      if (includeAlgoId) {
        await page.getByLabel(field.label, { exact: true }).fill(algoId);
      }
      continue;
    }
    const value = String(setting[field.key]);
    if (field.kind === "token") {
      await selectToken(page, field.label, value);
    } else {
      await page.getByLabel(field.label, { exact: true }).fill(value);
    }
  }
}

/** Editable controls only: the form's buttons carry their own role-and-name
 * assertions, and ranging over them here would pull in Cancel and Save, which no
 * field declares. */
const EDITABLE_CONTROLS = [
  'input:not([type="hidden"])',
  "select",
  "textarea",
  '[contenteditable="true"]',
  '[role="combobox"]',
  '[role="listbox"]',
  '[role="textbox"]',
  '[role="spinbutton"]',
  '[role="checkbox"]',
  '[role="radio"]',
  '[role="switch"]',
  '[role="slider"]',
].join(", ");

/**
 * The named controls the panel actually renders, read off the live form.
 *
 * Reads the sources Playwright's label engine reads, in its order —
 * `aria-labelledby`, then `aria-label`, then the element's own `labels`, which
 * the platform grants only where a `label` may name a control. A `label`
 * wrapping anything else names nothing there, so honouring one would mint a name
 * the sibling `getByLabel` assertions cannot resolve and the equality could go
 * green over a control no test can drive.
 *
 * It reads NAMES of EDITABLE controls INSIDE `[data-testid="algo-form"]` that no
 * `aria-hidden` ancestor hides, and nothing else. So it is blind to a control
 * rendered outside that form; to one `aria-hidden` covers (which is how Radix's
 * shadow `select` stays out); to one carrying no name from those three sources,
 * including one named only by `title`, `placeholder`, its own content, or a
 * `label` the platform does not apply; and to every property other than the
 * name, so kind, id, order, value and round-trip stay uncovered. It parts from
 * the engine where an `aria-labelledby` reference resolves to empty text, where
 * a name needs whitespace normalisation, and past the first of several `labels`.
 */
async function renderedFormFields(page: Page): Promise<string[]> {
  return page.getByTestId("algo-form").evaluate((form, selector) => {
    const doc = form.ownerDocument;
    const accessibleName = (el: Element): string => {
      const ids = el.getAttribute("aria-labelledby");
      if (ids) {
        const referenced = ids
          .split(/\s+/)
          .map((id) => doc.getElementById(id)?.textContent ?? "")
          .join(" ")
          .trim();
        if (referenced) return referenced;
      }
      const aria = el.getAttribute("aria-label")?.trim();
      if (aria) return aria;
      const labelable = el as Element & {
        labels?: NodeListOf<HTMLLabelElement> | null;
      };
      return (labelable.labels?.[0]?.textContent ?? "").trim();
    };
    return Array.from(form.querySelectorAll(selector))
      .filter((el) => el.closest('[aria-hidden="true"]') === null)
      .map(accessibleName)
      .filter((name) => name !== "");
  }, EDITABLE_CONTROLS);
}

/** Rows that survived an interrupted assertion, cleaned after the test. */
const liveRows = new Set<string>();

test.describe("model settings (real hylla-fe-api, isolated settings.db)", () => {
  test.beforeAll(async () => {
    // A clean Rust target can legitimately compile for several minutes; this
    // budget covers build + readiness and cannot weaken individual test limits.
    test.setTimeout(600_000);
    backend = await RealBackend.create();
  });

  test.beforeEach(async ({ page }) => {
    await installTauriBridge(page);
  });

  test.afterEach(async ({ page }) => {
    for (const algoId of liveRows) {
      await backendDelete(page, algoId);
    }
    liveRows.clear();
  });

  test.afterAll(async () => {
    test.setTimeout(30_000);
    if (backend) await backend.dispose();
  });

  test("create exact fields, reload, edit, delete, and post-delete reload", async ({
    page,
  }, testInfo) => {
    const errors = collectPrefixedBrowserErrors(page);
    const algoId = freshAlgoId(testInfo);
    liveRows.add(algoId);
    const first: EditableSetting = {
      model: "openrouter/z-ai/glm-5.3-flash",
      reasoning_effort: "high",
      max_input_tokens: 8192,
      max_batch_tokens: 65536,
      embedding_dim: 1536,
      tokenizer: "cl100k_base",
      fallback_policy: "split",
      margin: 256,
    };
    const revised: EditableSetting = {
      model: "openrouter/deepseek/deepseek-v4.1-flash",
      reasoning_effort: "medium",
      max_input_tokens: 16384,
      max_batch_tokens: 131072,
      embedding_dim: 3072,
      tokenizer: "o200k_base",
      fallback_policy: "reject",
      margin: 512,
    };

    await openModels(page);
    await page.getByTestId("algo-new").click();
    await fillSetting(page, algoId, first, true);
    await page.getByTestId("algo-save").click();

    await expect(page.getByTestId(`algo-row-${algoId}`)).toBeVisible({
      timeout: 10_000,
    });
    expect((await backendRow(page, algoId))?.setting).toEqual(first);

    // Persistence evidence requires a real process boundary: reopen the SAME
    // run-scoped settings.db before claiming the row survives a reload.
    await backend.restart();
    await page.reload();
    await expect(page.getByTestId("algo-models-panel")).toBeVisible({
      timeout: 30_000,
    });
    await expect(page.getByTestId(`algo-row-${algoId}`)).toBeVisible({
      timeout: 10_000,
    });

    await page.getByTestId(`algo-edit-${algoId}`).click();
    await expect(page.getByLabel("Algo id")).toBeDisabled();
    await expect(page.getByLabel("Model", { exact: true })).toHaveValue(
      first.model,
    );
    await fillSetting(page, algoId, revised, false);
    await page.getByTestId("algo-save").click();
    await expect(page.getByTestId("algo-form")).toHaveCount(0);
    expect((await backendRow(page, algoId))?.setting).toEqual(revised);

    await page.getByTestId(`algo-delete-${algoId}`).click();
    await expect(page.getByTestId(`algo-row-${algoId}`)).toHaveCount(0, {
      timeout: 10_000,
    });
    expect(await backendRow(page, algoId)).toBeUndefined();
    liveRows.delete(algoId);

    await page.reload();
    await expect(page.getByTestId("algo-models-panel")).toBeVisible({
      timeout: 30_000,
    });
    await expect(page.getByTestId(`algo-row-${algoId}`)).toHaveCount(0);
    expect(errors, errors.join("\n")).toHaveLength(0);
  });

  test("new-key collision fails loud without clobbering", async ({
    page,
  }, testInfo) => {
    const errors = collectPrefixedBrowserErrors(page);
    const algoId = freshAlgoId(testInfo);
    liveRows.add(algoId);
    const original: AlgoModelSetting = {
      model: "openai/original",
      reasoning_effort: "low",
      max_input_tokens: 4096,
      fallback_policy: "resummarize",
      margin: 32,
    };
    await openModels(page);
    await expect(page.getByTestId(`algo-row-${algoId}`)).toHaveCount(0);
    // Decisive stale-list race: the panel has already loaded absence, then an
    // out-of-process writer wins the key before this new draft submits.
    await backendUpsert(page, algoId, original);
    const originalWire = await backendRow(page, algoId);
    const originalBytes = JSON.stringify(originalWire);

    let posts = 0;
    let createOnly: string | null = null;
    page.on("request", (request) => {
      if (
        request.method() === "POST" &&
        new URL(request.url()).pathname === "/model_settings"
      ) {
        posts += 1;
        createOnly = new URL(request.url()).searchParams.get("create_only");
      }
    });

    await page.getByTestId("algo-new").click();
    await page.getByLabel("Algo id").fill(algoId);
    await page.getByLabel("Model", { exact: true }).fill("openai/clobber");
    await page.getByTestId("algo-save").click();

    const alert = page.getByTestId("algo-error");
    await expect(alert).toBeVisible();
    await expect(alert).toHaveAttribute("role", "alert");
    await expect(alert).toHaveAttribute("data-tone", "error");
    await expect(alert).toContainText(/already exists/i);
    expect(
      posts,
      "stale-list race must make exactly one atomic-create POST",
    ).toBe(1);
    expect(createOnly).toBe("true");
    expect(JSON.stringify(await backendRow(page, algoId))).toBe(originalBytes);
    expect(
      unexpectedErrors(errors, /409|conflict/i),
      errors.join("\n"),
    ).toHaveLength(0);
  });

  test("backend validation failures are visible and persist zero rows", async ({
    page,
  }, testInfo) => {
    const errors = collectPrefixedBrowserErrors(page);
    await openModels(page);
    let posts = 0;
    page.on("request", (request) => {
      if (
        request.method() === "POST" &&
        new URL(request.url()).pathname === "/model_settings"
      ) {
        posts += 1;
      }
    });

    const cases = [
      {
        suffix: "zero_cap",
        algoId: undefined,
        alter: async () => page.getByLabel("Max input tokens").fill("0"),
      },
      {
        suffix: "negative_margin",
        algoId: undefined,
        alter: async () => page.getByLabel("Margin").fill("-1"),
      },
      {
        suffix: "zero_dim",
        algoId: undefined,
        alter: async () => page.getByLabel("Embedding dim").fill("0"),
      },
      {
        suffix: "invalid_id",
        algoId: "Bad-ID",
        alter: async () => {},
      },
    ];

    for (const invalid of cases) {
      const algoId = invalid.algoId ?? freshAlgoId(testInfo, invalid.suffix);
      await page.getByTestId("algo-new").click();
      await page.getByLabel("Algo id").fill(algoId);
      await page.getByLabel("Model", { exact: true }).fill("openai/invalid");
      await invalid.alter();
      await page.getByTestId("algo-save").click();

      const alert = page.getByTestId("algo-error");
      await expect(alert).toBeVisible();
      await expect(alert).toHaveAttribute("role", "alert");
      await expect(alert).toHaveAttribute("data-tone", "error");
      expect(await backendRow(page, algoId)).toBeUndefined();
      await page.getByTestId("algo-cancel").click();
    }

    expect(posts, "each invalid draft must reach backend validation").toBe(
      cases.length,
    );
    const unexpected = unexpectedErrors(errors, /400|bad request/i);
    expect(unexpected, unexpected.join("\n")).toHaveLength(0);
  });

  test("native CORS HTTP client leg round-trips live bytes", async ({
    page,
  }, testInfo) => {
    const errors = collectPrefixedBrowserErrors(page);
    await openModels(page);
    const algoId = freshAlgoId(testInfo);
    liveRows.add(algoId);
    const setting: AlgoModelSetting = {
      model: "openai/http-leg",
      reasoning_effort: "xhigh",
      max_input_tokens: 32768,
      embedding_dim: 1024,
      tokenizer: "http_exact",
      fallback_policy: "resummarize",
      margin: 128,
    };

    const result = await page.evaluate(
      async ({ backendOrigin, id, value }) => {
        const corsProbe = await fetch(`${backendOrigin}/model_settings`);
        const clientModule = "/src/lib/hylla/client.ts";
        const mod = await import(clientModule);
        const client = mod.createHyllaClient({
          transport: { kind: "http", baseUrl: backendOrigin },
        });
        await client.modelSettingsCreate({
          algo_id: id,
          setting: value,
          updated_at: 0,
        });
        const stored = (await client.modelSettingsList()).find(
          (row: { algo_id: string }) => row.algo_id === id,
        );
        await client.modelSettingsDelete(id);
        const gone = !(await client.modelSettingsList()).some(
          (row: { algo_id: string }) => row.algo_id === id,
        );
        return {
          corsOk: corsProbe.ok,
          corsType: corsProbe.type,
          stored,
          gone,
        };
      },
      { backendOrigin: backend.origin, id: algoId, value: setting },
    );

    // A cross-origin browser fetch cannot resolve as a readable `cors`
    // response unless the live backend's native CORS middleware authorizes it.
    expect(result.corsOk).toBe(true);
    expect(result.corsType).toBe("cors");
    expect(result.stored?.setting).toEqual(setting);
    expect(result.gone).toBe(true);
    liveRows.delete(algoId);
    expect(await backendRow(page, algoId)).toBeUndefined();
    expect(errors, errors.join("\n")).toHaveLength(0);
  });

  test("keyboard, accessibility, and responsive layout remain usable", async ({
    page,
  }) => {
    const errors = collectPrefixedBrowserErrors(page);
    await openModels(page);

    const add = page.getByTestId("algo-new");
    await add.focus();
    await expect(add).toBeFocused();
    await page.keyboard.press("Enter");
    await expect(page.getByTestId("algo-form")).toBeVisible();

    // Sorted EQUALITY, not per-name presence: a per-name check stays silent when
    // the form grows, which is how an uncovered control reaches an operator.
    const rendered = await renderedFormFields(page);
    expect([...rendered].sort()).toEqual(
      ALGO_FIELDS.map((field) => field.label).sort(),
    );
    for (const label of rendered) {
      await expect(page.getByLabel(label, { exact: true })).toBeVisible();
    }
    await expect(page.getByRole("button", { name: "Cancel" })).toBeVisible();
    await expect(page.getByRole("button", { name: "Save" })).toBeVisible();

    const geometry = await page.getByTestId("algo-form").evaluate((form) => {
      const rect = form.getBoundingClientRect();
      return {
        left: rect.left,
        right: rect.right,
        viewport: window.innerWidth,
        clientWidth: form.clientWidth,
        scrollWidth: form.scrollWidth,
      };
    });
    expect(geometry.left).toBeGreaterThanOrEqual(0);
    expect(geometry.right).toBeLessThanOrEqual(geometry.viewport);
    expect(geometry.scrollWidth).toBeLessThanOrEqual(geometry.clientWidth);

    await page.getByLabel("Algo id").focus();
    const tabOrder = [
      page.getByLabel("Model", { exact: true }),
      page.getByLabel("Reasoning effort", { exact: true }),
      page.getByLabel("Fallback policy", { exact: true }),
      page.getByLabel("Max input tokens", { exact: true }),
      page.getByLabel("Max batch tokens", { exact: true }),
      page.getByLabel("Margin", { exact: true }),
      page.getByLabel("Tokenizer", { exact: true }),
      page.getByLabel("Embedding dim", { exact: true }),
      page.getByRole("button", { name: "Cancel" }),
      page.getByRole("button", { name: "Save" }),
    ];
    for (const control of tabOrder) {
      await page.keyboard.press("Tab");
      await expect(control).toBeFocused();
    }
    await page.keyboard.press("Shift+Tab");
    await expect(page.getByRole("button", { name: "Cancel" })).toBeFocused();
    await page.keyboard.press("Enter");
    await expect(page.getByTestId("algo-form")).toHaveCount(0);
    expect(errors, errors.join("\n")).toHaveLength(0);
  });

  test("backend unavailability renders an alert with no uncaught page error", async ({
    page,
  }) => {
    const errors = collectPrefixedBrowserErrors(page);
    await backend.stop();
    try {
      await page.goto(SETTINGS_URL);

      const alert = page.getByTestId("algo-load-error");
      await expect(alert).toBeVisible({ timeout: 30_000 });
      await expect(alert).toHaveAttribute("role", "alert");
      await expect(alert).toHaveAttribute("data-tone", "error");
      await expect(alert).toContainText(/could not load model settings/i);

      const unexpected = unexpectedErrors(
        errors,
        /failed to load resource|err_connection_refused|connectionrefused/i,
      );
      expect(unexpected, unexpected.join("\n")).toHaveLength(0);
    } finally {
      await backend.start();
    }
  });
});
