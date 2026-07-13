import type Graph from "graphology";
import FA2Layout from "graphology-layout-forceatlas2/worker";
import forceAtlas2 from "graphology-layout-forceatlas2";
import { useEffect, useRef, useState } from "react";

/**
 * FA2 worker-layout controller for the spike.
 *
 * WHY worker (not sync `forceAtlas2.assign`): 50k nodes blocks the main thread
 * for seconds; the supervisor runs FA2 in a Web Worker so sigma keeps painting.
 * `inferSettings` scales gravity/scaling to N; `barnesHutOptimize` = O(n log n)
 * approximation (mandatory above ~a few k nodes).
 *
 * Fixed settle budget: FA2 never converges to a fixed point, so we run for a
 * wall-clock budget then `stop()` — deterministic-ish end state for FPS probing.
 *
 * React 19 strict-mode double-mount safe: each mount builds its OWN supervisor;
 * cleanup `kill()`s it (frees the worker). A leaked worker from mount #1 is
 * killed before mount #2's runs, so no two supervisors mutate one graph.
 */
export interface Fa2Result {
  /** true once the settle budget elapsed and the worker was stopped. */
  settled: boolean;
  /** measured wall-clock ms the worker ran before stop (settle time). */
  settleMs: number | null;
}

/**
 * Run FA2 in a worker over `graph` for `budgetMs`, then stop.
 * Returns settle state for the FPS probe to gate on.
 */
export function useFa2Layout(
  graph: Graph | null,
  budgetMs: number,
): Fa2Result {
  const [settled, setSettled] = useState(false);
  const [settleMs, setSettleMs] = useState<number | null>(null);
  const layoutRef = useRef<FA2Layout | null>(null);

  useEffect(() => {
    if (!graph) return;
    setSettled(false);
    setSettleMs(null);

    const settings = {
      ...forceAtlas2.inferSettings(graph),
      barnesHutOptimize: true,
    };
    const layout = new FA2Layout(graph, { settings });
    layoutRef.current = layout;

    const started = performance.now();
    layout.start();
    const timer = window.setTimeout(() => {
      layout.stop();
      setSettleMs(performance.now() - started);
      setSettled(true);
    }, budgetMs);

    return () => {
      window.clearTimeout(timer);
      // kill() (not just stop()) terminates the underlying worker — required so
      // strict-mode's throwaway first mount leaks nothing.
      layout.kill();
      layoutRef.current = null;
    };
  }, [graph, budgetMs]);

  return { settled, settleMs };
}
