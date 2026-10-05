import babel from "@rolldown/plugin-babel";
import tailwindcss from "@tailwindcss/vite";
import react, { reactCompilerPreset } from "@vitejs/plugin-react";
import { readdir, readFile } from "node:fs/promises";
import { createRequire } from "node:module";
import path from "node:path";
import {
  defineConfig,
  type Plugin,
  type PluginOption,
  type UserConfig,
} from "vite";
import Inspect from "vite-plugin-inspect";
import { configDefaults } from "vitest/config";

const require = createRequire(import.meta.url);
const requireFromCosmos = createRequire(require.resolve("@cosmos.gl/graph"));
const glBenchEsm = requireFromCosmos.resolve(
  "gl-bench/dist/gl-bench.module.js",
);

const host = process.env.TAURI_DEV_HOST;

// Bundle/treemap analysis is opt-in: `ANALYZE=true pnpm build` emits stats.html.
const analyze = process.env.ANALYZE === "true";

// Module-graph inspector is opt-in via `pnpm dev:inspect`; keeps plain
// `pnpm dev` from paying its transform-tracking overhead on every run.
const inspectGraph = process.env.INSPECT === "true";

const MOBILE_IPC_SHIM = path.resolve(__dirname, "src/mobile/ipc/core.ts");
const TAURI_CORE = /[\\/]@tauri-apps[\\/]api[\\/]core\.js$/;
const CORE_SPECIFIER = /^@tauri-apps\/api\/core(\.js)?$|(^|\/)core\.js$/;

// Pre-bundled deps never pass through resolveId, so on the phone every Tauri
// package must load as source or its `./core.js` escapes the redirect.
const TAURI_PACKAGES = Object.keys(
  (require("./package.json") as { dependencies: Record<string, string> })
    .dependencies,
).filter((name) => name.startsWith("@tauri-apps/"));

/**
 * The iOS runtime makes `__TAURI_INTERNALS__.invoke` non-writable, so the phone
 * routes IPC by swapping the module instead: every resolution landing on the
 * real `@tauri-apps/api/core` — bare, or the package's own relative imports —
 * goes to the shim, except the shim's own import of the real module.
 */
function mobileIpcRedirect(): Plugin {
  return {
    name: "hylla:mobile-ipc-redirect",
    enforce: "pre",
    async resolveId(source, importer, options) {
      if (!importer || !CORE_SPECIFIER.test(source)) return null;
      if (path.resolve(importer.split("?")[0]) === MOBILE_IPC_SHIM) return null;
      const real = await this.resolve(source, importer, {
        ...options,
        skipSelf: true,
      });
      return real && TAURI_CORE.test(real.id.split("?")[0])
        ? MOBILE_IPC_SHIM
        : null;
    },
  };
}

const PDFJS_ROOT = path.dirname(require.resolve("pdfjs-dist/package.json"));

/**
 * The data files pdf.js fetches by NAME while it reads a PDF: character maps,
 * the standard fonts a PDF may leave out, and the image decoders that run
 * without WebAssembly. A hashed import cannot serve a name pdf.js builds
 * itself, so they are served at `/pdfjs/` in dev and written there in a build.
 * From the app's own origin on purpose: the viewer must work offline and under
 * a CSP that admits no other source.
 */
const PDFJS_DATA: Readonly<Record<string, (file: string) => boolean>> = {
  // Each folder's licence files ship beside what they cover.
  cmaps: (file) => file.endsWith(".bcmap") || file.startsWith("LICENSE"),
  // The Foxit fonts only. pdf.js also carries Liberation Sans, which is
  // licensed under the GPL: it must never be served or shipped, so a PDF
  // that leaves Helvetica out is drawn with the device's own font instead.
  standard_fonts: (file) => file.endsWith(".pfb") || file === "LICENSE_FOXIT",
  wasm: (file) =>
    file.endsWith("_nowasm_fallback.js") ||
    /^LICENSE_(PDFJS_)?(JBIG2|OPENJPEG)$/.test(file),
};

function pdfjsData(): Plugin {
  const MIME: Record<string, string> = {
    ".js": "text/javascript",
    ".bcmap": "application/octet-stream",
    ".pfb": "application/octet-stream",
  };
  return {
    name: "hylla:pdfjs-data",
    configureServer(server) {
      server.middlewares.use("/pdfjs", (req, res, next) => {
        const [dir, file, ...rest] = decodeURIComponent(
          (req.url ?? "").split("?")[0],
        )
          .split("/")
          .filter(Boolean);
        // One exact name inside one declared folder: nothing else under
        // node_modules is reachable through this route.
        if (
          rest.length > 0 ||
          !dir ||
          !file ||
          !Object.hasOwn(PDFJS_DATA, dir) ||
          file !== path.basename(file) ||
          !PDFJS_DATA[dir](file)
        ) {
          next();
          return;
        }
        readFile(path.join(PDFJS_ROOT, dir, file)).then(
          (bytes) => {
            res.setHeader(
              "Content-Type",
              MIME[path.extname(file)] ?? "application/octet-stream",
            );
            res.end(bytes);
          },
          () => next(),
        );
      });
    },
    async generateBundle() {
      for (const [dir, wanted] of Object.entries(PDFJS_DATA)) {
        for (const file of await readdir(path.join(PDFJS_ROOT, dir))) {
          if (!wanted(file)) continue;
          this.emitFile({
            type: "asset",
            fileName: `pdfjs/${dir}/${file}`,
            source: await readFile(path.join(PDFJS_ROOT, dir, file)),
          });
        }
      }
    },
  };
}

/**
 * The graph prototype (DL-523): a test page built only when asked for, from two
 * real sources named by path. Never in a default build, so a shipped app carries
 * neither the page nor the data.
 */
const GRAPH_PROTO = process.env.HYLLA_GRAPHPROTO === "1";

function graphProtoSources(): { board: string; code: string } {
  const board = process.env.HYLLA_GRAPHPROTO_BOARD ?? "";
  const code = process.env.HYLLA_GRAPHPROTO_CODE ?? "";
  const missing = [
    board === "" ? "HYLLA_GRAPHPROTO_BOARD (the plan view's board JSON)" : null,
    code === "" ? "HYLLA_GRAPHPROTO_CODE (graphify-out/graph.json)" : null,
  ].filter((m) => m !== null);
  if (missing.length > 0)
    throw new Error(
      `HYLLA_GRAPHPROTO=1 needs ${missing.join(" and ")} set to a file path`,
    );
  return { board, code };
}

function graphProtoData(): Plugin {
  const files = async (): Promise<Record<string, string>> => {
    const { board, code } = graphProtoSources();
    const { compactBoard, compactCode } = await import(
      "./src/features/graphproto/compact"
    );
    return {
      "graphproto/board.json": JSON.stringify(
        compactBoard(JSON.parse(await readFile(board, "utf8")), board),
      ),
      "graphproto/code.json": JSON.stringify(
        compactCode(JSON.parse(await readFile(code, "utf8")), code),
      ),
    };
  };
  return {
    name: "hylla:graphproto-data",
    configureServer(server) {
      let built: Promise<Record<string, string>> | null = null;
      server.middlewares.use("/graphproto", (req, res, next) => {
        const name = `graphproto${(req.url ?? "").split("?")[0]}`;
        built ??= files();
        built.then(
          (all) => {
            if (!Object.hasOwn(all, name)) return next();
            res.setHeader("Content-Type", "application/json");
            res.end(all[name]);
          },
          (e: unknown) => next(e),
        );
      });
    },
    async generateBundle() {
      for (const [fileName, source] of Object.entries(await files()))
        this.emitFile({ type: "asset", fileName, source });
    },
  };
}

// https://vite.dev/config/
export default defineConfig(
  async ({ mode }): Promise<UserConfig> => ({
    test: {
      exclude: [...configDefaults.exclude, "**/tests/e2e/**"],
    },
    plugins: [
      babel({
        presets: [reactCompilerPreset({ target: "19" })],
      }),
      react(),
      tailwindcss(),
      pdfjsData(),
      ...(GRAPH_PROTO && mode !== "mobile" ? [graphProtoData()] : []),
      ...(mode === "mobile" ? [mobileIpcRedirect()] : []),
      // Module-graph inspector at /__inspect (who-imports-what, per-plugin
      // transforms). Opt-in via `pnpm dev:inspect`, never in a production build.
      ...(mode === "development" && inspectGraph
        ? [Inspect() as PluginOption]
        : []),
      ...(analyze
        ? [
            (await import("rollup-plugin-visualizer")).visualizer({
              filename: "stats.html",
              template: "treemap",
              gzipSize: true,
              brotliSize: true,
              open: true,
            }) as PluginOption,
          ]
        : []),
    ],
    // Its own dependency cache: the phone's optimizeDeps differs from the
    // desktop's, and two dev servers sharing one cache re-optimize it out from
    // under each other.
    ...(mode === "mobile"
      ? {
          optimizeDeps: { exclude: TAURI_PACKAGES },
          cacheDir: "node_modules/.vite-mobile",
        }
      : {}),
    resolve: {
      alias: [
        { find: "@", replacement: path.resolve(__dirname, "./src") },
        // gl-bench's `browser` entry is a UMD global without an ESM default
        // export, so a bare `gl-bench` import is sent to its `module` entry
        // (DL-105). Exact match only: a key also rewrites every subpath, and
        // Cosmos importing `gl-bench/dist/gl-bench.module.js` itself would then
        // resolve to a path inside that file.
        { find: /^gl-bench$/, replacement: glBenchEsm },
        // Shim keeps the ~117 kB CJS protocol package out of the bundle.
        {
          find: "vscode-languageserver-protocol",
          replacement: path.resolve(
            __dirname,
            "./src/modules/lsp/lib/protocolShim.ts",
          ),
        },
      ],
    },
    build: {
      target:
        process.env.TAURI_ENV_PLATFORM === "windows" ? "chrome120" : "es2022",
      chunkSizeWarningLimit: 1500,
      // The phone app ships alone: none of the desktop windows' entries (and the
      // pty/fs/git commands they reach) may land in the mobile frontendDist.
      ...(mode === "mobile" ? { outDir: "dist-mobile" } : {}),
      rolldownOptions: {
        input:
          mode === "mobile"
            ? { mobile: path.resolve(__dirname, "mobile.html") }
            : {
                main: path.resolve(__dirname, "index.html"),
                settings: path.resolve(__dirname, "settings.html"),
                ...(GRAPH_PROTO
                  ? { graphproto: path.resolve(__dirname, "graphproto.html") }
                  : {}),
                // No graph.html or kanban.html: the graph and the board are
                // panes of the one app window, so a shipped build
                // carries no page that opens either alone. Both pages stay for
                // `vite dev`, where Playwright drives them without Tauri.
              },
        // Oxc drops `debugger` by default. These calls return undefined, so
        // marking them pure lets DCE strip them from production builds.
        treeshake: {
          manualPureFunctions: [
            "console.debug",
            "console.info",
            "console.trace",
          ],
        },
        output: {
          manualChunks(id: string) {
            // Vite's __vitePreload helper is a virtual module. Left to Rollup it
            // gets hoisted into whichever chunk it happens to land in (observed:
            // the 480kB streamdown chunk), and since every lazy importer pulls the
            // helper, that heavy chunk gets dragged into the eager startup graph.
            // Pin it to the always-eager react chunk so it costs nothing extra.
            if (
              id.includes("vite/preload-helper") ||
              id.includes("/vite/dist/")
            )
              return "react";

            if (!id.includes("node_modules")) return null;

            // Ubiquitous styling utils used by `cn()` on nearly every eager
            // component. Left unassigned, Rollup absorbs them into whichever
            // feature chunk claims them first (observed: streamdown), dragging
            // that heavy chunk into the eager graph. Pin them to react (eager).
            if (
              id.includes("/clsx/") ||
              id.includes("/tailwind-merge/") ||
              id.includes("/class-variance-authority/")
            )
              return "react";

            // Each AI provider SDK in its own chunk so unused providers
            // don't bloat the initial load (lazy-imported in agent.ts).
            if (id.includes("@ai-sdk/anthropic")) return "ai-anthropic";
            if (id.includes("@ai-sdk/google")) return "ai-google";
            if (id.includes("@ai-sdk/openai-compatible"))
              return "ai-openai-compat";
            if (id.includes("@ai-sdk/openai")) return "ai-openai";
            if (id.includes("@ai-sdk/cerebras")) return "ai-cerebras";
            if (id.includes("@ai-sdk/groq")) return "ai-groq";
            if (id.includes("@ai-sdk/xai")) return "ai-xai";
            if (id.includes("@ai-sdk/")) return "ai-sdk-shared";

            // Graph semantic model → its own lazy chunk so it stays out of every
            // eager bundle and only loads when GraphPage mounts.
            if (id.includes("/graphology")) return "graphology";

            if (id.includes("/xterm/") || id.includes("@xterm/"))
              return "xterm";
            // Lang packs and legacy modes are dynamically imported by
            // languageResolver; give each its own named chunk so they load on
            // demand instead of being glued into the codemirror core chunk.
            // (bundle audit, issue #551)
            {
              const m = id.match(/@codemirror\/lang-([\w-]+)/);
              if (m) return `cm-lang-${m[1]}`;
            }
            {
              const m = id.match(/@codemirror\/legacy-modes\/mode\/([\w-]+)/);
              if (m) return `cm-legacy-${m[1]}`;
            }
            if (
              id.includes("@codemirror/") ||
              id.includes("@uiw/codemirror") ||
              id.includes("@replit/codemirror")
            )
              return "codemirror";
            if (id.includes("/streamdown/") || id.includes("@streamdown/"))
              return "streamdown";
            if (
              id.includes("/react-dom/") ||
              id.includes("/react/") ||
              id.includes("/scheduler/")
            )
              return "react";
            if (id.includes("@radix-ui/") || id.includes("/radix-ui/"))
              return "radix";

            return null;
          },
        },
      },
    },
    clearScreen: false,
    server: {
      // Declared so a worktree lane can serve its own branch beside the pinned
      // one; `strictPort` keeps a taken port a loud failure rather than a silent
      // hop onto a port the test config is not pointing at.
      port: Number(process.env.HYLLA_VITE_PORT ?? 1420),
      strictPort: true,
      host: host || false,
      hmr: host
        ? {
            protocol: "ws",
            host,
            port: 1421,
          }
        : undefined,
      watch: {
        ignored: ["**/src-tauri/**"],
      },
    },
  }),
);
