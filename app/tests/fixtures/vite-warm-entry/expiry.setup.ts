import assert from "node:assert/strict";
import path from "node:path";
import { createServer } from "vite";
import { freePort } from "../../e2e/phone-vite";
import {
  FIXTURE_BOUND_PROTOCOL,
  isFixtureBoundExpiry,
} from "../../fixture-bound";
import { withinBound } from "../../owned-process";
import { VITE_WARMUP_BOUND_MS, warmViteEntry } from "../../vite-warm-entry";

export default async function expirySetup(): Promise<void> {
  const app = path.resolve(import.meta.dirname, "../../..");
  let requested = false;
  let disconnected = false;
  const port = await withinBound(
    freePort(),
    5_000,
    "expiry probe port allocation",
  );
  assert(port > 0);
  const vite = await createServer({
    configFile: path.join(app, "vite.config.ts"),
    root: app,
    mode: "development",
    // Vite's dependency cache is keyed on plugin names, so this probe's
    // plugin would re-bundle every dependency here, and again in the next
    // product server, if they shared a cache.
    cacheDir: "node_modules/.vite-probe-expiry",
    server: { host: "127.0.0.1", port, strictPort: true, open: false },
    plugins: [
      {
        name: "hold-entry-until-real-setup-expiry",
        configureServer(server) {
          server.middlewares.use((req, res, next) => {
            if (
              new URL(req.url ?? "/", "http://localhost").pathname !==
              "/src/main.tsx"
            )
              return next();
            requested = true;
            res.on("close", () => {
              disconnected = true;
            });
            // The browser must cancel this response when its actual setup bound fires.
          });
        },
      },
    ],
  });
  let failure: unknown;
  try {
    await withinBound(vite.listen(), 5_000, "expiry probe Vite listen");
    const address = vite.httpServer?.address();
    assert(address && typeof address !== "string");
    assert.deepEqual(
      { address: address.address, port: address.port },
      { address: "127.0.0.1", port },
    );
    // The helper prints its own FAILED line for this warm-up; a reader of a
    // passing log must see that the control asked for it.
    console.info(
      "[vite-warm-entry controls] expected failure follows: entry response held past the bound",
    );
    const start = performance.now();
    await assert.rejects(
      warmViteEntry(`http://127.0.0.1:${address.port}`),
      (error: unknown) => {
        assert(error instanceof Error);
        assert(isFixtureBoundExpiry(error));
        assert(error.message.startsWith(`${FIXTURE_BOUND_PROTOCOL.timeout}:`));
        assert.match(String(error), /FAILED; stage=entry module response/);
        assert.match(String(error), /30000ms/);
        return true;
      },
    );
    assert(requested, "the real entry request reached the hold");
    assert(disconnected, "expiry closed the owned browser connection");
    assert(
      performance.now() - start >= VITE_WARMUP_BOUND_MS - 100,
      "the actual setup deadline fired",
    );
    console.info(
      "[vite-warm-entry-expiry] real 30000ms expiry and browser cleanup verified",
    );
  } catch (error) {
    failure = error;
  } finally {
    try {
      await withinBound(vite.close(), 5_000, "expiry probe Vite cleanup");
    } catch (error) {
      failure =
        failure === undefined
          ? error
          : new AggregateError(
              [failure, error],
              "expiry probe and cleanup failed",
            );
    }
  }
  if (failure !== undefined) throw failure;
}
