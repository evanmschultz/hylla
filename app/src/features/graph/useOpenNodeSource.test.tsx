// @vitest-environment jsdom

import type { HyllaClient, NodeSource } from "@/lib/hylla";
import { setSourceOpener } from "@/modules/editor/lib/sourceOpener";
import { cleanup, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useGraphStore } from "./store";
import { NO_SOURCE_WORDS, useOpenNodeSource } from "./useOpenNodeSource";

const SCOPE = {
  Artifact: { artifact_id: "github.com/me/foo", branch: "main" },
} as const;

/** A client that answers every source read with `answer`, and records each. */
function clientAnswering(answer: NodeSource) {
  const asked: unknown[][] = [];
  const client = {
    nodeSource: (...args: unknown[]) => {
      asked.push(args);
      return Promise.resolve(answer);
    },
  } as unknown as HyllaClient;
  return { client, asked };
}

beforeEach(() => {
  useGraphStore.setState({ scope: SCOPE });
});

afterEach(() => {
  cleanup();
  setSourceOpener(null);
  useGraphStore.setState({ scope: null });
});

describe("useOpenNodeSource", () => {
  it("reads the node's source, then opens its file at both of its lines", async () => {
    const open = vi.fn();
    setSourceOpener(open);
    const { client, asked } = clientAnswering({
      kind: "found",
      absolute_path: "/work/foo/src/f.rs",
      start_line: 3,
      end_line: 9,
    });
    const { result } = renderHook(() => useOpenNodeSource(client));
    await expect(result.current?.("github.com/me/foo@main/f")).resolves.toBe(
      null,
    );
    expect(asked).toEqual([[SCOPE, "github.com/me/foo@main/f"]]);
    expect(open.mock.calls).toEqual([["/work/foo/src/f.rs", 3, 9]]);
  });

  it("gives the reason back and opens nothing when the node has no source", async () => {
    const open = vi.fn();
    setSourceOpener(open);
    const { client } = clientAnswering({
      kind: "no_source",
      reason: "no_locator",
    });
    const { result } = renderHook(() => useOpenNodeSource(client));
    await expect(result.current?.("github.com/me/foo@main/f")).resolves.toBe(
      "no_locator",
    );
    expect(open).not.toHaveBeenCalled();
  });

  it("says a path the core cannot follow is unreachable, not outside", () => {
    expect(NO_SOURCE_WORDS.unreachable_path).toBe(
      "Can't reach this node's file: a link on its path leads nowhere or cannot be read.",
    );
  });

  it("offers nothing where no editor is mounted or no scope is chosen", () => {
    const { client } = clientAnswering({
      kind: "no_source",
      reason: "no_root",
    });
    const { result, rerender } = renderHook(() => useOpenNodeSource(client));
    expect(result.current).toBeNull();
    setSourceOpener(vi.fn());
    useGraphStore.setState({ scope: null });
    rerender();
    expect(result.current).toBeNull();
  });

  it("offers nothing in the corpus, where no checkout holds a node's file", () => {
    setSourceOpener(vi.fn());
    useGraphStore.setState({ scope: "Corpus" });
    const { client } = clientAnswering({
      kind: "no_source",
      reason: "no_root",
    });
    const { result } = renderHook(() => useOpenNodeSource(client));
    expect(result.current).toBeNull();
  });
});
