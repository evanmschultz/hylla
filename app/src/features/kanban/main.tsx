import "../../styles/globals.css";

import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Spinner } from "@/components/ui/spinner";
import { startDeviceDrafts } from "@/lib/fieldDraft";
import { createHyllaClient } from "@/lib/hylla";
import { VIEW_NAME } from "@/lib/viewNames";
import { useWorkingFolder } from "@/lib/workingFolder";
import { paintStoredTheme } from "@/modules/theme/fastPath";
import * as React from "react";
import ReactDOM from "react-dom/client";

/**
 * Standalone board route, served by `vite dev` only and never shipped. The app
 * mounts the board as a region of its one window; this route boots it alone in
 * a plain browser (Playwright) with NO Tauri `invoke` on the critical path.
 *
 * NO ThemeProvider here: its store bootstrap calls Tauri `invoke`, which
 * throws in a plain browser. `paintStoredTheme` reads the mirrored mode and
 * theme id from `localStorage`, so the page wears the user's theme.
 *
 * StrictMode ON: the K8 board UI must survive React 19 strict double-invoke,
 * so the shell locks a strict-clean Suspense/error-boundary scaffold.
 *
 * WHY lazy import: keeps the board + its poll stack out of this route's eager
 * modulepreload — it loads on demand once KanbanBoard mounts, proving the eager
 * budget stays free of the graph/xterm stacks.
 */

const KanbanBoard = React.lazy(() => import("./KanbanPage"));

// The board's kept words come from the devserver's recovery store here.
startDeviceDrafts(createHyllaClient());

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
    console.error("standalone kanban route crashed:", error);
  }

  render(): React.ReactNode {
    const { error } = this.state;
    if (error) {
      return (
        <div className="flex min-h-dvh items-center justify-center p-6">
          <Alert variant="destructive" data-tone="error" className="max-w-md">
            <AlertTitle>{VIEW_NAME.kanban} failed to load</AlertTitle>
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
      aria-label={`Loading ${VIEW_NAME.kanban.toLowerCase()}`}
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
    "standalone kanban route: #kanban-root missing from kanban.html — cannot mount",
  );
}

paintStoredTheme(document.documentElement);

// No shell here says which folder is open, so a new attachment would have no
// project; `?dir=` names the folder the app's explorer would show.
const workingDir = new URLSearchParams(window.location.search).get("dir");
if (workingDir !== null && workingDir !== "") {
  useWorkingFolder.getState().set(workingDir);
}

// The page is a region inside the app, so the standalone route supplies the
// one `main` landmark itself.
ReactDOM.createRoot(kanbanRoot).render(
  <React.StrictMode>
    <main className="@container">
      <KanbanErrorBoundary>
        <React.Suspense fallback={<KanbanFallback />}>
          <KanbanBoard />
        </React.Suspense>
      </KanbanErrorBoundary>
    </main>
  </React.StrictMode>,
);
