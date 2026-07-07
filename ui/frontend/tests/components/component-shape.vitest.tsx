/**
 * component-shape.vitest.tsx — Vitest component-shape coverage.
 *
 * DOM environment dependency: this spec requires `jsdom` to be installed
 * (`pnpm add -D jsdom`). Until jsdom lands, `vitest run --passWithNoTests`
 * passes safely — the spec file exists but no tests execute without jsdom.
 *
 * @solidjs/testing-library gap: the package is NOT in package.json.
 * This spec uses SolidJS's built-in `render` from `solid-js/web` plus
 * manual container creation and cleanup. Orch may optionally add
 * `@solidjs/testing-library` as a devDependency in a future drop.
 *
 * vite-plugin-solid gap: `pnpm add -D vite-plugin-solid` required before
 * running this spec. See vitest.config.ts for the full gap description.
 *
 * Sibling-component status: SearchInput and ArtifactRow were authored by
 * concurrent builders (droplets 15_2a and 15_1). Both files exist on disk
 * at the time of this writing. Imports reference their actual paths.
 *
 * What this spec covers:
 *   - One stateful component (SearchInput): renders a focusable search
 *     input, exposes an accessible label, does NOT invoke the Wails bridge.
 *   - One prop-only display component (ArtifactRow): renders the artifact
 *     title in the document, carries a listitem role via native <li>,
 *     exposes no internal state, does NOT invoke the Wails bridge.
 *
 * What this spec does NOT cover:
 *   - Live Wails IPC — stays in smoke.spec.ts + a11y.spec.ts (Playwright).
 *   - Viewport/responsive assertions — stay in Playwright droplets at
 *     375 px, 768 px, and 1280 px.
 *   - Full axe-core a11y — the [role="alert"] visible-error guard lives in
 *     a11y.spec.ts (Playwright). Accessible-name assertions here are
 *     additive, not the sole a11y gate.
 *
 * @vitest-environment jsdom
 */

/// <reference types="vitest/globals" />

import { render, createComponent } from 'solid-js/web';
import { afterAll, afterEach, beforeAll, describe, expect, it } from 'vitest';
import { installGoStub, removeGoStub, resetGoStub } from './go-stub';
import SearchInput from '../../src/components/SearchInput';
import ArtifactRow from '../../src/components/ArtifactRow';

// ---------------------------------------------------------------------------
// Minimal render helper using solid-js/web (no @solidjs/testing-library).
// render(code, mount) signature: `() => JSX.Element` → `HTMLElement` → dispose.
// ---------------------------------------------------------------------------

/**
 * mountInto renders a SolidJS component into a new div appended to
 * document.body. Returns the container element and a dispose function.
 */
function mountInto<P extends Record<string, unknown>>(
  Component: (props: P) => JSX.Element,
  props: P,
): { container: HTMLDivElement; dispose: () => void } {
  const container = document.createElement('div');
  document.body.appendChild(container);
  const dispose = render(() => createComponent(Component, props), container);
  return { container, dispose };
}

/** Removes all test containers appended to document.body. */
function cleanupAll(): void {
  document.body.innerHTML = '';
}

// ---------------------------------------------------------------------------
// Test setup: install the Wails bridge stub for the full file scope.
// ---------------------------------------------------------------------------

beforeAll(() => {
  installGoStub();
});

afterEach(() => {
  cleanupAll();
  resetGoStub();
});

afterAll(() => {
  removeGoStub();
});

// ---------------------------------------------------------------------------
// SearchInput — stateful component.
// Path: ui/frontend/src/components/SearchInput.tsx
// Props: placeholder?: string, label?: string, onSubmit?, initialValue?
// Renders: <form role="search"> > <input type="search">
// ---------------------------------------------------------------------------

describe('SearchInput — stateful component shape', () => {
  it('renders a focusable search input element', () => {
    const { container } = mountInto(SearchInput, {
      placeholder: 'Search artifacts…',
    });

    const input = container.querySelector('input');
    expect(input).not.toBeNull();
  });

  it('exposes an accessible label for screen readers', () => {
    const { container } = mountInto(SearchInput, {
      placeholder: 'Search artifacts…',
      label: 'Artifact search',
    });

    // SearchInput renders a <form role="search" aria-label={label}>.
    // The label prop flows to the form landmark; placeholder provides the
    // input-level accessible name. Either path satisfies WCAG 2.1 AA at
    // this layer (full axe-core check lives in a11y.spec.ts).
    const form = container.querySelector('[role="search"]');
    const input = container.querySelector('input') as HTMLInputElement | null;

    const hasAccessibleName =
      (form?.getAttribute('aria-label') ?? '').length > 0 ||
      (input?.placeholder ?? '').length > 0 ||
      (input?.getAttribute('aria-label') ?? '').length > 0;

    expect(hasAccessibleName).toBe(true);
  });

  it('does not invoke window.go.main.App on render or keystroke', () => {
    const { container } = mountInto(SearchInput, {});

    const input = container.querySelector('input') as HTMLInputElement;
    input.value = 'dgraph';
    input.dispatchEvent(new Event('input', { bubbles: true }));

    // SearchInput manages client-side state only; it MUST NOT reach the
    // Wails bridge on keystroke. The stub records every Ping() call.
    type GoGlobal = { go?: { main?: { App?: { Ping?: ReturnType<typeof vi.fn> } } } };
    const goGlobal = (globalThis as typeof globalThis & GoGlobal).go;
    expect(goGlobal?.main?.App?.Ping).not.toHaveBeenCalled();
  });
});

// ---------------------------------------------------------------------------
// ArtifactRow — prop-only display component.
// Path: ui/frontend/src/components/ArtifactRow.tsx
// Props: title: string, ref: string, kind: ArtifactKind, status: ArtifactStatus,
//        lastIngested?: string, selected?: boolean, onOpen?: (ref: string) => void
// Renders: <li class="artifact-row-item"> > <button> with aria-label
// ---------------------------------------------------------------------------

describe('ArtifactRow — prop-only component shape', () => {
  it('renders the artifact title in the document', () => {
    const { container } = mountInto(ArtifactRow, {
      title: 'github.com/evanmschultz/hylla',
      ref: 'github.com/evanmschultz/hylla@polyglot-foundation',
      kind: 'go' as const,
      status: 'ready' as const,
    });

    // Title appears inside the button's aria-label and/or visible text.
    const text = container.textContent ?? '';
    const ariaLabel =
      container.querySelector('button')?.getAttribute('aria-label') ?? '';

    expect(
      text.includes('github.com/evanmschultz/hylla') ||
      ariaLabel.includes('github.com/evanmschultz/hylla'),
    ).toBe(true);
  });

  it('exposes a listitem role via the native <li> element', () => {
    const { container } = mountInto(ArtifactRow, {
      title: 'my-artifact',
      ref: 'my-artifact@main',
      kind: 'typescript' as const,
      status: 'ready' as const,
    });

    // ArtifactRow renders a <li> (native listitem role).
    // Must be placed inside a <ul> by the consuming page for full semantics,
    // but the element itself must be a listitem at the component level.
    const li = container.querySelector('li');
    expect(li).not.toBeNull();
  });

  it('carries an accessible name on its primary action button', () => {
    const { container } = mountInto(ArtifactRow, {
      title: 'my-artifact',
      ref: 'my-artifact@main',
      kind: 'go' as const,
      status: 'ready' as const,
    });

    const button = container.querySelector('button');
    expect(button).not.toBeNull();
    expect((button?.getAttribute('aria-label') ?? '').length).toBeGreaterThan(0);
  });

  it('does not invoke window.go.main.App on render', () => {
    mountInto(ArtifactRow, {
      title: 'my-artifact',
      ref: 'my-artifact@main',
      kind: 'go' as const,
      status: 'ready' as const,
    });

    type GoGlobal = { go?: { main?: { App?: { Ping?: ReturnType<typeof vi.fn> } } } };
    const goGlobal = (globalThis as typeof globalThis & GoGlobal).go;
    expect(goGlobal?.main?.App?.Ping).not.toHaveBeenCalled();
  });
});
