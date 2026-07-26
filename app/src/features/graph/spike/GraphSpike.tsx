import "@react-sigma/core/lib/style.css";

import { SigmaContainer, useLoadGraph, useSigma } from "@react-sigma/core";
import { useEffect, useMemo } from "react";
import { EdgeArrowProgram } from "sigma/rendering";
import type { Settings } from "sigma/settings";
import { runFpsProbe } from "./fpsProbe";
import { COMMUNITY_COLORS, generateSpikeGraph } from "./generateGraph";
import { useFa2Layout } from "./useFa2Layout";

/** FA2 settle wall-clock budget (ms) before the FPS probe fires. */
const SETTLE_BUDGET_MS = 4000;

/**
 * GraphView de-risk spike: sigma.js WebGL render of a synthetic KG at scale.
 *
 * WHY this is the seed (not throwaway): community-color nodeReducer, arrow
 * edges, dark theme, FA2 worker + a machine-readable FPS probe are exactly the
 * primitives the real GraphView needs; the spike proves the sigma/graphology
 * stack (DL-8) holds at 50k nodes before we build the product view on it.
 */
export interface GraphSpikeProps {
  /** node count — driven by `?n=` on the dev entry. */
  n: number;
  /** engine label ("chromium"/"webkit") surfaced into the report. */
  engine: string;
}

/**
 * Sigma settings: WebGL arrow edges + dark canvas + per-node community color.
 * `nodeReducer` re-derives color from `community` each frame — the seam the
 * real view will use for selection/dimming; here it just proves the hook.
 */
function useSigmaSettings(): Partial<Settings> {
  return useMemo(
    () => ({
      defaultEdgeType: "arrow",
      edgeProgramClasses: { arrow: EdgeArrowProgram },
      labelColor: { color: "#e5e5e5" },
      labelDensity: 0.06, // sparse labels — 50k labels would tank fps
      labelRenderedSizeThreshold: 12,
      defaultNodeColor: "#a9a9a9",
      defaultEdgeColor: "#333333",
      // Community-colored node reducer (product seam for highlight/dim later).
      nodeReducer: (_key: string, data: Record<string, unknown>) => ({
        ...data,
        color:
          COMMUNITY_COLORS[
            (data.community as number) % COMMUNITY_COLORS.length
          ] ?? "#a9a9a9",
      }),
      // Fade edges toward their target color so hubs stay legible at density.
      edgeReducer: (_key: string, data: Record<string, unknown>) => ({
        ...data,
        color: "#2a2a2a",
      }),
    }),
    [],
  );
}

/**
 * Inner controller (must live under SigmaContainer to use its hooks):
 * loads the generated graph, runs FA2 to a fixed budget, then fires the probe.
 */
function SpikeController({ n, engine }: GraphSpikeProps) {
  const loadGraph = useLoadGraph();
  const sigma = useSigma();
  const graph = useMemo(() => generateSpikeGraph({ n }), [n]);

  // Load once per graph instance. Idempotent under strict double-mount:
  // loadGraph replaces the sigma graph wholesale.
  useEffect(() => {
    loadGraph(graph);
  }, [graph, loadGraph]);

  const { settled, settleMs } = useFa2Layout(graph, SETTLE_BUDGET_MS);

  useEffect(() => {
    if (!settled) return;
    let cancelled = false;
    // Refresh so the settled FA2 positions are painted before we measure.
    sigma.refresh();
    void runFpsProbe(sigma, {
      n,
      edges: graph.size,
      engine,
      settleMs,
    }).then((r) => {
      if (!cancelled) console.info("[spike] report", r);
    });
    return () => {
      cancelled = true;
    };
  }, [settled, sigma, graph, n, engine, settleMs]);

  return null;
}

/** Root spike surface: full-viewport dark sigma canvas + probe controller. */
export function GraphSpike({ n, engine }: GraphSpikeProps) {
  const settings = useSigmaSettings();
  return (
    <SigmaContainer
      settings={settings}
      style={{ height: "100vh", width: "100vw", background: "#0a0a0a" }}
    >
      <SpikeController n={n} engine={engine} />
    </SigmaContainer>
  );
}
