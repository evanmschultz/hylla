import { describe, expect, it } from "vitest";
import { labelInName, nameHoldsLabel, shownWords } from "./labelInName";

describe("labelInName", () => {
  it("reads the words a label shows, its marks dropped", () => {
    expect(shownWords("CtrlC")).toBe("Ctrl C");
    expect(shownWords("Ctrl↖︎")).toBe("Ctrl");
    expect(shownWords("⌃C")).toBe("C");
    expect(shownWords("⌃⌥⇧")).toBe("");
    expect(shownWords("F12")).toBe("F12");
  });

  it("keeps a name that already holds the words shown", () => {
    expect(labelInName("Ins", "Insert")).toBe("Insert");
    expect(labelInName("⌃C", "Control C")).toBe("Control C");
    expect(labelInName("⎋", "Escape")).toBe("Escape");
    expect(labelInName("Move", "Show Move keys")).toBe("Show Move keys");
  });

  it("puts shortened words first where the name lacks them", () => {
    expect(labelInName("Chars", "Show Characters keys")).toBe(
      "Chars, show Characters keys",
    );
    expect(labelInName("Fn", "Hide Function keys")).toBe(
      "Fn, hide Function keys",
    );
    expect(labelInName("CtrlC", "Control C")).toBe("Ctrl C, control C");
    expect(labelInName("Ctrl", "Control")).toBe("Ctrl, control");
  });

  it("matches as speech would: case, spaces and marks aside", () => {
    expect(nameHoldsLabel("CtrlC", "Ctrl C, control C")).toBe(true);
    expect(nameHoldsLabel("Chars", "Show Characters keys")).toBe(false);
    expect(nameHoldsLabel("", "Anything")).toBe(true);
  });
});
