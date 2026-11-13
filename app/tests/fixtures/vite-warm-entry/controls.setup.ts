import assert from "node:assert/strict";
import path from "node:path";
import { type Browser, type ConnectOptions, chromium } from "@playwright/test";
import { createServer } from "vite";
import { freePort } from "../../e2e/phone-vite";
import {
  FIXTURE_BOUND_PROTOCOL,
  isFixtureBoundExpiry,
} from "../../fixture-bound";
import { withinBound } from "../../owned-process";
import {
  VITE_WARMUP_BOUND_MS,
  ViteWarmupOwner,
  warmViteEntry,
} from "../../vite-warm-entry";
import { phoneSessionListControl } from "./phone-session-list";

// Setup keeps owned-browser cleanup outside the active test's trace recorder.
export default async function controlsSetup(): Promise<void> {
  await phoneSessionListControl();
  const preaborted = new AbortController();
  const preabortedReason = new Error("probe owner cancelled before setup");
  preaborted.abort(preabortedReason);
  await assert.rejects(
    warmViteEntry("http://127.0.0.1:1", "desktop", preaborted.signal),
    (error: unknown) => {
      assert.equal(error, preabortedReason);
      return true;
    },
  );

  const app = path.resolve(import.meta.dirname, "../../..");
  const owner = new ViteWarmupOwner();
  const originalConnect = chromium.connect;
  const originalLaunch = chromium.launchServer;
  const launch = originalLaunch.bind(chromium);
  let serverCloseCalls = 0;
  let launches = 0;
  let realServerClosed = false;
  chromium.launchServer = async (options) => {
    launches += 1;
    const server = await launch(options);
    server.once("close", () => {
      realServerClosed = true;
    });
    const kill = server.kill.bind(server);
    server.kill = async () => {
      serverCloseCalls += 1;
      await kill();
      assert(realServerClosed, "owned server exits before kill resolves");
    };
    return server;
  };
  const connect = originalConnect.bind(chromium);
  let contexts = 0;
  let closedContexts = 0;
  let serverCloses = 0;
  const disconnectFailure = new Error(
    "probe connected client disconnect failed",
  );
  let isolated = false;
  let foreignBoundary = false;
  let realContextClosed = false;
  const foreignCleanup = new Error(
    "probe external context close failed after real close",
  );
  foreignCleanup.name = "ForeignContextCleanupError";
  function observedConnect(
    endpoint: string,
    options?: ConnectOptions,
  ): Promise<Browser>;
  function observedConnect(
    options: ConnectOptions & { wsEndpoint?: string },
  ): Promise<Browser>;
  async function observedConnect(
    endpoint: string | (ConnectOptions & { wsEndpoint?: string }),
    options?: ConnectOptions,
  ): Promise<Browser> {
    const browser = await (typeof endpoint === "string"
      ? connect(endpoint, options)
      : connect(endpoint));
    const newContext = browser.newContext.bind(browser);
    const closeBrowser = browser.close.bind(browser);
    browser.close = async (options) => {
      serverCloses += 1;
      await closeBrowser(options);
      throw disconnectFailure;
    };
    browser.newContext = async (options) => {
      const context = await newContext(options);
      const index = ++contexts;
      const close = context.close.bind(context);
      context.close = async (options) => {
        if (index <= 2) {
          const page = context.pages()[0];
          assert(page, "storage controls acquired a real page");
          if (index === 1) {
            await page.evaluate(() => {
              localStorage.setItem("warm-owner-storage", "first-context");
              // biome-ignore lint/suspicious/noDocumentCookie: The isolation oracle tests native cookie state across browser contexts.
              document.cookie = "warm_owner_cookie=first-context; path=/";
            });
            assert.equal(
              await page.evaluate(() =>
                localStorage.getItem("warm-owner-storage"),
              ),
              "first-context",
            );
            assert(
              (await context.cookies()).some(
                (cookie) => cookie.name === "warm_owner_cookie",
              ),
            );
          } else {
            assert.equal(
              await page.evaluate(() =>
                localStorage.getItem("warm-owner-storage"),
              ),
              null,
            );
            assert(
              !(await context.cookies()).some(
                (cookie) => cookie.name === "warm_owner_cookie",
              ),
            );
            isolated = true;
          }
        }
        await close(options);
        closedContexts += 1;
        assert(
          context.pages().length === 0,
          "real context close removed every page, including cancelled entries",
        );
        if (foreignBoundary) {
          realContextClosed = true;
          throw foreignCleanup;
        }
      };
      return context;
    };
    return browser;
  }
  chromium.connect = observedConnect;
  const forcedFailure = new Error("probe forced midsetup failure");
  try {
    for (const control of [
      "success without signal",
      "HTTP failure without signal",
      "page error without shell",
      "HTTP failure",
      "owner cancellation",
      "owner cancellation with foreign cleanup error",
    ] as const) {
      const controller = new AbortController();
      const cancelled = new Error("probe owner cancelled the held entry");
      const signal = control.endsWith("without signal")
        ? undefined
        : controller.signal;
      const registrations: {
        type: string;
        callback: EventListenerOrEventListenerObject | null;
      }[] = [];
      const removals: {
        type: string;
        callback: EventListenerOrEventListenerObject | null;
      }[] = [];
      if (signal) {
        // Observe the platform boundary without replacing event delivery or removal.
        const add = signal.addEventListener.bind(signal);
        const remove = signal.removeEventListener.bind(signal);
        signal.addEventListener = (
          type: string,
          callback: EventListenerOrEventListenerObject | null,
          options?: boolean | AddEventListenerOptions,
        ) => {
          registrations.push({ type, callback });
          Reflect.apply(add, signal, [type, callback, options]);
        };
        signal.removeEventListener = (
          type: string,
          callback: EventListenerOrEventListenerObject | null,
          options?: boolean | EventListenerOptions,
        ) => {
          removals.push({ type, callback });
          Reflect.apply(remove, signal, [type, callback, options]);
        };
      }
      let requested = false;
      let disconnect!: () => void;
      const disconnected = new Promise<true>((resolve) => {
        disconnect = () => resolve(true);
      });
      const port = await withinBound(
        freePort(),
        5_000,
        "lifecycle control port allocation",
      );
      assert(port > 0);
      const vite = await createServer({
        configFile: path.join(app, "vite.config.ts"),
        root: app,
        mode: "development",
        // Vite's dependency cache is keyed on plugin names, so this probe's
        // plugin would re-bundle every dependency here, and again in the
        // next product server, if they shared a cache.
        cacheDir: "node_modules/.vite-probe-lifecycle",
        server: { host: "127.0.0.1", port, strictPort: true, open: false },
        plugins: [
          {
            name: "real-entry-lifecycle-control",
            configureServer(server) {
              server.middlewares.use((req, res, next) => {
                if (
                  new URL(req.url ?? "/", "http://localhost").pathname !==
                  "/src/main.tsx"
                )
                  return next();
                requested = true;
                res.on("close", disconnect);
                if (control === "success without signal") {
                  next();
                } else if (control === "page error without shell") {
                  res.setHeader("Content-Type", "application/javascript");
                  res.end('throw new Error("probe main failed before shell");');
                } else if (control.startsWith("HTTP failure")) {
                  res.statusCode = 503;
                  res.end("entry failure control");
                } else {
                  controller.abort(cancelled);
                  // The owner's cancellation must close the held response.
                }
              });
            },
          },
        ],
      });
      let failure: unknown;
      try {
        foreignBoundary =
          control === "owner cancellation with foreign cleanup error";
        await withinBound(
          vite.listen(),
          5_000,
          "lifecycle control Vite listen",
        );
        const address = vite.httpServer?.address();
        assert(address && typeof address !== "string");
        assert.deepEqual(
          { address: address.address, port: address.port },
          { address: "127.0.0.1", port },
        );
        const origin = `http://127.0.0.1:${port}`;
        if (control === "success without signal") {
          // The helper itself waits for the actual Workspace shell, not just HTTP 200.
          await owner.warm(origin);
          await owner.warm(origin);
          assert(
            isolated,
            "fresh contexts at the same origin isolate localStorage and cookies",
          );
        } else {
          // The helper prints its own FAILED line for this warm-up; a reader
          // of a passing log must see that the control asked for it.
          console.info(
            `[vite-warm-entry controls] expected failure follows: ${control}`,
          );
          await assert.rejects(
            owner.warm(origin, "desktop", signal),
            (error: unknown) => {
              assert(
                !isFixtureBoundExpiry(error),
                "HTTP, cancellation and foreign cleanup stay real",
              );
              assert(!String(error).includes(FIXTURE_BOUND_PROTOCOL.timeout));
              if (control === "page error without shell") {
                assert(error instanceof Error);
                assert.match(error.message, /probe main failed before shell/);
                assert.match(error.message, /stage=shell readiness;/);
                assert(error.cause instanceof AggregateError);
                assert(
                  error.cause.errors.some(
                    (cause: unknown) =>
                      cause instanceof Error &&
                      cause.message === "probe main failed before shell",
                  ),
                  "the observed browser error survives the shell wait expiry",
                );
              } else if (control.startsWith("HTTP failure")) {
                assert(error instanceof Error);
                assert(
                  error.message.includes(
                    `[vite-warm-entry] desktop ${origin}: FAILED; stage=entry module response;`,
                  ),
                );
                assert(
                  error.message.includes(`bound=${VITE_WARMUP_BOUND_MS}ms`),
                );
                assert.match(error.message, /entry HTTP 503/);
                assert(error.cause instanceof Error);
                assert.equal(error.cause.message, "entry HTTP 503");
                assert.notEqual(
                  error,
                  error.cause,
                  "non-owner errors keep the warm-entry diagnostic wrapper",
                );
                if (signal) assert.equal(signal.aborted, false);
              } else if (
                control === "owner cancellation with foreign cleanup error"
              ) {
                assert(error instanceof Error);
                assert(
                  !(error instanceof AggregateError),
                  "foreign cleanup errors keep the diagnostic wrapper after owner cancellation",
                );
                assert.notEqual(error, cancelled);
                assert.notEqual(error, foreignCleanup);
                assert(
                  error.message.includes(
                    `[vite-warm-entry] desktop ${origin}: FAILED;`,
                  ),
                );
                assert.match(
                  error.message,
                  /stage=(document|entry module response);/,
                );
                assert(
                  error.message.includes(`bound=${VITE_WARMUP_BOUND_MS}ms`),
                );
                assert(error.message.includes(cancelled.message));
                assert(error.message.includes(foreignCleanup.message));
                assert.equal(signal?.aborted, true);
                assert(error.cause instanceof AggregateError);
                assert.deepEqual(error.cause.errors, [
                  cancelled,
                  foreignCleanup,
                ]);
                assert.equal(
                  error.cause.errors[0],
                  cancelled,
                  "the original owner reason survives aggregation",
                );
                assert.equal(
                  error.cause.errors[1],
                  foreignCleanup,
                  "the original foreign cleanup error survives aggregation",
                );
                assert(
                  realContextClosed,
                  "the external context close completed before its injected failure",
                );
              } else assert.equal(error, cancelled);
              return true;
            },
          );
        }
        assert(
          requested,
          "the actual entry request reached the lifecycle control",
        );
        // The browser drops the held socket as its context closes, but the server
        // reads that close on its own socket, unordered against the CDP reply.
        const closed = await withinBound(
          disconnected,
          5_000,
          "lifecycle control entry disconnect",
        ).catch((error: unknown) => {
          if (isFixtureBoundExpiry(error)) return false;
          throw error;
        });
        assert(
          closed,
          "the owned browser closed the controlled entry connection",
        );
        if (signal) {
          const abort = registrations.filter(({ type }) => type === "abort");
          assert.equal(
            abort.length,
            1,
            "setup registered its owner cancellation callback",
          );
          assert.equal(
            removals.length,
            1,
            "setup removed its owner cancellation callback on settlement",
          );
          assert.equal(removals[0].type, "abort");
          assert.equal(
            removals[0].callback,
            abort[0].callback,
            "setup removed the exact registered callback",
          );
        }
        console.info(
          `[vite-warm-entry-controls] ${control} and owned browser cleanup verified`,
        );
      } catch (error) {
        failure = error;
      } finally {
        foreignBoundary = false;
        controller.abort(cancelled);
        try {
          await withinBound(
            vite.close(),
            5_000,
            "lifecycle control Vite cleanup",
          );
        } catch (error) {
          failure =
            failure === undefined
              ? error
              : new AggregateError(
                  [failure, error],
                  "lifecycle control and cleanup failed",
                );
        }
      }
      if (failure !== undefined) throw failure;
    }
    assert.equal(contexts, 7, "one fresh context for each real entry");
    assert.equal(
      closedContexts,
      contexts,
      "all entries, including cancellation, closed their real contexts",
    );
    // Fail between setup and its next step, not in a replacement Hylla implementation.
    throw forcedFailure;
  } catch (error) {
    assert.equal(
      error,
      forcedFailure,
      "the forced midsetup failure reached the sequence boundary",
    );
  } finally {
    try {
      const firstClose = owner.close();
      assert.equal(
        owner.close(),
        firstClose,
        "all cleanup callers join the same close promise",
      );
      await assert.rejects(
        firstClose,
        (error: unknown) => error === disconnectFailure,
      );
      assert.equal(
        serverCloses,
        1,
        "midsetup failure closes the shared browser client once",
      );
      assert.equal(launches, 1, "the sequence shares one real browser process");
      assert.equal(
        serverCloseCalls,
        1,
        "midsetup failure reaps the owned server once",
      );
      assert(
        realServerClosed,
        "the real owned server emitted close before setup settled",
      );
    } finally {
      chromium.connect = originalConnect;
      chromium.launchServer = originalLaunch;
    }
  }
  console.info(
    "[vite-warm-entry-controls] fresh storage, cancellation context cleanup, and forced midsetup owner cleanup verified",
  );
}
