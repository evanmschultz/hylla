import { readdir, readFile } from "node:fs/promises";
import { createRequire } from "node:module";
import path from "node:path";
import babel from "@rolldown/plugin-babel";
import tailwindcss from "@tailwindcss/vite";
import react, { reactCompilerPreset } from "@vitejs/plugin-react";
import {
  defineConfig,
  type Plugin,
  type PluginOption,
  type UserConfig,
} from "vite";
import Inspect from "vite-plugin-inspect";
import {
  configDefaults,
  type TestProjectInlineConfiguration,
} from "vitest/config";

const require = createRequire(import.meta.url);
// A separately optimized copy of luma breaks the renderer's instanceof
// checks when Cosmos releases a pipeline made by the app's device.
const drawingDeps = ["@cosmos.gl/graph", "@luma.gl/core", "@luma.gl/webgl"];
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

/**
 * The browser tier's measuring build (`HYLLA_E2E_BUILT_PAGE=1`, set by
 * `playwright.config.ts`): production React with its profiling renderer, so a
 * probe reads React's own render times without dev-build stamping. It adds the
 * board page, keeps function names for the probe to read, and writes to its
 * own ignored folder. Never a shipped build.
 */
const builtPage = process.env.HYLLA_E2E_BUILT_PAGE === "1";

const MOBILE_IPC_SHIM = path.resolve(
  import.meta.dirname,
  "src/mobile/ipc/core.ts",
);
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

/**
 * The phone's specs run on the module graph the phone build ships: every import
 * of the real `@tauri-apps/api/core` lands on the IPC shim, as it does under
 * mode `mobile`, and the Tauri packages load as source so their own imports of
 * it are redirected too. The routing specs under `ipc/` test the shim's parts
 * against the real core, and the palette spec compares the two builds, so those
 * run on the desktop's graph.
 */
const PHONE_SPECS = ["src/mobile/**/*.test.{ts,tsx}"];
const PHONE_SPECS_ON_THE_DESKTOP_GRAPH = [
  "src/mobile/ipc/**/*.test.{ts,tsx}",
  "src/mobile/phoneAiSettings.test.ts",
];
/**
 * Specs against a real desktop, which a Rust test starts and names in
 * `HYLLA_DESKTOP_RPC_BRIDGE`; their project exists only then, so the unit run
 * never meets a spec it has no desktop for.
 */
const DESKTOP_LINK_SPECS = ["src/**/*.desktop-link.test.ts"];
/**
 * Specs against the real phone markup commands, which a Rust test builds and
 * names in `HYLLA_PHONE_MARKUP_BRIDGE`; gated as the desktop-link project is.
 */
const PHONE_MARKUP_SPECS = ["src/**/*.phone-markup.test.ts"];
/**
 * Specs that start real Node and Playwright programs: a Playwright start takes
 * seconds, which a busy unit run stretches past any unit limit. Their project
 * exists only under `XTASK_VITEST_REAL_PROGRAMS=1`, which the gate sets for
 * the one run that runs them alone, after the unit run; the unit run never
 * meets them.
 */
const REAL_PROGRAM_SPECS = ["tests/page-server-leaves-nothing.test.ts"];
// `.stryker/` holds Stryker's backup copy of every spec while a mutation run
// works in place; run from there, a spec's relative paths point nowhere.
const SPEC_EXCLUDE = [
  ...configDefaults.exclude,
  "**/tests/e2e/**",
  "**/.stryker/**",
];

const PDFJS_ROOT = path.dirname(require.resolve("pdfjs-dist/package.json"));

/**
 * The data files pdf.js fetches by NAME while it reads a PDF: character maps
 * and the image decoders that run
 * without WebAssembly. A hashed import cannot serve a name pdf.js builds
 * itself, so they are served at `/pdfjs/` in dev and written there in a build.
 * From the app's own origin on purpose: the viewer must work offline and under
 * a CSP that admits no other source.
 */
const PDFJS_DATA: Readonly<Record<string, (file: string) => boolean>> = {
  // Each folder's licence files ship beside what they cover.
  cmaps: (file) => file.endsWith(".bcmap") || file.startsWith("LICENSE"),
  wasm: (file) =>
    file.endsWith("_nowasm_fallback.js") ||
    /^LICENSE_(PDFJS_)?(JBIG2|OPENJPEG)$/.test(file),
};

function pdfjsData(): Plugin {
  const MIME: Record<string, string> = {
    ".js": "text/javascript",
    ".bcmap": "application/octet-stream",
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

// https://vite.dev/config/
export default defineConfig(
  async ({ mode }): Promise<UserConfig> => ({
    test: {
      exclude: SPEC_EXCLUDE,
      // A run outside the gate takes 4 workers, so it leaves the gate the
      // rest of the machine. XTASK_VITEST_WORKERS is the one knob: a
      // count or a share ("100%" in the gate). Each project inherits this, and
      // vitest ranks a project's own value above `--maxWorkers`, so the flag
      // never reaches a project. Each Stryker runner takes one worker, as its
      // own `maxWorkers: 1` would, since Stryker runs several runners at once.
      maxWorkers:
        process.env.XTASK_VITEST_WORKERS ??
        (process.env.STRYKER_MUTATOR_WORKER ? 1 : 4),
      projects: [
        {
          extends: true,
          test: {
            name: "app",
            setupFiles: [
              "tests/unmount-timers.setup.ts",
              "tests/serve-folder.setup.ts",
            ],
            exclude: [
              ...SPEC_EXCLUDE,
              ...PHONE_SPECS,
              ...DESKTOP_LINK_SPECS,
              ...PHONE_MARKUP_SPECS,
              ...REAL_PROGRAM_SPECS,
              // The cleanup wrapper runs this whole suite under its Node config.
              "tests/page-server.test.ts",
            ],
          },
        },
        {
          extends: true,
          test: {
            name: "phone-routing",
            include: PHONE_SPECS_ON_THE_DESKTOP_GRAPH,
          },
        },
        {
          extends: true,
          plugins: [mobileIpcRedirect()],
          test: {
            name: "phone",
            include: PHONE_SPECS,
            setupFiles: ["tests/unmount-timers.setup.ts"],
            exclude: [
              ...SPEC_EXCLUDE,
              ...PHONE_SPECS_ON_THE_DESKTOP_GRAPH,
              ...DESKTOP_LINK_SPECS,
            ],
            server: { deps: { inline: [/[\\/]@tauri-apps[\\/]/] } },
          },
        },
        // A spread is not checked against the list it lands in, so the project
        // names its own type: inferred alone, `extends: true` widens to boolean.
        ...(process.env.HYLLA_DESKTOP_RPC_BRIDGE
          ? [
              {
                extends: true,
                // The phone's own module graph, as `phone` runs on: a board
                // session there reaches the desktop through the IPC shim.
                plugins: [mobileIpcRedirect()],
                test: {
                  name: "desktop-link",
                  include: DESKTOP_LINK_SPECS,
                  // Its specs pair as one phone with one real desktop, which
                  // holds one session per device: run together, one is refused.
                  fileParallelism: false,
                  server: { deps: { inline: [/[\\/]@tauri-apps[\\/]/] } },
                },
              } satisfies TestProjectInlineConfiguration,
            ]
          : []),
        ...(process.env.HYLLA_PHONE_MARKUP_BRIDGE
          ? [
              {
                extends: true,
                test: {
                  name: "phone-markup",
                  include: PHONE_MARKUP_SPECS,
                  // Its Rust test serves one real bridge and drives it one
                  // spec at a time, as desktop-link does.
                  fileParallelism: false,
                },
              } satisfies TestProjectInlineConfiguration,
            ]
          : []),
        ...(process.env.XTASK_VITEST_REAL_PROGRAMS === "1"
          ? [
              {
                extends: true,
                test: {
                  name: "real-programs",
                  include: REAL_PROGRAM_SPECS,
                  environment: "node",
                  // One real program at a time, on one worker: none waits
                  // behind another's start.
                  fileParallelism: false,
                  maxWorkers: 1,
                },
              } satisfies TestProjectInlineConfiguration,
            ]
          : []),
      ],
    },
    plugins: [
      babel({
        presets: [reactCompilerPreset({ target: "19" })],
      }),
      react(),
      tailwindcss(),
      pdfjsData(),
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
          // Paired settings also load the desktop shell under the phone graph.
          optimizeDeps: {
            entries: ["mobile.html", "index.html"],
            include: drawingDeps,
            exclude: TAURI_PACKAGES,
          },
          cacheDir: "node_modules/.vite-mobile",
        }
      : {
          // Browser fixtures import this outside the HTML entry graph, so their
          // mocks dependency must be known before they mount.
          optimizeDeps: { include: ["@tauri-apps/api/mocks", ...drawingDeps] },
        }),
    resolve: {
      alias: {
        "@": path.resolve(import.meta.dirname, "./src"),
        // gl-bench's `browser` entry is a UMD global without an ESM default
        // export; Cosmos imports its documented `module` entry as default.
        "gl-bench": glBenchEsm,
        // Shim keeps the ~117 kB CJS protocol package out of the bundle.
        "vscode-languageserver-protocol": path.resolve(
          import.meta.dirname,
          "./src/modules/lsp/lib/protocolShim.ts",
        ),
        // The profiling renderer is the production one plus render timings.
        ...(builtPage ? { "react-dom/client": "react-dom/profiling" } : {}),
      },
    },
    build: {
      // The no-fonts gate uses the dynamic entry's resolved source identity,
      // never a guessed chunk name, to locate pdf.js's runtime font encoder.
      manifest: true,
      target:
        process.env.TAURI_ENV_PLATFORM === "windows" ? "chrome120" : "es2022",
      chunkSizeWarningLimit: 1500,
      // The phone app ships alone: none of the desktop windows' entries (and the
      // pty/fs/git commands they reach) may land in the mobile frontendDist.
      ...(mode === "mobile" ? { outDir: "dist-mobile" } : {}),
      ...(builtPage ? { outDir: "dist-built-page" } : {}),
      rolldownOptions: {
        input:
          mode === "mobile"
            ? { mobile: path.resolve(import.meta.dirname, "mobile.html") }
            : {
                main: path.resolve(import.meta.dirname, "index.html"),
                settings: path.resolve(import.meta.dirname, "settings.html"),
                // No graph.html or kanban.html: the graph and the board are
                // panes of the one app window, so a shipped build
                // carries no page that opens either alone. Both pages stay for
                // `vite dev`, where Playwright drives them without Tauri.
                ...(builtPage
                  ? { kanban: path.resolve(import.meta.dirname, "kanban.html") }
                  : {}),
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
          // A probe names components by their function's `name`.
          ...(builtPage ? { keepNames: true } : {}),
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
