import { loadavg } from "node:os";
import {
  type Browser,
  type BrowserContext,
  type BrowserServer,
  chromium,
  type Page,
} from "@playwright/test";
import { answerCommands, BACKEND } from "./e2e/a11y-ipc";
import { installTauriShellBridge } from "./e2e/tauri-shell-bridge";
import { installTauriStub } from "./e2e/tauri-stub";
import {
  FixtureBoundExpired,
  fixtureErrorDetail,
  fixtureFailure,
  ownedPlaywrightFailure,
} from "./fixture-bound";
import { withinBound } from "./owned-process";
import { WarmTiming } from "./warm-timing";

// Setup owns this budget; it does not borrow a case's or server's startup budget.
export const VITE_WARMUP_BOUND_MS = 30_000;

type Entry = "desktop" | "phone" | "phone-desktop";

/** Aggregate messages alone omit the entry failure when cleanup fails too. */
export function warmEntryErrorDetail(error: unknown): string {
  return fixtureErrorDetail(error);
}

async function prepare(
  page: Page,
  entry: Entry,
  timing: WarmTiming,
): Promise<void> {
  if (entry === "phone") {
    await installTauriStub(page);
    await answerCommands(page, { link_status: null, question_link_take: null });
  } else {
    await installTauriShellBridge(page, BACKEND, {}, null, timing);
    if (entry === "phone-desktop") {
      // Phone-local store calls bypass the remote invoker. Use the fresh-store
      // native replies from openPairedSettings, not the shell bridge's null.
      await answerCommands(page, {
        remote_sessions: [],
        "plugin:store|load": 1,
        "plugin:store|get": [null, false],
        "plugin:store|entries": [],
        "plugin:store|keys": [],
        "plugin:store|values": [],
        "plugin:store|length": 0,
        "plugin:store|has": false,
      });
      // Mobile mode redirects desktop IPC too. Use its public seam, not a fake link.
      await page.route(/\/src\/main\.tsx(\?|$)/, (route) =>
        timing.route(async () => {
          if (new URL(route.request().url()).searchParams.has("warm-entry")) {
            await route.continue();
            return;
          }
          await route.fulfill({
            contentType: "application/javascript",
            body: `import { setRemoteInvoker } from '/src/mobile/ipc/routes.ts';
setRemoteInvoker((cmd, args, options) => window.__TAURI_INTERNALS__.invoke(cmd, args, options));
await import('/src/main.tsx?warm-entry');`,
          });
        }),
      );
    }
  }
}

// A cancelled launch can still consume its own launch timeout before returning its owner.
export const VITE_WARMUP_CLEANUP_BOUND_MS = VITE_WARMUP_BOUND_MS + 10_000;

/** One setup sequence owns one browser process, never any entry's storage.
 * Playwright v1.64.1 docs/src/browser-contexts.md guarantees isolation within one browser.
 */
export class ViteWarmupOwner {
  private server?: BrowserServer;
  private browser?: Browser;
  private acquisition?: Promise<Browser>;
  private active?: Promise<void>;
  private closing?: Promise<void>;
  private readonly start = performance.now();

  private mark(event: string): void {
    console.info(
      `[vite-warm-entry] owned browser event=${event}; pid=${this.server?.process().pid}; elapsed=${Math.round(performance.now() - this.start)}ms; load1=${loadavg()[0]}`,
    );
  }

  private acquire(remaining: () => number): Promise<Browser> {
    this.acquisition ??= (async () => {
      this.server = await chromium.launchServer({
        headless: true,
        timeout: remaining(),
      });
      this.mark("process acquired");
      this.server.process().once("exit", () => this.mark("process exit"));
      this.server
        .process()
        .once("close", () => this.mark("process stdio closed"));
      this.server.once("close", () => this.mark("browser server close"));
      this.browser = await chromium.connect(this.server.wsEndpoint(), {
        timeout: remaining(),
      });
      return this.browser;
    })();
    return this.acquisition;
  }

  /** `ready` is extra entry readiness, awaited inside the operation bound
   * while the page is still open, so it never borrows the context-close bound. */
  warm(
    origin: string,
    entry: Entry = "desktop",
    signal?: AbortSignal,
    ready?: () => Promise<void>,
  ): Promise<void> {
    if (this.closing)
      return Promise.reject(new Error("warmup owner already closing"));
    if (this.active)
      return Promise.reject(
        new Error("warmup owner requires sequential entries"),
      );
    const timing = new WarmTiming();
    const operation = this.warmEntry(
      origin,
      entry,
      timing,
      signal,
      ready,
    ).finally(() => {
      timing.finish(process.env.HYLLA_E2E_WARM_TIMING === "1", (line) =>
        console.info(`[vite-warm-entry] ${entry} timing: ${line}`),
      );
    });
    this.active = operation;
    return operation.finally(() => {
      this.active = undefined;
    });
  }

  close(): Promise<void> {
    this.closing ??= this.closeBrowser();
    return this.closing;
  }

  private async closeBrowser(): Promise<void> {
    const start = performance.now();
    let lastTick = start;
    let maxTickDelay = 0;
    let tickCount = 0;
    const tick = setInterval(() => {
      const now = performance.now();
      maxTickDelay = Math.max(maxTickDelay, now - lastTick - 50);
      lastTick = now;
      tickCount += 1;
    }, 50);
    try {
      await withinBound(
        (async () => {
          await this.active?.catch(() => {
            /* The entry caller owns its error. */
          });
          await this.acquisition?.catch(() => {
            /* The entry caller owns acquisition errors. */
          });
          const server = this.server;
          if (!server) return;
          let disconnectError: unknown;
          try {
            this.mark("cleanup client disconnect");
            await withinBound(
              this.browser?.close() ?? Promise.resolve(),
              5_000,
              "warm-entry client disconnect",
            );
          } catch (error) {
            disconnectError = error;
          }
          // Entry contexts are already closed. Reap our disposable server
          // even when its client cannot disconnect.
          this.mark("cleanup owned server kill");
          try {
            await withinBound(
              server.kill(),
              5_000,
              "warm-entry owned browser kill",
            );
          } catch (error) {
            if (disconnectError !== undefined)
              throw new AggregateError(
                [disconnectError, error],
                "disconnect and owned kill failed",
              );
            throw error;
          }
          this.mark("cleanup server closed");
          if (disconnectError !== undefined) throw disconnectError;
        })(),
        VITE_WARMUP_CLEANUP_BOUND_MS,
        "warm-entry owner cleanup",
      );
      this.mark("cleanup complete");
    } catch (error) {
      this.mark("cleanup FAILED");
      throw error;
    } finally {
      clearInterval(tick);
      this.mark(
        `cleanup loop ticks=${tickCount}; maxTickDelay=${Math.round(Math.max(maxTickDelay, performance.now() - lastTick - 50, 0))}ms; duration=${Math.round(performance.now() - start)}ms; bound=${VITE_WARMUP_CLEANUP_BOUND_MS}ms`,
      );
    }
  }

  private async warmEntry(
    origin: string,
    entry: Entry,
    timing: WarmTiming,
    signal?: AbortSignal,
    ready?: () => Promise<void>,
  ): Promise<void> {
    const start = performance.now();
    let stage = "browser";
    let context: BrowserContext | undefined;
    let failure: unknown;
    const errors: Error[] = [];
    const remaining = () => {
      signal?.throwIfAborted();
      const ms = VITE_WARMUP_BOUND_MS - (performance.now() - start);
      if (ms <= 0) throw new FixtureBoundExpired("warm-entry bound expired");
      return ms;
    };
    let cancel!: () => void;
    const cancelled = new Promise<never>((_, reject) => {
      cancel = () => {
        if (signal) reject(signal.reason);
      };
      signal?.addEventListener("abort", cancel, { once: true });
      if (signal?.aborted) cancel();
    });
    let opening: Promise<BrowserContext> | undefined;
    const operation = (async () => {
      const browser = await this.acquire(remaining);
      timing.mark("browser acquired");
      remaining();
      opening = browser.newContext({
        viewport:
          entry === "desktop"
            ? { width: 1280, height: 800 }
            : { width: 375, height: 667 },
      });
      context = await opening;
      timing.mark("context opened");
      remaining();
      context.once("close", () => timing.mark("context closed"));
      context.on("request", (request) => timing.request(request));
      context.on("requestfinished", (request) => timing.ended(request));
      context.on("requestfailed", (request) => timing.ended(request));
      const page = await context.newPage();
      timing.mark("page opened");
      page.once("close", () => timing.mark("page closed"));
      await prepare(page, entry, timing);
      timing.mark("bridge prepared");
      page.on("pageerror", (error) => errors.push(error));
      const modulePath =
        entry === "phone" ? "/src/mobile/main.tsx" : "/src/main.tsx";
      const module = page
        .waitForResponse(
          (response) => {
            const url = new URL(response.url());
            return (
              url.pathname === modulePath &&
              (entry !== "phone-desktop" || url.searchParams.has("warm-entry"))
            );
          },
          { timeout: remaining() },
        )
        .then(
          (response) => ({ response, error: undefined }),
          (error: unknown) => ({ response: undefined, error }),
        );
      stage = "document";
      const document = await page.goto(
        new URL(entry === "phone" ? "/mobile.html" : "/", origin).href,
        {
          waitUntil: "commit",
          timeout: remaining(),
        },
      );
      timing.mark("document");
      if (!document?.ok())
        throw new Error(`document HTTP ${document?.status() ?? "no response"}`);
      stage = "entry module response";
      const loaded = await module;
      if (!loaded.response) throw loaded.error;
      timing.mark("entry response received");
      if (!loaded.response.ok())
        throw new Error(`entry HTTP ${loaded.response.status()}`);
      const unfinished = await loaded.response.finished();
      if (unfinished) throw unfinished;
      timing.mark("entry response finished");
      stage = "shell readiness";
      const shell =
        entry === "phone"
          ? page.getByRole("heading", {
              name: "Pair with your computer",
              exact: true,
            })
          : entry === "phone-desktop"
            ? page.getByRole("navigation", { name: "Main", exact: true })
            : page.getByRole("complementary", {
                name: "Workspace",
                exact: true,
              });
      await shell.waitFor({ state: "visible", timeout: remaining() });
      timing.mark("shell visible");
      if (ready) {
        stage = "caller readiness";
        await ready();
        timing.mark("caller ready");
      }
      remaining();
    })().catch((error: unknown) => {
      if (signal?.aborted && error === signal.reason) throw error;
      throw ownedPlaywrightFailure(error, `warm-entry ${stage}`);
    });
    try {
      await withinBound(
        Promise.race([operation, cancelled]),
        VITE_WARMUP_BOUND_MS,
        // This label is not test-locked: a same-budget Playwright wait can win nondeterministically.
        "warm-entry operation",
      );
    } catch (error) {
      failure = error;
    } finally {
      signal?.removeEventListener("abort", cancel);
    }
    if (errors.length) {
      failure = new AggregateError(
        failure === undefined ? errors : [failure, ...errors],
        "warm-entry observed browser errors",
      );
    }
    const report = `[vite-warm-entry] ${entry} ${origin}: ${failure === undefined ? "ready" : "FAILED"}; stage=${stage}; duration=${Math.round(performance.now() - start)}ms; bound=${VITE_WARMUP_BOUND_MS}ms`;
    // Operation evidence must survive even if the browser cannot be reaped.
    const readyBeforeCleanup = failure === undefined;
    if (readyBeforeCleanup) console.info(report);
    else {
      timing.failed(context?.pages().length ?? 0);
      console.error(report, failure);
    }
    try {
      await withinBound(
        (async () => {
          // A cancelled acquisition must settle before its eventual context is closed.
          await this.acquisition?.catch(() => {
            /* The operation owns acquisition errors. */
          });
          await opening?.catch(() => {
            /* The operation owns context acquisition errors. */
          });
          this.mark("cleanup context close");
          if (context) {
            timing.closing(context.pages().length);
            await withinBound(
              context
                .close()
                .finally(() => timing.mark("close promise settled")),
              5_000,
              "warm-entry context close",
            );
          }
          this.mark("cleanup context closed");
          await operation.catch(() => {
            /* The operation failure is reported above. */
          });
        })(),
        VITE_WARMUP_CLEANUP_BOUND_MS,
        "warm-entry cleanup",
      );
    } catch (error) {
      timing.failed(context?.pages().length ?? 0);
      this.mark("cleanup context FAILED");
      failure =
        failure === undefined
          ? error
          : new AggregateError(
              [failure, error],
              "warm-entry and cleanup failed",
            );
    }
    console.info(
      `[vite-warm-entry] lifetime complete; entry=${entry}; duration=${Math.round(performance.now() - start)}ms; bound=${VITE_WARMUP_BOUND_MS + VITE_WARMUP_CLEANUP_BOUND_MS}ms`,
    );
    if (failure !== undefined) {
      if (signal?.aborted && failure === signal.reason) throw failure;
      throw fixtureFailure(timing.failureReport(report), failure, {
        cleanup: readyBeforeCleanup,
      });
    }
  }
}

/** Standalone callers own one server; setup sequences use an explicit owner. */
export async function warmViteEntry(
  origin: string,
  entry: Entry = "desktop",
  signal?: AbortSignal,
): Promise<void> {
  const owner = new ViteWarmupOwner();
  let failure: unknown;
  try {
    await owner.warm(origin, entry, signal);
  } catch (error) {
    failure = error;
  }
  try {
    await owner.close();
  } catch (error) {
    failure =
      failure === undefined
        ? error
        : new AggregateError(
            [failure, error],
            "warm-entry and owner cleanup failed",
          );
  }
  if (failure !== undefined) {
    if (signal?.aborted && failure === signal.reason) throw failure;
    throw fixtureFailure("Vite warmup failed", failure);
  }
}

export async function warmPhoneVite(
  origin: string,
  signal?: AbortSignal,
): Promise<void> {
  const owner = new ViteWarmupOwner();
  let failure: unknown;
  try {
    await owner.warm(origin, "phone", signal);
    await owner.warm(origin, "phone-desktop", signal);
  } catch (error) {
    failure = error;
  }
  try {
    await owner.close();
  } catch (error) {
    failure =
      failure === undefined
        ? error
        : new AggregateError(
            [failure, error],
            "phone warm-entry and owner cleanup failed",
          );
  }
  if (failure !== undefined) {
    if (signal?.aborted && failure === signal.reason) throw failure;
    throw fixtureFailure("Vite warmup failed", failure);
  }
}
