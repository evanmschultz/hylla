import Graph from "graphology";
import * as React from "react";
import Sigma from "sigma";

/**
 * Placeholder graph page — the lazy 'graph' chunk's default export (FE1b/c
 * replace the body with the real Sigma-mounted, backend-fed renderer).
 *
 * WHY it imports graphology + sigma now: it anchors the vite manualChunks
 * routing (both land in the on-demand 'graph' chunk, NOT the eager graph-window
 * bundle) from unit one, so FE1b/c inherit a proven split rather than
 * discovering sigma leaked into eager preload later.
 */
export default function GraphPage(): React.ReactElement {
  // Runtime refs keep graphology + sigma in the emitted chunk (defeats DCE);
  // a bare empty model is the honest zero-state until FE1b wires the backend.
  const nodeCount = React.useMemo(() => new Graph().order, []);
  const rendererReady = typeof Sigma === "function";

  return (
    <main className="flex min-h-dvh items-center justify-center p-6">
      <div className="text-center text-sm text-muted-foreground">
        <p>Graph window</p>
        <p data-testid="graph-placeholder-status">
          nodes: {nodeCount} · renderer: {rendererReady ? "ready" : "missing"}
        </p>
      </div>
    </main>
  );
}
