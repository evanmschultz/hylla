// @vitest-environment jsdom
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { afterEach, expect, it, vi } from "vitest";
import { createHyllaClient } from "./client";

afterEach(() => {
  clearMocks();
  vi.unstubAllGlobals();
});
const request = {
  card_id: "hylla.work@main/card/open",
  item_ids: ["hylla.work@main/comment/exposed"],
};

it("uses the one request envelope on native IPC", async () => {
  const calls: unknown[] = [];
  mockIPC((cmd, args) => {
    calls.push([cmd, args]);
    return { received: request.item_ids };
  });
  const client = createHyllaClient({ transport: { kind: "tauri" } });
  expect(await client.kanbanCardViewed(request)).toEqual({
    received: request.item_ids,
  });
  expect(calls).toEqual([["hylla_card_viewed", { request }]]);
});

it("posts only card and exposed IDs on HTTP", async () => {
  const fetch = vi.fn(async (url: URL, init: RequestInit) => {
    expect(url.pathname).toBe("/card_viewed");
    expect(init.method).toBe("POST");
    expect(JSON.parse(init.body as string)).toEqual(request);
    return new Response(JSON.stringify({ received: request.item_ids }), {
      status: 200,
    });
  });
  vi.stubGlobal("fetch", fetch);
  const client = createHyllaClient({
    transport: { kind: "http", baseUrl: "http://127.0.0.1:9" },
  });
  expect(await client.kanbanCardViewed(request)).toEqual({
    received: request.item_ids,
  });
  expect(fetch).toHaveBeenCalledTimes(1);
});
