/**
 * go-stub.ts -- Vitest helper that stubs the Wails-injected window.go bridge.
 *
 * Usage: call `installGoStub()` in a `beforeEach` / `beforeAll` block.
 * Call `removeGoStub()` in the matching `afterEach` / `afterAll` if needed.
 *
 * Surface stubbed: `window.go.main.App` -- scoped to the full milestone-2
 * surface declared in `ui/frontend/src/types/wails.d.ts`:
 *   - Ping(): Promise<string>
 *   - GetArtifact(ref): Promise<ArtifactDTO>
 *   - GraphForArtifact(ctx, artifactID, branch): Promise<GraphDTOWails>
 *   - Neighbors(ctx, artifactID, branch, nodeID, direction): Promise<GraphDTOWails>
 *   - NodeDetail(ctx, artifactID, branch, nodeID): Promise<NodeDetailDTO>
 *   - ListArtifacts(ctx): Promise<ArtifactSummaryDTO[]>
 *   - ConceptsForArtifact(ctx, artifactID, branch): Promise<GraphDTOWails>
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

import type {
  ArtifactDTO,
  ArtifactSummaryDTO,
  GraphDTOWails,
  NodeDetailDTO,
} from '../../src/types/wails';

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
      /** Returns a deterministic GraphDTOWails with 2 seeded nodes (with kind) and empty edges. */
      GraphForArtifact: vi.fn(
        (_ctx: undefined, _artifactID: string, _branch: string): Promise<GraphDTOWails> =>
          Promise.resolve({
            nodes: [
              { id: 'stub-node-1', label: 'StubNode1', kind: 'code.Function', summary: 'A stub function', x: 60, y: 60 },
              { id: 'stub-node-2', label: 'StubNode2', kind: 'doc.Page',      summary: 'A stub page',     x: 60, y: 148 },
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
      /** Returns a neighbor subgraph with 1 neighbor node and 1 edge. */
      Neighbors: vi.fn(
        (_ctx: undefined, _artifactID: string, _branch: string, nodeID: string, _direction: string): Promise<GraphDTOWails> =>
          Promise.resolve({
            nodes: [
              { id: `${nodeID}-neighbor`, label: 'NeighborNode', kind: 'code.Struct', summary: 'Stub neighbor', x: 180, y: 60 },
            ],
            edges: [
              { id: `${nodeID}-edge`, source: nodeID, target: `${nodeID}-neighbor`, label: 'calls' },
            ],
            metadata: {
              totalNodeCount: 1,
              totalEdgeCount: 1,
              returnedNodeCount: 1,
              returnedEdgeCount: 1,
            },
          }),
      ),
      /** Returns a deterministic NodeDetailDTO for any nodeID. */
      NodeDetail: vi.fn(
        (_ctx: undefined, _artifactID: string, _branch: string, nodeID: string): Promise<NodeDetailDTO> =>
          Promise.resolve({
            id: nodeID,
            kind: 'code.Interface',
            summary: 'Stub node summary',
            content: 'type StubInterface interface { Do() error }',
            docstring: 'StubInterface is used in tests.',
            provenance: 'internal/stub/stub.go:12',
            conceptSlug: undefined,
            conceptDomain: undefined,
          }),
      ),
      /** Returns a deterministic list with one seeded artifact. */
      ListArtifacts: vi.fn(
        (_ctx: undefined): Promise<ArtifactSummaryDTO[]> =>
          Promise.resolve([
            {
              artifactID: 'github.com/evanmschultz/hylla',
              branch: 'polyglot-foundation',
              sourceURL: 'https://github.com/evanmschultz/hylla',
              description: 'Hylla — polyglot code graph (stub)',
            },
          ]),
      ),
      /** Returns a concept subgraph with 2 concept nodes and 1 analogous-to edge. */
      ConceptsForArtifact: vi.fn(
        (_ctx: undefined, _artifactID: string, _branch: string): Promise<GraphDTOWails> =>
          Promise.resolve({
            nodes: [
              { id: 'concept-1', label: 'Graph Store',    kind: 'concept.Concept', summary: 'Persists the code graph', x: 200, y: 150 },
              { id: 'concept-2', label: 'LLM Summarizer', kind: 'concept.Concept', summary: 'Generates summaries',     x: 400, y: 150 },
            ],
            edges: [
              { id: 'concept-edge-1', source: 'concept-1', target: 'concept-2', label: 'analogous-to' },
            ],
            metadata: {
              totalNodeCount: 2,
              totalEdgeCount: 1,
              returnedNodeCount: 2,
              returnedEdgeCount: 1,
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
