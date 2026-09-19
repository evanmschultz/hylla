import "../../styles/globals.css";

import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Spinner } from "@/components/ui/spinner";
import * as React from "react";
import ReactDOM from "react-dom/client";

/**
 * Production entry for the kanban window. Separate HTML route (graph.html
 * idiom) → own eager bundle (vite rolldownOptions.input.kanban) distinct from
 * the main + graph windows, and boots in a plain browser (vite dev /
 * Playwright) with NO Tauri `invoke` on the critical path.
 *
 * NO ThemeProvider here (graph idiom): its store bootstrap calls Tauri
 * `invoke`, which throws in a plain browser. Theme class + bg are set pre-paint
 * by kanban.html's inline script instead.
 *
 * StrictMode ON: the K8 board UI must survive React 19 strict double-invoke
 * (terax-inherited), so the shell locks a strict-clean Suspense/error-boundary
 * scaffold now rather than retrofitting it later.
 *
 * WHY lazy import: keeps the board + its poll stack out of this window's eager
 * modulepreload — it loads on demand once KanbanBoard mounts, proving the eager
 * budget stays free of the graph/xterm stacks.
 */

const KanbanBoard = React.lazy(() => import("./KanbanPage"));

/**
 * Catches lazy-chunk load rejection + render crashes below the Suspense
 * boundary and surfaces them as a `[role="alert"]` (never console-only) so the
 * failure is user-visible. Guards genuine chunk-load / render faults; no test
 * scaffolding injects a synthetic failure (the live poller's own error surface
 * covers the backend-unreachable path in KanbanPage).
 */
class KanbanErrorBoundary extends React.Component<
  { children: React.ReactNode },
  { error: Error | null }
> {
  state: { error: Error | null } = { error: null };

  static getDerivedStateFromError(error: Error): { error: Error } {
    return { error };
  }

  componentDidCatch(error: Error): void {
    // Keep the console trace for devtools; the alert below is the user surface.
    console.error("kanban window crashed:", error);
  }

  render(): React.ReactNode {
    const { error } = this.state;
    if (error) {
      return (
        <div className="flex min-h-dvh items-center justify-center p-6">
          <Alert variant="destructive" data-tone="error" className="max-w-md">
            <AlertTitle>Kanban failed to load</AlertTitle>
            <AlertDescription>{error.message}</AlertDescription>
          </Alert>
        </div>
      );
    }
    return this.props.children;
  }
}

/** Suspense fallback while the lazy board chunk resolves. */
function KanbanFallback(): React.ReactElement {
  return (
    <div
      className="flex min-h-dvh items-center justify-center"
      role="status"
      aria-label="Loading kanban"
    >
      <Spinner className="size-6" />
    </div>
  );
}

// Fail loud if the mount point is missing (bad/renamed kanban.html) rather than
// feeding `null` into `createRoot` — that throws a bare, source-less TypeError
// deep in React. An explicit throw names the cause.
const kanbanRoot = document.getElementById("kanban-root");
if (!kanbanRoot) {
  throw new Error(
    "kanban window bootstrap: #kanban-root missing from kanban.html — cannot mount",
  );
}

ReactDOM.createRoot(kanbanRoot).render(
  <React.StrictMode>
    <KanbanErrorBoundary>
      <React.Suspense fallback={<KanbanFallback />}>
        <KanbanBoard />
      </React.Suspense>
    </KanbanErrorBoundary>
  </React.StrictMode>,
);
