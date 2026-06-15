/**
 * go-stub.ts -- Vitest helper that stubs the Wails-injected window.go bridge.
 *
 * Usage: call `installGoStub()` in a `beforeEach` / `beforeAll` block.
 * Call `removeGoStub()` in the matching `afterEach` / `afterAll` if needed.
 *
 * Surface stubbed: `window.go.main.App` -- scoped strictly to the methods
 * declared in `ui/frontend/src/types/wails.d.ts`:
 *   - Ping(): Promise<string>
 *   - GetArtifact(ref): Promise<ArtifactDTO>
 *   - GraphForArtifact(artifactID, branch): Promise<GraphDTOWails>
 *
 * Wails port reference: live backend binds at http://localhost:34917 (set via
 * `wails dev -devserver localhost:34917` in magefile.go UiDev). Component
 * tests NEVER contact that port; the stub replaces the bridge entirely.
 *
 * Complement vs replace: this stub enables isolated component tests only.
 * Live-backend Playwright at http://localhost:34917 remains the mandatory
 * integration gate (see ui/frontend/tests/smoke.spec.ts + a11y.spec.ts).
 */

/// <reference types="vitest/globals" />

import type { ArtifactDTO, GraphDTOWails } from '../../src/types/wails';

/** Minimal stub matching the window.go.main.App surface. */
export const goStub = {
  main: {
    App: {
      /** Returns the deterministic Ping sentinel from ui/main.go App.Ping(). */
      Ping: vi.fn((): Promise<string> =>
        Promise.resolve('pong from hylla wails host'),
      ),
      /** Returns a deterministic ArtifactDTO for seeded ref "github.com/evanmschultz/hylla@polyglot-foundation". */
      GetArtifact: vi.fn((_ref: string): Promise<ArtifactDTO> =>
        Promise.resolve({
          sourceURL: 'https://github.com/evanmschultz/hylla',
          ingestTimestamp: '2026-05-26T20:00:00Z',
          contentHash: 'stub-hash',
          description: 'Stub artifact for ArtifactLiveRow component tests',
        }),
      ),
      /** Returns a deterministic GraphDTOWails with 2 seeded nodes and empty edges. */
      GraphForArtifact: vi.fn(
        (_artifactID: string, _branch: string): Promise<GraphDTOWails> =>
          Promise.resolve({
            nodes: [
              { id: 'stub-node-1', label: 'StubNode1', x: 60, y: 60 },
              { id: 'stub-node-2', label: 'StubNode2', x: 60, y: 148 },
            ],
            edges: [],
            metadata: {
              totalNodeCount: 2,
              totalEdgeCount: 0,
              returnedNodeCount: 2,
              returnedEdgeCount: 0,
            },
          }),
      ),
    },
  },
} as const;

/**
 * installGoStub stubs window.go with the minimal Wails bridge shape.
 * Call in beforeEach or beforeAll.
 */
export function installGoStub(): void {
  vi.stubGlobal('go', goStub);
}

/**
 * removeGoStub restores window.go to its pre-stub state.
 * Call in afterEach or afterAll when test isolation requires cleanup.
 */
export function removeGoStub(): void {
  vi.unstubAllGlobals();
}

/**
 * resetGoStub clears call history on all stub functions without removing them.
 * Call in beforeEach when a describe block installs the stub in beforeAll.
 */
export function resetGoStub(): void {
  vi.clearAllMocks();
}
