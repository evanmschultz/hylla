/**
 * vitest.config.ts — Vitest configuration for Hylla FE component unit tests.
 *
 * DEPENDENCY GAPS — orch must resolve before running `pnpm test:unit` with
 * component specs:
 *
 *   1. jsdom: `pnpm add -D jsdom`
 *      Required for DOM environment. Without it, component tests skip via
 *      `--passWithNoTests`; adding jsdom activates the @vitest-environment
 *      jsdom docblock in component-shape.vitest.tsx.
 *
 *   2. vite-plugin-solid: `pnpm add -D vite-plugin-solid`
 *      Required for SolidJS JSX transform in Vitest. It is present as a
 *      transitive dep of @astrojs/solid-js but is NOT hoisted — Vitest
 *      cannot import it without a direct devDependency declaration.
 *      Until this lands, the plugin() call below will throw MODULE_NOT_FOUND.
 *
 * Both gaps are intentionally recorded here per A5 (FE Mage coverage gap
 * must be recorded rather than bypassed). Orch adds the deps; builders do
 * not run `pnpm add`.
 *
 * Wails IPC: component tests NEVER start the live backend. They use
 * `vi.stubGlobal('go', ...)` from go-stub.ts. Live-backend integration
 * is owned exclusively by Playwright targeting http://localhost:34917.
 */

import { defineConfig } from 'vitest/config';
// vite-plugin-solid must be a direct devDependency (gap above).
// eslint-disable-next-line @typescript-eslint/ban-ts-comment
// @ts-ignore — unresolved until `pnpm add -D vite-plugin-solid` runs
import solid from 'vite-plugin-solid';

export default defineConfig({
  plugins: [solid()],
  test: {
    // jsdom required for component rendering (gap above).
    environment: 'jsdom',
    include: ['tests/**/*.vitest.{ts,tsx}'],
    globals: true,
  },
});
