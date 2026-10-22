// @vitest-environment node

import { createRequire } from "node:module";
import path from "node:path";
import { createServer, type ViteDevServer } from "vite";
import { afterAll, beforeAll, describe, expect, it } from "vitest";

const appDir = path.resolve(__dirname, "../../..");
const shim = path.join(appDir, "src/mobile/ipc/core.ts");
const apiDir = path.dirname(
  createRequire(path.join(appDir, "package.json")).resolve(
    "@tauri-apps/api/package.json",
  ),
);
const realCore = path.join(apiDir, "core.js");

function server(mode: string): Promise<ViteDevServer> {
  return createServer({
    configFile: path.join(appDir, "vite.config.ts"),
    root: appDir,
    mode,
    logLevel: "silent",
    server: { watch: null, ws: false, hmr: false },
  });
}

async function resolved(
  s: ViteDevServer,
  source: string,
  importer: string,
): Promise<string | undefined> {
  const r = await s.environments.client.pluginContainer.resolveId(
    source,
    importer,
  );
  return r?.id.split("?")[0];
}

describe("mobile IPC redirect", () => {
  let mobile: ViteDevServer;
  let desktop: ViteDevServer;

  beforeAll(async () => {
    [mobile, desktop] = await Promise.all([
      server("mobile"),
      server("production"),
    ]);
  });

  afterAll(async () => {
    await Promise.all([mobile?.close(), desktop?.close()]);
  });

  it("redirects both @tauri-apps/api/core and api/event.js's ./core.js to the shim, never the shim's own import", async () => {
    const appModule = path.join(appDir, "src/main.tsx");
    expect(await resolved(mobile, "@tauri-apps/api/core", appModule)).toBe(
      shim,
    );
    expect(
      await resolved(mobile, "./core.js", path.join(apiDir, "event.js")),
    ).toBe(shim);
    expect(
      await resolved(mobile, "./core.js", path.join(apiDir, "index.js")),
    ).toBe(shim);
    expect(
      await resolved(mobile, "../core.js", path.join(apiDir, "menu/base.js")),
    ).toBe(shim);

    expect(await resolved(mobile, "@tauri-apps/api/core", shim)).toBe(realCore);
    expect(await resolved(desktop, "@tauri-apps/api/core", appModule)).not.toBe(
      shim,
    );
    expect(
      await resolved(desktop, "./core.js", path.join(apiDir, "event.js")),
    ).toBe(realCore);
  });

  it("scans both paired phone entries without shipping the desktop entry", () => {
    expect(mobile.config.optimizeDeps.entries).toEqual([
      "mobile.html",
      "index.html",
    ]);
    expect(mobile.config.build.rolldownOptions.input).toEqual({
      mobile: path.join(appDir, "mobile.html"),
    });
    expect(mobile.config.cacheDir).toBe(
      path.join(appDir, "node_modules/.vite-mobile"),
    );
    expect(mobile.config.optimizeDeps.include).not.toContain(
      "@tauri-apps/api/mocks",
    );
    expect(desktop.config.optimizeDeps.include).toContain(
      "@tauri-apps/api/mocks",
    );
  });

  it("keeps every @tauri-apps package out of dependency pre-bundling in mobile mode, where the redirect cannot reach", () => {
    const excluded = mobile.config.optimizeDeps.exclude ?? [];
    expect(excluded).toContain("@tauri-apps/api");
    expect(excluded).toContain("@tauri-apps/plugin-store");
  });
});
