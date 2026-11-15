// @vitest-environment jsdom

import { renderHook } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { kept } from "./keptCard";
import { keptItems } from "./keptEntries";
import { useKept } from "./useKept";

describe("useKept", () => {
  it("hands back the held value while each draw brings an equal one", () => {
    const { result, rerender } = renderHook(
      ({ files }) => useKept(files, kept),
      { initialProps: { files: [{ id: "f1", name: "a.txt" }] } },
    );
    const first = result.current;
    rerender({ files: [{ id: "f1", name: "a.txt" }] });
    expect(result.current).toBe(first);
  });

  it("hands back what is new as soon as it differs, and holds that", () => {
    const { result, rerender } = renderHook(
      ({ files }) => useKept(files, kept),
      { initialProps: { files: [{ id: "f1", name: "a.txt" }] } },
    );
    rerender({ files: [{ id: "f1", name: "b.txt" }] });
    const changed = result.current;
    expect(changed).toEqual([{ id: "f1", name: "b.txt" }]);
    rerender({ files: [{ id: "f1", name: "b.txt" }] });
    expect(result.current).toBe(changed);
  });

  it("keeps a list by its very items with keptItems", () => {
    const a = { id: "a" };
    const { result, rerender } = renderHook(
      ({ items }) => useKept(items, keptItems),
      { initialProps: { items: [a] as readonly { id: string }[] } },
    );
    const first = result.current;
    rerender({ items: [a] });
    expect(result.current).toBe(first);
    const now = [a, { id: "b" }];
    rerender({ items: now });
    expect(result.current).toBe(now);
  });
});
