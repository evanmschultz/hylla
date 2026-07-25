import "../../styles/globals.css";

import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Spinner } from "@/components/ui/spinner";
import * as React from "react";
import ReactDOM from "react-dom/client";

/**
 * Production entry for the graph window. Separate HTML route (terax
 * settings.html idiom) → bypasses main.tsx's Tauri pty/launchDir bootstrap so
 * it runs under Playwright in a plain browser AND ships as its own eager bundle
 * (vite rolldownOptions.input.graph) distinct from the main window.
 *
 * StrictMode ON (unlike the spike): the eventual Sigma mount MUST survive React
 * 19 strict double-invoke (terax-inherited), so FE1b/c inherit a strict shell
 * from unit one rather than retrofitting it. This shell only proves the
 * Suspense/error-boundary scaffold double-mounts clean; the Sigma renderer's own
 * double-mount safety is FE1b/c's to establish once it actually mounts.
 *
 * NO ThemeProvider here (spike idiom): its store bootstrap calls Tauri `invoke`,
 * which throws in a plain browser (vite dev / Playwright). Theme class + bg are
 * set by graph.html's inline pre-hydration script instead.
 *
 * WHY lazy: sigma/graphology/@react-sigma are heavy; React.lazy + the 'graph'
 * manualChunk keep them out of this window's eager modulepreload — they load
 * on demand when GraphPage mounts.
 */
const GraphPage = React.lazy(() =>
  // `?__forceGraphError` = deterministic chunk-load-failure injection for the
  // error-boundary acceptance test. Gated to `import.meta.env.DEV` so the crash
  // branch is DCE'd out of the production build (never ships test scaffolding);
  // Playwright exercises it against `vite dev` where DEV is true. Real path keeps
  // `import()` so the lazy chunk is genuinely emitted.
  import.meta.env.DEV &&
  new URLSearchParams(window.location.search).has("__forceGraphError")
    ? Promise.reject(new Error("forced graph chunk load failure"))
    : import("./GraphPage"),
);

/**
 * Catches lazy-chunk load rejection + render crashes below the Suspense
 * boundary and surfaces them as a `[role="alert"]` (never console-only) so the
 * failure is user-visible + Playwright-assertable.
 */
class GraphErrorBoundary extends React.Component<
  { children: React.ReactNode },
  { error: Error | null }
> {
  state: { error: Error | null } = { error: null };

  static getDerivedStateFromError(error: Error): { error: Error } {
    return { error };
  }

  componentDidCatch(error: Error): void {
    // Keep the console trace for devtools; the alert below is the user surface.
    console.error("graph window crashed:", error);
  }

  render(): React.ReactNode {
    const { error } = this.state;
    if (error) {
      return (
        <div className="flex min-h-dvh items-center justify-center p-6">
          <Alert variant="destructive" data-tone="error" className="max-w-md">
            <AlertTitle>Graph failed to load</AlertTitle>
            <AlertDescription>{error.message}</AlertDescription>
          </Alert>
        </div>
      );
    }
    return this.props.children;
  }
}

/** Suspense fallback while the lazy 'graph' chunk resolves. */
function GraphFallback(): React.ReactElement {
  return (
    <div
      className="flex min-h-dvh items-center justify-center"
      role="status"
      aria-label="Loading graph"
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
    "graph window bootstrap: #graph-root missing from graph.html — cannot mount",
  );
}

ReactDOM.createRoot(graphRoot).render(
  <React.StrictMode>
    <GraphErrorBoundary>
      <React.Suspense fallback={<GraphFallback />}>
        <GraphPage />
      </React.Suspense>
    </GraphErrorBoundary>
  </React.StrictMode>,
);
