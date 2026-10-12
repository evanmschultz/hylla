// @vitest-environment jsdom

import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
} from "@testing-library/react";
import { useState } from "react";
import { afterEach, describe, expect, it } from "vitest";
import { ToggleGroup, ToggleGroupItem } from "./toggle-group";

afterEach(cleanup);

/** Focus moves after the key, on the roving group's next task. */
async function settle() {
  await act(async () => {
    await new Promise((r) => setTimeout(r, 0));
  });
}

function Single({ seen }: { seen: string[] }) {
  const [value, setValue] = useState("a");
  return (
    <ToggleGroup
      type="single"
      aria-label="Pick one"
      value={value}
      onValueChange={(v) => {
        seen.push(v);
        if (v !== "") setValue(v);
      }}
    >
      <ToggleGroupItem value="a">A</ToggleGroupItem>
      <ToggleGroupItem value="b">B</ToggleGroupItem>
      <ToggleGroupItem value="c">C</ToggleGroupItem>
    </ToggleGroup>
  );
}

const radio = (name: string) => screen.getByRole("radio", { name });

/**
 * A single-choice group is announced as a radio group, and in a radio group the
 * arrow keys choose (WAI-ARIA APG radio group pattern). Moving focus alone
 * leaves the reader on an option that looks chosen to nobody and is not.
 */
describe("a single-choice toggle group", () => {
  it("chooses the option the arrow keys move to", async () => {
    const seen: string[] = [];
    render(<Single seen={seen} />);
    act(() => radio("A").focus());

    fireEvent.keyDown(radio("A"), { key: "ArrowRight" });
    await settle();

    expect(document.activeElement).toBe(radio("B"));
    expect(radio("B").getAttribute("aria-checked")).toBe("true");
    expect(radio("A").getAttribute("aria-checked")).toBe("false");

    fireEvent.keyDown(radio("B"), { key: "End" });
    await settle();
    expect(radio("C").getAttribute("aria-checked")).toBe("true");

    fireEvent.keyDown(radio("C"), { key: "ArrowLeft" });
    await settle();
    expect(radio("B").getAttribute("aria-checked")).toBe("true");
    expect(seen).toEqual(["b", "c", "b"]);
  });

  it("chooses once on a click, never toggling the choice back off", async () => {
    const seen: string[] = [];
    render(<Single seen={seen} />);

    fireEvent.pointerDown(radio("C"));
    act(() => radio("C").focus());
    fireEvent.click(radio("C"));
    await settle();

    expect(radio("C").getAttribute("aria-checked")).toBe("true");
    expect(seen).toEqual(["c"]);
  });

  it("does not choose on Tab focus alone", async () => {
    const seen: string[] = [];
    render(<Single seen={seen} />);

    act(() => radio("B").focus());
    await settle();

    expect(radio("A").getAttribute("aria-checked")).toBe("true");
    expect(seen).toEqual([]);
  });
});

describe("a multiple-choice toggle group", () => {
  it("only moves focus on the arrow keys: each item is its own on/off button", async () => {
    const seen: string[][] = [];
    render(
      <ToggleGroup
        type="multiple"
        aria-label="Pick any"
        defaultValue={[]}
        onValueChange={(v) => seen.push(v)}
      >
        <ToggleGroupItem value="a">A</ToggleGroupItem>
        <ToggleGroupItem value="b">B</ToggleGroupItem>
      </ToggleGroup>,
    );
    const a = screen.getByRole("button", { name: "A" });
    const b = screen.getByRole("button", { name: "B" });
    act(() => a.focus());

    fireEvent.keyDown(a, { key: "ArrowRight" });
    await settle();

    expect(document.activeElement).toBe(b);
    expect(b.getAttribute("aria-pressed")).toBe("false");
    expect(seen).toEqual([]);
  });
});
