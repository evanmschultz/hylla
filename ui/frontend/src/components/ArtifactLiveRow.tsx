/**
 * ArtifactLiveRow — Solid component that performs the Wails GetArtifact IPC
 * call and renders ArtifactRow from the resolved DTO.
 *
 * This component is the SINGLE OWNER of the `[data-testid="artifact-live-loading"]`
 * marker element (F-R2-1). The marker is emitted unconditionally in both the SSR
 * pass (data-state="loading") and post-hydration (data-state flips to "ready" or
 * "error" once createResource resolves). Exactly one marker element exists in the
 * DOM at all times.
 *
 * SSR safety (F-R2-2): `createResource` is gated on a `mounted` signal that is
 * set to `true` only inside `onMount`. During the Astro SSR pass `mounted()` is
 * `false`, so the fetcher is never invoked and `renderToString` completes
 * immediately with `data-state="loading"`. Client hydration sets `mounted=true`
 * which triggers the fetcher. This replaces the previous never-resolving Promise
 * pattern that caused `renderToString` to timeout during `astro build`.
 *
 * Bridge availability: the Wails-generated helper import (`GetArtifact` from
 * `wailsjs/go/main/App`) wraps `window.go.main.App.GetArtifact`. If the
 * Wails runtime is not injected (e.g. outside the AssetServer context), the
 * helper will throw and `data.error` captures it as an error state.
 *
 * DTO coercion: Go may encode a zero-time timestamp as an empty string "".
 * `ingestTimestamp === ""` is coerced to `undefined` before passing to
 * ArtifactRow so the `?? "—"` fallback renders correctly.
 *
 * Island justification: Wails IPC is browser-only; this component must be
 * hydrated via `client:load` from the consuming Astro page. Inline Astro
 * script cannot call Go bindings without the injected bridge.
 *
 * Calling convention: the Wails v2 code generator exposes context.Context as
 * the first JS argument (arg1). Pass `undefined` for arg1 — the Wails runtime
 * ignores it on the JS side. The ref string is arg2.
 */

import { createResource, createSignal, onMount, Show } from "solid-js";
import type { Component } from "solid-js";
import { GetArtifact } from "../../wailsjs/go/main/App";
import ArtifactRow from "./ArtifactRow";
import type { ArtifactDTO } from "../types/wails";

/** The seeded artifact ref this component always loads. */
const SEEDED_REF = "github.com/evanmschultz/hylla@polyglot-foundation";

/**
 * ArtifactLiveRow loads the seeded Hylla artifact via the Wails IPC bridge
 * and renders ArtifactRow in loading / ready / error states.
 *
 * Mount with `<ArtifactLiveRow client:load />` from artifacts.astro so the
 * bridge is available immediately on route load.
 */
const ArtifactLiveRow: Component = () => {
  // Source-gate: createResource only fires the fetcher when `mounted()` is true.
  // During SSR, onMount never runs, so `mounted()` stays false and the resource
  // stays in its initial state (loading=false, data=undefined). This lets
  // Astro's renderToString complete without blocking on an async fetcher.
  const [mounted, setMounted] = createSignal(false);
  onMount(() => setMounted(true));

  const [data] = createResource(mounted, async () => {
    // arg1 = context.Context (Wails v2 generator exposes it; pass undefined —
    // the runtime ignores it on the JS side). arg2 = ref string.
    return GetArtifact(undefined as any, SEEDED_REF);
  });

  // During SSR: mounted()=false → data.loading=false, data()=undefined → 'loading'.
  // After mount: data.loading=true briefly, then resolves to 'ready' or 'error'.
  const state = () => {
    if (data.error) return "error";
    if (data.loading || !data()) return "loading";
    return "ready";
  };

  return (
    <div data-testid="artifact-live-loading" data-state={state()}>
      <Show when={data.error}>
        <div role="alert" data-tone="error">
          Failed to load artifact: {String(data.error)}
        </div>
      </Show>

      <Show when={data() && !data.error}>
        {(dto) => {
          // Coerce empty-string ingestTimestamp (Go zero-time encoding) to
          // undefined so ArtifactRow's `?? "—"` fallback renders correctly.
          const lastIngested =
            dto().ingestTimestamp === "" ? undefined : dto().ingestTimestamp;
          return (
            <ArtifactRow
              title="github.com/evanmschultz/hylla"
              ref={SEEDED_REF}
              kind="go"
              status="ready"
              lastIngested={lastIngested}
            />
          );
        }}
      </Show>
    </div>
  );
};

export default ArtifactLiveRow;
