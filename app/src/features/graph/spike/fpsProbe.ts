import type Sigma from "sigma";

/** Machine-readable spike result — read by Playwright via `window.__spikeReport`. */
export interface SpikeReport {
  /** node count for this run. */
  n: number;
  /** edge count actually generated. */
  edges: number;
  /** "chromium" | "webkit" — filled by the probe caller from UA hint. */
  engine: string;
  /** FA2 settle wall-clock ms. */
  settleMs: number | null;
  /** median frames-per-second across the scripted pan/zoom. */
  fpsP50: number;
  /** 95th-percentile-slowest fps (i.e. p95 of frame time). */
  fpsP95: number;
  /** raw per-frame fps samples (120). */
  samples: number[];
  /** hover-pick latency ms, or null when not measured (not a cheap public API). */
  hoverPickMs: number | null;
}

declare global {
  interface Window {
    /** Populated once the spike finishes its probe; Playwright polls for it. */
    __spikeReport?: SpikeReport;
    /** true while probing — lets tests wait deterministically. */
    __spikeReady?: boolean;
  }
}

/** percentile from an unsorted numeric array (linear interpolation-free, nearest-rank). */
function percentile(values: number[], p: number): number {
  const s = [...values].sort((a, b) => a - b);
  const idx = Math.min(s.length - 1, Math.floor((p / 100) * s.length));
  return s[idx];
}

/**
 * Scripted camera pan+zoom FPS probe.
 *
 * WHY drive the camera per-rAF (vs `camera.animate`): we need a fixed 120-frame
 * sample under continuous re-render load and exact per-frame dt. Each frame
 * mutates camera state (sine pan + sine zoom) which forces sigma to repaint;
 * dt between rAF callbacks => real render fps at this N. Deterministic script =>
 * comparable across engines/scales.
 */
export function runFpsProbe(
  sigma: Sigma,
  meta: { n: number; edges: number; engine: string; settleMs: number | null },
): Promise<SpikeReport> {
  const camera = sigma.getCamera();
  const FRAMES = 120;
  const timestamps: number[] = [];

  return new Promise((resolve) => {
    let i = 0;
    const step = (t: number) => {
      timestamps.push(t);
      // Scripted trajectory: zoom oscillates 0.4..1.6, pan traces a small orbit.
      const phase = (i / FRAMES) * Math.PI * 2;
      camera.setState({
        x: 0.5 + Math.sin(phase) * 0.15,
        y: 0.5 + Math.cos(phase) * 0.15,
        ratio: 1.0 + Math.sin(phase) * 0.6,
        angle: 0,
      });
      i++;
      if (i <= FRAMES) {
        requestAnimationFrame(step);
      } else {
        const samples: number[] = [];
        for (let k = 1; k < timestamps.length; k++) {
          const dt = timestamps[k] - timestamps[k - 1];
          if (dt > 0) samples.push(1000 / dt);
        }
        const report: SpikeReport = {
          n: meta.n,
          edges: meta.edges,
          engine: meta.engine,
          settleMs: meta.settleMs,
          // p50 fps = median; p95 fps = the slow tail (5th percentile of fps).
          fpsP50: Math.round(percentile(samples, 50)),
          fpsP95: Math.round(percentile(samples, 5)),
          samples: samples.map((s) => Math.round(s)),
          hoverPickMs: null,
        };
        window.__spikeReport = report;
        window.__spikeReady = true;
        resolve(report);
      }
    };
    requestAnimationFrame(step);
  });
}
