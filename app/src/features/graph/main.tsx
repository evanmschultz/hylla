import "../../styles/globals.css";

import { LoadFailedBoundary } from "@/components/LoadFailedBoundary";
import { Spinner } from "@/components/ui/spinner";
import { lazyWithRetry } from "@/lib/lazyWithRetry";
import { VIEW_NAME } from "@/lib/viewNames";
import { paintStoredTheme } from "@/modules/theme/fastPath";
import * as React from "react";
import ReactDOM from "react-dom/client";

/**
 * Standalone graph route, served by `vite dev` only and never shipped. The app
 * mounts the graph as a region of its one window; this route bypasses
 * main.tsx's Tauri pty/launchDir bootstrap so the page runs alone under
 * Playwright in a plain browser.
 *
 * StrictMode ON: the WebGL renderer mount MUST survive React 19 strict
 * double-invoke. This shell proves the Suspense/error-boundary
 * scaffold double-mounts clean; GraphCanvas owns its renderer's own safety.
 *
 * NO ThemeProvider here: its store bootstrap calls Tauri `invoke`, which throws
 * in a plain browser (vite dev / Playwright). `paintStoredTheme` reads the same
 * mirrored mode + theme id from `localStorage` with no backend call, so this
 * route wears the user's theme rather than the shadcn defaults — including the
 * `color-scheme` every browser-painted control follows.
 *
 * WHY lazy: cosmos.gl/luma.gl/graphology are heavy; React.lazy keeps them out
 * of this route's eager modulepreload — they load when GraphPage mounts.
 */
const GraphPage = lazyWithRetry(
  () =>
    // `?__forceGraphError` = deterministic chunk-load-failure injection for the
    // error-boundary acceptance test. Gated to `import.meta.env.DEV` so the crash
    // branch is DCE'd out of the production build (never ships test scaffolding);
    // Playwright exercises it against `vite dev` where DEV is true. Real path keeps
    // `import()` so the lazy chunk is genuinely emitted.
    import.meta.env.DEV &&
    new URLSearchParams(window.location.search).has("__forceGraphError")
      ? Promise.reject(new Error("forced graph chunk load failure"))
      : // `?flowbench=<boxes>x<levels>`: the flow surface's bench, dev only.
        import.meta.env.DEV &&
          new URLSearchParams(window.location.search).has("flowbench")
        ? import("../flow/FlowBench")
        : // `?flowboard=<card id>`: the board's flow view around that card, dev only.
          import.meta.env.DEV &&
            new URLSearchParams(window.location.search).has("flowboard")
          ? import("../flow/BoardFlow")
          : import.meta.env.VITE_GRAPH_INSPECTION_COMPARISON === "true" &&
              new URLSearchParams(window.location.search).get("inspection") ===
                "compare"
            ? import("./NodeInspectionComparison")
            : import("./GraphPage"),
  { what: "the graph" },
);

/** Suspense fallback while the lazy 'graph' chunk resolves. */
function GraphFallback(): React.ReactElement {
  return (
    <div
      className="flex min-h-dvh items-center justify-center"
      role="status"
      aria-label={`Loading ${VIEW_NAME.graph.toLowerCase()}`}
    >
      <Spinner className="size-6" />
    </div>
  );
}

// Fail loud if the mount point is missing (bad/renamed graph.html) rather than
// letting an `as HTMLElement` cast feed `null` into `createRoot` — that throws a
// bare, source-less `TypeError` deep in React. An explicit throw names the cause.
const graphRoot = document.getElementById("graph-root");
if (!graphRoot) {
  throw new Error(
    "standalone graph route: #graph-root missing from graph.html — cannot mount",
  );
}

paintStoredTheme(document.documentElement);

// The page is a region inside the app, so the standalone route supplies the
// one `main` landmark itself.
ReactDOM.createRoot(graphRoot).render(
  <React.StrictMode>
    <main>
      {/* A load that failed or a crash shows as an alert, never console-only. */}
      <LoadFailedBoundary
        title={VIEW_NAME.graph}
        className="flex min-h-dvh items-center justify-center p-6"
        onRetry={GraphPage.retry}
        crashLog="standalone graph route crashed:"
      >
        <React.Suspense fallback={<GraphFallback />}>
          <GraphPage.Page />
        </React.Suspense>
      </LoadFailedBoundary>
    </main>
  </React.StrictMode>,
);
