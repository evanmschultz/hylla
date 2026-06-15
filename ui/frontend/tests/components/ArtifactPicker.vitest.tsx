/**
 * ArtifactPicker.vitest.tsx — Vitest component coverage for ArtifactPicker.
 *
 * Strategy:
 *   - goStub stubs window.go so ListArtifacts IPC goes through the stub.
 *   - Tests exercise: loading state, ready state (options rendered),
 *     onSelect callback fires on change, error state.
 *
 * Coverage:
 *   1. Loading state: aria-busy=true while resource pending.
 *   2. Ready state: select element rendered with options for each artifact.
 *   3. onSelect fires with correct artifactID + branch on change.
 *   4. Error state: [role=alert][data-tone=error] on ListArtifacts failure.
 *
 * @vitest-environment jsdom
 */

/// <reference types="vitest/globals" />

import { render, createComponent } from "solid-js/web";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import ArtifactPicker from "../../src/components/ArtifactPicker";
import { installGoStub, removeGoStub } from "./go-stub";

// ---------------------------------------------------------------------------
// Render helper
// ---------------------------------------------------------------------------

function mountArtifactPicker(onSelect = vi.fn()): {
  container: HTMLDivElement;
  onSelect: ReturnType<typeof vi.fn>;
  dispose: () => void;
} {
  const container = document.createElement("div");
  document.body.appendChild(container);
  const dispose = render(
    () =>
      createComponent(ArtifactPicker, {
        onSelect,
      }),
    container,
  );
  return { container, onSelect, dispose };
}

function cleanupAll(): void {
  document.body.innerHTML = "";
}

// ---------------------------------------------------------------------------
// Lifecycle
// ---------------------------------------------------------------------------

const suppressedErrors = new Set<string>();

function suppressUnhandledRejection(reason: unknown): void {
  const msg = reason instanceof Error ? reason.message : String(reason);
  if (suppressedErrors.has(msg)) return;
  process.emit(
    "uncaughtException",
    reason instanceof Error ? reason : new Error(String(reason)),
  );
}

beforeEach(() => {
  installGoStub();
  process.on("unhandledRejection", suppressUnhandledRejection);
});

afterEach(() => {
  cleanupAll();
  suppressedErrors.clear();
  removeGoStub();
  vi.clearAllMocks();
  process.off("unhandledRejection", suppressUnhandledRejection);
});

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

describe("ArtifactPicker — loading state", () => {
  it("renders loading indicator with aria-busy=true while ListArtifacts is pending", () => {
    // Override ListArtifacts to never resolve so we stay in loading state.
    vi.stubGlobal("go", {
      main: {
        App: {
          ...window.go.main.App,
          ListArtifacts: vi.fn(() => new Promise(() => {})),
        },
      },
    });

    const { container } = mountArtifactPicker();

    const loading = container.querySelector('[aria-busy="true"]');
    expect(loading).not.toBeNull();
    expect(container.textContent).toContain("Loading artifacts");
  });
});

describe("ArtifactPicker — ready state", () => {
  it("renders a select element with options for each artifact from goStub", async () => {
    // goStub ListArtifacts returns 1 artifact: github.com/evanmschultz/hylla @ polyglot-foundation
    const { container } = mountArtifactPicker();

    await vi.waitFor(
      () => {
        const select = container.querySelector("select");
        expect(select).not.toBeNull();
      },
      { timeout: 3000 },
    );

    const options = container.querySelectorAll("option");
    expect(options.length).toBeGreaterThan(0);

    // The option text should contain the artifact ID
    const optionTexts = Array.from(options).map((o) => o.textContent ?? "");
    expect(optionTexts.some((t) => t.includes("github.com/evanmschultz/hylla"))).toBe(true);
  });

  it("renders the label element for the select", async () => {
    const { container } = mountArtifactPicker();

    await vi.waitFor(
      () => {
        const select = container.querySelector("select");
        expect(select).not.toBeNull();
      },
      { timeout: 3000 },
    );

    const label = container.querySelector("label");
    expect(label).not.toBeNull();
    expect(label?.textContent?.toLowerCase()).toContain("artifact");
  });
});

describe("ArtifactPicker — onSelect callback", () => {
  it("calls onSelect with artifactID and branch when the select changes", async () => {
    const onSelect = vi.fn();
    const { container } = mountArtifactPicker(onSelect);

    await vi.waitFor(
      () => {
        const select = container.querySelector("select");
        expect(select).not.toBeNull();
      },
      { timeout: 3000 },
    );

    const select = container.querySelector("select") as HTMLSelectElement;
    expect(select).not.toBeNull();

    // Trigger change — value is set to the first option's value
    const firstOption = select.options[0];
    if (firstOption) {
      select.value = firstOption.value;
      select.dispatchEvent(new Event("change", { bubbles: true }));
    }

    await vi.waitFor(() => {
      expect(onSelect).toHaveBeenCalled();
    });

    // onSelect called with (artifactID, branch)
    const [calledArtifactID, calledBranch] = onSelect.mock.calls[0] as [string, string];
    expect(typeof calledArtifactID).toBe("string");
    expect(typeof calledBranch).toBe("string");
    expect(calledArtifactID.length).toBeGreaterThan(0);
    expect(calledBranch.length).toBeGreaterThan(0);
  });
});

describe("ArtifactPicker — error state", () => {
  it("renders [role=alert][data-tone=error] when ListArtifacts rejects", async () => {
    suppressedErrors.add("artifacts-boom");

    vi.stubGlobal("go", {
      main: {
        App: {
          ...window.go.main.App,
          ListArtifacts: vi.fn(async () => {
            throw new Error("artifacts-boom");
          }),
        },
      },
    });

    const { container } = mountArtifactPicker();

    await vi.waitFor(
      () => {
        const alert = container.querySelector('[role="alert"][data-tone="error"]');
        expect(alert).not.toBeNull();
      },
      { timeout: 3000 },
    );
  });
});
