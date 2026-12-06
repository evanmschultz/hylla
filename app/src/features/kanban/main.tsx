import "../../styles/globals.css";

import { SidebarViewActions } from "@/app/components/ViewActions";
import { LoadFailedBoundary } from "@/components/LoadFailedBoundary";
import { Spinner } from "@/components/ui/spinner";
import { startDeviceDrafts } from "@/lib/fieldDraft";
import { createHyllaClient } from "@/lib/hylla";
import { lazyWithRetry } from "@/lib/lazyWithRetry";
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
 * budget stays free of the graph/xterm stacks. A load that fails once is tried
 * again, so a busy dev server never leaves the board crashed.
 */

const KanbanBoard = lazyWithRetry(() => import("./KanbanPage"), {
  what: "the board",
});

// The board's kept words come from the devserver's recovery store here.
startDeviceDrafts(createHyllaClient());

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

// `?frame=sidebar` frames the board as the app's sidebar does: its header
// also holds the app's Expand button, so a browser test measures that row.
const frameActions =
  new URLSearchParams(window.location.search).get("frame") === "sidebar" ? (
    <SidebarViewActions name={VIEW_NAME.kanban} onExpand={() => {}} />
  ) : undefined;

// The page is a region inside the app, so the standalone route supplies the
// one `main` landmark itself.
ReactDOM.createRoot(kanbanRoot).render(
  <React.StrictMode>
    <main className="@container">
      {/* A load that failed or a crash shows as an alert, never console-only. */}
      <LoadFailedBoundary
        title={VIEW_NAME.kanban}
        className="flex min-h-dvh items-center justify-center p-6"
        onRetry={KanbanBoard.retry}
        crashLog="standalone kanban route crashed:"
      >
        <React.Suspense fallback={<KanbanFallback />}>
          <KanbanBoard.Page actions={frameActions} />
        </React.Suspense>
      </LoadFailedBoundary>
    </main>
  </React.StrictMode>,
);
