import assert from "node:assert/strict";
import path from "node:path";
import { createServer } from "vite";
import { freePort } from "../../e2e/phone-vite";
import { withinBound } from "../../owned-process";
import { ViteWarmupOwner } from "../../vite-warm-entry";

export async function phoneSessionListControl(): Promise<void> {
  let observed = false;
  let answer: unknown;
  let observationError: unknown;
  let settled!: () => void;
  const listed = new Promise<void>((resolve) => {
    settled = resolve;
  });
  const port = await freePort();
  const vite = await createServer({
    configFile: path.resolve(import.meta.dirname, "../../../vite.config.ts"),
    root: path.resolve(import.meta.dirname, "../../.."),
    mode: "mobile",
    // Vite's dependency cache is keyed on plugin names, so this probe's
    // plugin would re-bundle every dependency here, and again in the next
    // phone server, if they shared a cache.
    cacheDir: "node_modules/.vite-probe-phone",
    server: { host: "127.0.0.1", port, strictPort: true, open: false },
    plugins: [
      {
        name: "observe-warmup-terminal-list",
        transform(code, id) {
          if (!id.endsWith("/src/main.tsx?warm-entry")) return;
          // Observe the real launch request without changing its answer.
          return `const originalInvoke = window.__TAURI_INTERNALS__.invoke;
window.__TAURI_INTERNALS__.invoke = async function(cmd, ...args) {
  const answer = await originalInvoke.call(this, cmd, ...args);
  if (cmd === 'remote_sessions') {
    void fetch('/__warm_session_list', { method: 'POST', body: JSON.stringify(answer) })
      .catch(error => console.error('terminal-list observation failed', error));
  }
  return answer;
};\n${code}`;
        },
        configureServer(server) {
          server.middlewares.use("/__warm_session_list", (req, res) => {
            const chunks: Buffer[] = [];
            req.on("data", (chunk) => chunks.push(Buffer.from(chunk)));
            const fail = (error: unknown) => {
              observationError = error;
              settled();
              res.statusCode = 400;
              res.end("observation failed");
            };
            req.on("error", fail);
            req.on("aborted", () => fail(new Error("observation aborted")));
            req.on("end", () => {
              try {
                answer = JSON.parse(Buffer.concat(chunks).toString());
                observed = true;
                settled();
                res.end("observed");
              } catch (error) {
                fail(error);
              }
            });
          });
        },
      },
    ],
  });
  const owner = new ViteWarmupOwner();
  let failure: unknown;
  try {
    await withinBound(vite.listen(), 5_000, "phone control Vite listen");
    // The listing is part of the entry's readiness, so it is awaited while the page is open.
    await owner.warm(
      `http://127.0.0.1:${port}`,
      "phone-desktop",
      undefined,
      () => withinBound(listed, 3_000, "launch terminal list"),
    );
    if (observationError !== undefined) throw observationError;
    assert(observed, "the real launch requested the desktop terminal list");
    assert.deepEqual(answer, [], "warmup supplies a valid empty terminal list");
  } catch (error) {
    failure = error;
  } finally {
    const cleanup = await Promise.allSettled([
      owner.close(),
      withinBound(vite.close(), 5_000, "phone control Vite close"),
    ]);
    const errors = cleanup.flatMap((result) =>
      result.status === "rejected" ? [result.reason] : [],
    );
    if (errors.length)
      failure = new AggregateError(
        failure === undefined ? errors : [failure, ...errors],
        "phone session-list control or cleanup failed",
      );
  }
  if (failure !== undefined) throw failure;
  console.info(
    "[vite-warm-entry-controls] phone launch terminal list verified",
  );
}
