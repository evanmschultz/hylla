// @vitest-environment jsdom

import { HyllaClientError, type LinkRequest } from "@/lib/hylla";
import { act, renderHook } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { useSendKeys } from "./sendKeys";

const TARGET = "hylla.work@main/card/target";

describe("confirmation requires our uncertain attempt", () => {
  it("refuses an absent entry without throwing", () => {
    const { result } = renderHook(() => useSendKeys());
    expect(
      result.current.confirm(
        { text: "Never sent", to: ["lead"], files: [], links: [] },
        "absent",
      ),
    ).toBe(false);
  });

  it("a wrong key cannot forget the matching uncertain content", async () => {
    const { result } = renderHook(() => useSendKeys());
    const content = {
      text: "Pending words",
      to: ["lead"],
      files: [],
      links: [],
    };
    let key = "";
    await act(async () => {
      await expect(
        result.current.send(content, async (sentKey) => {
          key = sentKey;
          throw new HyllaClientError("network", "reply lost");
        }),
      ).rejects.toBeInstanceOf(HyllaClientError);
    });
    expect(result.current.confirm(content, `${key}-wrong`)).toBe(false);
    expect(result.current.confirm(content, key)).toBe(true);
    expect(result.current.confirm(content, key)).toBe(false);
  });
  it("does not confirm a key refused as belonging to something else", async () => {
    const { result } = renderHook(() => useSendKeys());
    const content = {
      text: "Exact words.",
      to: ["lead"],
      files: [],
      links: [],
    };
    let key = "";
    const collision = {
      error: "Already saved",
      already_saved: true,
      node_id: "hylla.work@main/comment/collision",
    };
    await act(async () => {
      await expect(
        result.current.send(content, async (sentKey) => {
          key = sentKey;
          throw collision;
        }),
      ).rejects.toBe(collision);
    });
    expect(key).not.toBe("");
    expect(result.current.confirm(content, key)).toBe(false);
    await act(async () => {
      await expect(
        result.current.send(content, async () => {
          throw collision;
        }),
      ).rejects.toBe(collision);
    });
  });
});

describe("what makes two sends the same content", () => {
  // A draft read back from the desktop lists a link's fields in the desktop's
  // order. Wrong fix: the links compared as written, so the same send takes a
  // new key and is saved twice.
  it("keeps the key when a link's fields come in another order", async () => {
    const { result } = renderHook(() => useSendKeys());
    const keys: string[] = [];
    const lost = async (key: string): Promise<string> => {
      keys.push(key);
      throw new HyllaClientError("tauri", "no reply", { timeoutMs: 10 });
    };
    const sends: LinkRequest[] = [
      { key: "r1", target: { kind: "card", id: TARGET } },
      { target: { id: TARGET, kind: "card" }, key: "r1" },
    ];
    for (const link of sends) {
      await act(async () => {
        await expect(
          result.current.send(
            {
              text: "See [Same](./ref/r1)",
              to: ["lead"],
              files: [],
              links: [link],
            },
            lost,
          ),
        ).rejects.toBeInstanceOf(HyllaClientError);
      });
    }
    expect(keys).toHaveLength(2);
    expect(keys[1]).toBe(keys[0]);
  });

  // A field the desktop sent as null. Wrong fix: every typeof "object" sorted as
  // a record, which throws on null, so the send fails before it leaves the box.
  it("sends a link holding a null field", async () => {
    const { result } = renderHook(() => useSendKeys());
    const link = {
      key: "r1",
      target: { kind: "card", id: TARGET, branch: null },
    } as unknown as LinkRequest;
    let node = "";
    await act(async () => {
      node = await result.current.send(
        { text: "See", to: ["lead"], files: [], links: [link] },
        async () => "hylla.work@main/comment/one",
      );
    });
    expect(node).toBe("hylla.work@main/comment/one");
  });
});
