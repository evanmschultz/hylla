// The panel's own checks and row edits, as pure functions. How the panel
// behaves against the backend is driven against the live devserver in
// tests/e2e/settings-concept-thresholds.spec.ts, never a stand-in here.

import type { ConceptAnalogyPolicy } from "@/lib/hylla";
import { describe, expect, it } from "vitest";
import {
  budgetNoteAfterReload,
  changedElsewhereText,
  count,
  edited,
  type FormState,
  LABELS,
  MAX_BUDGET,
  readBudget,
  readModelId,
  readScore,
  reconcile,
  refusedText,
  reloadedText,
  storedNowText,
  withModel,
  withoutModel,
} from "./ConceptThresholdsPanel";

const TWO: ConceptAnalogyPolicy = {
  thresholds: {
    "judge-model": { embed: 0, judge: 0.7 },
    "text-embedding-3-small": { embed: 0.4, judge: 0 },
  },
  budget: 25,
};

describe("a typed score", () => {
  it("takes plain decimals from 0 to 1, both ends included", () => {
    for (const [raw, n] of [
      ["0", 0],
      ["1", 1],
      ["0.35", 0.35],
      [".5", 0.5],
      ["1.", 1],
      [" 0.8 ", 0.8],
    ] as const) {
      expect(readScore(LABELS.judge, raw), raw).toBe(n);
    }
  });

  it("refuses anything else in plain words naming the field", () => {
    for (const raw of [
      "",
      "half",
      "0x1",
      "0b1",
      "0o1",
      "1e-1",
      "-0.1",
      "+0.5",
      "1.0001",
      "Infinity",
      "NaN",
      "0,5",
    ]) {
      expect(readScore(LABELS.judge, raw), raw).toBe(
        "Judge confidence must be from 0 to 1.",
      );
    }
  });
});

describe("a typed budget", () => {
  it("takes a whole number from 1 to the largest the row holds", () => {
    expect(readBudget("1")).toBe(1);
    expect(readBudget(" 40 ")).toBe(40);
    expect(readBudget(String(MAX_BUDGET))).toBe(MAX_BUDGET);
  });

  it("refuses anything else, saying the range", () => {
    for (const raw of [
      "",
      "0",
      "1.5",
      "0x10",
      "1e3",
      "-1",
      String(MAX_BUDGET + 1),
      "99999999999999999999",
    ]) {
      expect(readBudget(raw), raw).toBe(
        "Pair budget must be a whole number from 1 to 4,294,967,295.",
      );
    }
  });
});

describe("a typed model id", () => {
  it("is kept as typed, spaces around it dropped", () => {
    for (const [raw, id] of [
      ["openai/text-embedding-3-small", "openai/text-embedding-3-small"],
      ["  qwen3:8b\t", "qwen3:8b"],
      ["m x", "m x"],
      ["m x", "m x"],
      ["é", "é"],
    ] as const) {
      expect(readModelId(raw), JSON.stringify(raw)).toBe(id);
    }
  });

  it("refuses a blank one, and one holding any C0 or C1 control", () => {
    expect(readModelId("  ")).toEqual({ refused: "Model id is required." });
    const controls = [
      ...Array.from({ length: 0x20 }, (_, n) => n),
      ...Array.from({ length: 0x21 }, (_, n) => 0x7f + n),
    ];
    for (const n of controls) {
      const raw = `m${String.fromCodePoint(n)}x`;
      expect(readModelId(raw), `U+${n.toString(16)}`).toEqual({
        refused: "Model id must not hold a tab or other control character.",
      });
    }
  });
});

describe("what the panel says", () => {
  it("groups the digits of a count", () => {
    expect(count(MAX_BUDGET)).toBe("4,294,967,295");
    expect(count(25)).toBe("25");
  });

  it("promises typed text is kept only when something was typed", () => {
    expect(changedElsewhereText(true)).toBe(
      "Not saved: these thresholds changed elsewhere. Reload, then save again. What you typed is kept.",
    );
    expect(changedElsewhereText(false)).toBe(
      "Not saved: these thresholds changed elsewhere. Reload, then save again.",
    );
    expect(reloadedText(true)).toBe("Reloaded. What you typed is kept.");
    expect(reloadedText(false)).toBe("Reloaded.");
  });

  it("says a refused delete was not deleted, never not saved", () => {
    expect(changedElsewhereText(false, "delete")).toBe(
      "Not deleted: these thresholds changed elsewhere. Reload, then delete again.",
    );
    expect(refusedText("delete")).toBe(
      "Not deleted: Hylla refused this change.",
    );
    expect(refusedText("save")).toBe("Not saved: Hylla refused this change.");
    expect(storedNowText("0.55")).toBe("Stored value is now 0.55.");
  });

  it("tells a form someone typed in from one only opened", () => {
    const opened = { model: "m", embed: "0.5", judge: "0.5", budget: "" };
    expect(edited({ ...opened }, opened)).toBe(false);
    for (const k of ["model", "embed", "judge", "budget"] as const) {
      expect(edited({ ...opened, [k]: `${opened[k]}1` }, opened), k).toBe(true);
    }
  });
});

describe("a reload under an open edit", () => {
  const opened = { model: "m", embed: "0.4", judge: "0.7", budget: "" };
  const form = (draft: Partial<typeof opened> = {}): FormState => ({
    draft: { ...opened, ...draft },
    opened,
    notes: {},
  });

  it("gives every untyped field the stored value, so a save writes nothing stale", () => {
    expect(reconcile(form(), { embed: 0.4, judge: 0.55 })).toEqual({
      draft: { ...opened, judge: "0.55" },
      opened: { ...opened, judge: "0.55" },
      notes: {},
    });
  });

  it("keeps a typed field as typed, and the other field follows the store", () => {
    expect(
      reconcile(form({ embed: "0.3" }), { embed: 0.4, judge: 0.55 }),
    ).toEqual({
      draft: { ...opened, embed: "0.3", judge: "0.55" },
      opened: { ...opened, judge: "0.55" },
      notes: {},
    });
  });

  it("says beside a typed field what its stored value is now", () => {
    const next = reconcile(form({ embed: "0.3" }), { embed: 0.55, judge: 0.7 });
    expect(next.draft.embed).toBe("0.3");
    expect(next.notes).toEqual({ embed: "Stored value is now 0.55." });
    // A second reload with nothing new keeps the note; typing the stored
    // value clears what there is to say.
    expect(reconcile(next, { embed: 0.55, judge: 0.7 }).notes).toEqual(
      next.notes,
    );
    expect(
      reconcile(
        { ...next, draft: { ...next.draft, embed: "0.55" } },
        { embed: 0.55, judge: 0.7 },
      ).notes,
    ).toEqual({});
  });

  it("leaves the form alone when the model it edits is gone", () => {
    const typed = form({ judge: "0.9" });
    expect(reconcile(typed, undefined)).toBe(typed);
  });
});

describe("the budget note after a reload", () => {
  const at = (budget: number): ConceptAnalogyPolicy => ({ ...TWO, budget });

  it("names the stored budget when it moved under a typed one", () => {
    expect(budgetNoteAfterReload("", true, at(25), at(1779))).toBe(
      "Stored value is now 1,779.",
    );
  });

  it("follows the store on every reload, so an earlier value never shows", () => {
    // Set back to the stored budget, then moved elsewhere: the field was
    // untyped, so it follows and the old note is gone.
    const old = "Stored value is now 1,779.";
    expect(budgetNoteAfterReload(old, false, at(1779), at(2000))).toBe("");
    // Still typed and moved again: the note names the newest value.
    expect(budgetNoteAfterReload(old, true, at(1779), at(2000))).toBe(
      "Stored value is now 2,000.",
    );
    // Still typed, nothing new: the note stays as true as it was.
    expect(budgetNoteAfterReload(old, true, at(1779), at(1779))).toBe(old);
    // The row cleared elsewhere: there is no stored budget to name.
    expect(budgetNoteAfterReload(old, true, at(1779), null)).toBe("");
  });

  it("says nothing when the typed budget's stored value did not move", () => {
    expect(budgetNoteAfterReload("", true, at(25), at(25))).toBe("");
  });
});

describe("the whole row", () => {
  it("edits one model and keeps every other model and the budget", () => {
    expect(
      withModel(TWO, "judge-model", { embed: 0, judge: 0.85 }, "judge-model"),
    ).toEqual({
      ...TWO,
      thresholds: {
        ...TWO.thresholds,
        "judge-model": { embed: 0, judge: 0.85 },
      },
    });
  });

  it("a renamed model leaves no copy under its old id", () => {
    const next = withModel(
      TWO,
      "judge-2",
      { embed: 0, judge: 0.7 },
      "judge-model",
    );
    expect(Object.keys(next.thresholds).sort()).toEqual([
      "judge-2",
      "text-embedding-3-small",
    ]);
  });

  it("deletes one model and keeps the rest", () => {
    expect(withoutModel(TWO, "judge-model")).toEqual({
      thresholds: {
        "text-embedding-3-small": TWO.thresholds["text-embedding-3-small"],
      },
      budget: 25,
    });
  });
});
