import { writeFileSync } from "node:fs";
import path from "node:path";
import { expect, it } from "vitest";
import { WebDriver } from "./webdriver";

const driver = process.env.HYLLA_REALAPP_WEBDRIVER;
const shots = process.env.HYLLA_REALAPP_SHOTS;

it.skipIf(!driver)(
  "reopens a million-node map without stacking drawings",
  async () => {
    if (!driver) throw new Error("A test desktop is required");
    const wd = await WebDriver.open(driver);
    const click = async (css: string) =>
      wd.click(await wd.until(css, () => wd.find(css)));
    try {
      for (let pass = 1; pass <= 3; pass++) {
        const start = Date.now();
        await click('[data-testid="open-graph"]');
        const result = await wd.until(
          "graph drawing or error",
          () =>
            wd.run<{
              error: string | null;
              summary: string;
              canvases: number;
            } | null>(`
        const frame = document.querySelector('[data-testid="graph-frame"]');
        const summary = frame?.querySelector('[data-testid="graph-data-summary"]')?.textContent ?? '';
        const error = document.body.innerText.includes('Copy source') ? 'shader window' :
          frame?.querySelector('[data-testid="graph-canvas-root"] [role=alert], [data-tone=error]')?.textContent;
        if (!error && !summary.includes('renderer: ready')) return null;
        return {error: error ?? null, summary, canvases: frame?.querySelectorAll('[data-testid="cosmos-graph"] canvas').length ?? 0};
      `),
          240_000,
        );
        console.log(`Graph ${pass}: ${Date.now() - start} ms`, result);
        if (shots)
          writeFileSync(
            path.join(shots, `graph-${pass}.png`),
            await wd.screenshot(),
          );
        expect(result.error).toBeNull();
        expect(
          Number(/rendered: (\d+)/.exec(result.summary)?.[1]),
        ).toBeGreaterThanOrEqual(1_000_000);
        expect(result.canvases).toBe(1);
        if (pass === 1) {
          const counts = await wd.runAsync<number[]>(`
            const done = arguments[arguments.length - 1];
            const select = document.querySelector('[data-testid="search-kind"]');
            const canvas = document.querySelector('[data-testid="cosmos-graph"] canvas');
            const count = () => Number(document.querySelector('[data-testid="graph-visible-count"]')?.textContent.split(': ')[1]);
            const change = index => new Promise(resolve => {
              select.selectedIndex = index;
              select.dispatchEvent(new Event('change', {bubbles: true}));
              requestAnimationFrame(() => requestAnimationFrame(() => resolve(count())));
            });
            (async () => {
              const all = count();
              const counts = [all];
              for (let cycle = 0; cycle < 20; cycle++) {
                counts.push(await change(1), await change(0));
                if (!canvas.isConnected || canvas.getContext('webgl2').isContextLost()) return done([]);
              }
              done(counts);
            })().catch(() => done([]));
          `);
          expect(counts).toHaveLength(41);
          expect(counts[1]).toBeGreaterThan(0);
          expect(counts[1]).toBeLessThan(counts[0]);
          for (const [index, count] of counts.entries()) {
            expect(count).toBe(counts[index % 2]);
          }
        }
        await click('[aria-label="Move graph to sidebar"]');
        await wd.until("graph unmounted", () =>
          wd.run<boolean | null>(
            `return document.querySelector('[data-testid="graph-frame"]') ? null : true;`,
          ),
        );
        console.log(`Graph ${pass} closed`);
      }
    } finally {
      await wd.close();
    }
  },
  840_000,
);
