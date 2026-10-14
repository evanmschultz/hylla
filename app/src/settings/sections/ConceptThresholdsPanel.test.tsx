// @vitest-environment jsdom

import { desktop } from "@/features/kanban/desktop.test-support";
import type { ConceptAnalogyPolicy } from "@/lib/hylla";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
} from "@testing-library/react";
import { clearMocks } from "@tauri-apps/api/mocks";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { ConceptThresholdsPanel } from "./ConceptThresholdsPanel";

// The panel and Hylla's own client run for real; only the desktop answers,
// through Tauri's own IPC mock, as its `hylla_concept_analogy_policy_*`
// commands do. Installed before any module loads.
await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("main");
  mocks.mockIPC(() => null);
});

beforeAll(() => {
  Element.prototype.scrollIntoView = () => {};
  Element.prototype.hasPointerCapture = () => false;
});

afterEach(() => {
  cleanup();
  clearMocks();
});

/**
 * The desktop holding `start`. Its set command stores what it is sent and
 * answers it, or throws `refuse`'s words and stores nothing.
 */
function desk(
  start: ConceptAnalogyPolicy | null,
  refuse: string | null = null,
) {
  const stored = { current: start };
  const sets: unknown[] = [];
  const d = desktop({
    hylla_concept_analogy_policy_get: () => stored.current,
    hylla_concept_analogy_policy_set: ({ policy }) => {
      sets.push(policy);
      if (refuse !== null) throw refuse;
      stored.current = policy as ConceptAnalogyPolicy;
      return stored.current;
    },
  });
  return { client: d.client, stored, sets };
}

async function mount(d: ReturnType<typeof desk>) {
  await act(async () => {
    render(<ConceptThresholdsPanel client={d.client} />);
  });
}

function type(label: string, value: string) {
  fireEvent.change(screen.getByLabelText(label, { exact: true }), {
    target: { value },
  });
}

async function click(name: string) {
  await act(async () => {
    fireEvent.click(screen.getByRole("button", { name }));
  });
}

const TWO: ConceptAnalogyPolicy = {
  thresholds: {
    "judge-model": { embed: 0, judge: 0.7 },
    "text-embedding-3-small": { embed: 0.4, judge: 0 },
  },
  budget: 25,
};

describe("concept link thresholds", () => {
  it("says plainly that none are set, and the first model saves with the budget", async () => {
    const d = desk(null);
    await mount(d);
    expect(screen.getByTestId("thresholds-empty").textContent).toBe(
      "None set. Concept linking cannot run yet.",
    );
    await click("Add model");
    type("Model id", "text-embedding-3-small");
    type("Embedding match", "0.4");
    type("Judge confidence", "0");
    await act(async () => {
      fireEvent.submit(screen.getByTestId("thresholds-form"));
    });
    // No budget yet: refused here, nothing sent.
    expect(screen.getByRole("alert").textContent).toContain(
      "Most pairs per submission must be a whole number",
    );
    expect(d.sets).toEqual([]);

    type("Most pairs per submission", "25");
    await act(async () => {
      fireEvent.submit(screen.getByTestId("thresholds-form"));
    });
    expect(d.stored.current).toEqual({
      thresholds: { "text-embedding-3-small": { embed: 0.4, judge: 0 } },
      budget: 25,
    });
    expect(screen.queryByRole("alert")).toBeNull();
    expect(
      screen.getByTestId("thresholds-row-text-embedding-3-small").textContent,
    ).toContain("Embedding match 0.4 · Judge confidence 0");
  });

  it("edits one model and keeps every other model and the budget", async () => {
    const d = desk(TWO);
    await mount(d);
    await click("Edit judge-model");
    expect(
      (
        screen.getByLabelText("Judge confidence", {
          exact: true,
        }) as HTMLInputElement
      ).value,
    ).toBe("0.7");
    type("Judge confidence", "0.85");
    await act(async () => {
      fireEvent.submit(screen.getByTestId("thresholds-form"));
    });
    expect(d.stored.current).toEqual({
      ...TWO,
      thresholds: {
        ...TWO.thresholds,
        "judge-model": { embed: 0, judge: 0.85 },
      },
    });
  });

  it("a refused save is said, never dropped, and nothing changes", async () => {
    const d = desk(
      TWO,
      "concept link thresholds refused: `judge` is 1.5; it must be from 0 to 1",
    );
    await mount(d);
    await click("Edit judge-model");
    type("Judge confidence", "1.5");
    await act(async () => {
      fireEvent.submit(screen.getByTestId("thresholds-form"));
    });
    const alert = screen.getByRole("alert");
    expect(alert.getAttribute("data-tone")).toBe("error");
    expect(alert.textContent).toBe(
      "Not saved. concept link thresholds refused: `judge` is 1.5; it must be from 0 to 1",
    );
    expect(d.stored.current).toEqual(TWO);
  });

  it("text that is not a number is refused before anything is sent", async () => {
    const d = desk(TWO);
    await mount(d);
    await click("Add model");
    type("Model id", "m");
    type("Embedding match", "half");
    type("Judge confidence", "0.5");
    await act(async () => {
      fireEvent.submit(screen.getByTestId("thresholds-form"));
    });
    expect(screen.getByRole("alert").textContent).toBe(
      "Embedding match must be a number from 0 to 1 — got “half”.",
    );
    expect(d.sets).toEqual([]);
  });

  it("deletes one model and keeps the rest", async () => {
    const d = desk(TWO);
    await mount(d);
    await click("Delete judge-model");
    expect(d.stored.current).toEqual({
      thresholds: {
        "text-embedding-3-small": TWO.thresholds["text-embedding-3-small"],
      },
      budget: 25,
    });
    expect(screen.queryByTestId("thresholds-row-judge-model")).toBeNull();
  });

  it("saves a new budget with the thresholds unchanged", async () => {
    const d = desk(TWO);
    await mount(d);
    type("Most pairs per submission", "40");
    await act(async () => {
      fireEvent.click(screen.getByTestId("thresholds-budget-save"));
    });
    expect(d.stored.current).toEqual({ ...TWO, budget: 40 });
  });

  it("every control is named for a screen reader and its hint is announced", async () => {
    await mount(desk(TWO));
    await click("Add model");
    for (const label of [
      "Model id",
      "Embedding match",
      "Judge confidence",
      "Most pairs per submission",
    ]) {
      const input = screen.getByLabelText(label, { exact: true });
      const hint = document.getElementById(
        input.getAttribute("aria-describedby") ?? "",
      );
      expect(hint?.textContent, label).toBeTruthy();
    }
    // The Models page has other forms; each save here says what it saves.
    for (const name of ["Save budget", "Save thresholds"]) {
      expect(screen.getAllByRole("button", { name })).toHaveLength(1);
    }
  });
});
