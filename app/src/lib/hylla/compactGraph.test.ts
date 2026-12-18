// @vitest-environment jsdom

import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { afterEach, expect, it, vi } from "vitest";
import { createHyllaClient, GRAPH_VIEW_GIVE_UP_MS } from "./client";

const query = {
  scope: { Artifact: { artifact_id: "sample", branch: "main" } },
  kinds: [],
  include_concept_groups: true,
};

afterEach(() => {
  clearMocks();
  vi.useRealTimers();
});

it("requests no further parts after the whole read has been given up", async () => {
  vi.useFakeTimers();
  const { header, bytes } = sample();
  let deliver!: (value: ArrayBuffer) => void;
  const open = new Promise<ArrayBuffer>((resolve) => {
    deliver = resolve;
  });
  let parts = 0;
  mockIPC((command) => {
    if (command === "hylla_graph_open") return open;
    parts++;
    return bytes.buffer;
  });
  const client = createHyllaClient({ transport: { kind: "tauri" } });
  const read = client.graphViewWatched(query);
  const timedOut = expect(read.answer).rejects.toMatchObject({
    timeoutMs: 10_000,
  });
  await vi.advanceTimersByTimeAsync(GRAPH_VIEW_GIVE_UP_MS);
  await timedOut;
  await expect(read.settled).resolves.toMatchObject({ ok: false });
  deliver(encode(header));
  await vi.advanceTimersByTimeAsync(0);
  expect(parts).toBe(0);
});

function sample() {
  // These ids sort in the opposite order in UTF-16.
  const text = new TextEncoder().encode("\ue000é𐀀B");
  const bytes = new Uint8Array(58 + text.length);
  new Float32Array(bytes.buffer, 0, 4).set([1, -2, 3, 4]);
  new Uint32Array(bytes.buffer, 16, 10).set([0, 1, 1, 0, 0, 0, 3, 5, 9, 10]);
  bytes.set([2, 1], 56);
  bytes.set(text, 58);
  const header = {
    version: 1,
    token: "sample-1",
    snapshot: 12,
    preparation_ms: 123.5,
    node_total: 2,
    edge_total: 3,
    link_count: 1,
    excluded: {
      nodes: 0,
      nodes_by_kind: {},
      edges_dangling_filtered: 1,
      edges_dangling_unresolved: 1,
      edges_left_out: 0,
    },
    concept_groups: [],
    kind_names: ["file", "function"],
    edge_types: [["depends_on", "calls"]],
    byte_length: bytes.length,
  };
  return { header, bytes };
}

function encode(header: unknown) {
  return new TextEncoder().encode(JSON.stringify(header)).buffer;
}

it("reads columns across part boundaries and reuses only the same client's token", async () => {
  const { header, bytes } = sample();
  const offsets: number[] = [];
  let opens = 0;
  mockIPC((command, args) => {
    if (command === "hylla_graph_open") {
      expect(args).toEqual({ query });
      opens++;
      return encode(header);
    }
    expect(command).toBe("hylla_graph_part");
    const { offset } = args as { offset: number };
    expect(args).toEqual({ token: header.token, offset });
    offsets.push(offset);
    return bytes.slice(offset, offset + 60).buffer;
  });
  const client = createHyllaClient({ transport: { kind: "tauri" } });
  const read = client.graphViewWatched(query);
  const view = await read.answer;
  if (!("compact" in view)) throw new Error("expected compact graph");
  expect(await read.settled).toEqual({ ok: true, view });
  expect(view.preparationMs).toBe(123.5);
  expect(view.edge_total).toBe(3);
  expect(view.positions).toEqual(Float32Array.of(1, -2, 3, 4));
  expect(view.links).toEqual(Uint32Array.of(0, 1));
  expect(view.pointKinds).toEqual(Uint32Array.of(1, 0));
  expect(view.flags).toEqual(Uint8Array.of(2, 1));
  expect(view.edgeKinds).toEqual(Uint32Array.of(0));
  expect(view.edgeTypes).toEqual([
    { edgeFamily: "depends_on", relationKind: "calls" },
  ]);
  expect(view.nameAt(0)).toBe("é");
  expect(view.idAt(1)).toBe("𐀀");
  expect(view.indexOf("\ue000")).toBe(0);
  expect(view.indexOf("𐀀")).toBe(1);
  expect(view.indexOf("𐀀B")).toBeUndefined();
  expect(await client.graphViewWatched(query).answer).toBe(view);
  const other = createHyllaClient({ transport: { kind: "tauri" } });
  expect(await other.graphViewWatched(query).answer).not.toBe(view);
  expect(opens).toBe(3);
  expect(offsets).toEqual([0, 60, 0, 60]);
});

it("rejects duplicate point kinds in the header dictionary", async () => {
  const { header, bytes } = sample();
  header.kind_names = ["file", "file"];
  mockIPC((command) =>
    command === "hylla_graph_open" ? encode(header) : bytes.buffer,
  );
  const client = createHyllaClient({ transport: { kind: "tauri" } });
  await expect(client.graphViewWatched(query).answer).rejects.toMatchObject({
    kind: "decode",
  });
});

it("rejects malformed graph bytes before publishing the view", async () => {
  const cases: [string, (bytes: Uint8Array) => ArrayBuffer][] = [
    ["no progress", () => new ArrayBuffer(0)],
    ["overrun", (b) => new ArrayBuffer(b.length + 1)],
    ["endpoint", (b) => b.fill(2, 16, 17).buffer as ArrayBuffer],
    ["kind", (b) => b.fill(2, 24, 25).buffer as ArrayBuffer],
    ["edge kind", (b) => b.fill(1, 32, 33).buffer as ArrayBuffer],
    ["split id", (b) => b.fill(2, 40, 41).buffer as ArrayBuffer],
    ["flags", (b) => b.fill(4, 56, 57).buffer as ArrayBuffer],
    ["UTF-8", (b) => b.fill(0xff, 61, 62).buffer as ArrayBuffer],
  ];
  for (const [name, damage] of cases) {
    const { header, bytes } = sample();
    mockIPC((command) =>
      command === "hylla_graph_open" ? encode(header) : damage(bytes),
    );
    const client = createHyllaClient({ transport: { kind: "tauri" } });
    const read = client.graphViewWatched(query);
    await expect(read.answer, name).rejects.toMatchObject({ kind: "decode" });
    await expect(read.settled, name).resolves.toMatchObject({ ok: false });
  }
});

it("rejects conflicting metadata for the same token", async () => {
  const { header, bytes } = sample();
  let raw = encode(header);
  mockIPC((command) => (command === "hylla_graph_open" ? raw : bytes.buffer));
  const client = createHyllaClient({ transport: { kind: "tauri" } });
  const first = await client.graphViewWatched(query).answer;
  const changes = {
    snapshot: header.snapshot + 1,
    kind_names: ["function", "file"],
    edge_types: [["depends_on", "reads"]],
    excluded: { ...header.excluded, edges_left_out: 1 },
    concept_groups: [
      {
        concept_id: "c",
        slug: "group",
        summary: "",
        summary_missing: true,
        members: ["\ue000"],
      },
    ],
  };
  for (const [key, value] of Object.entries(changes)) {
    raw = encode({ ...header, [key]: value });
    await expect(
      client.graphViewWatched(query).answer,
      key,
    ).rejects.toMatchObject({ kind: "decode" });
  }
  raw = encode(header);
  expect(await client.graphViewWatched(query).answer).toBe(first);
});

it("rejects a text length too short for nonempty ids before requesting parts", async () => {
  const { header } = sample();
  header.byte_length = 59;
  let parts = 0;
  mockIPC((command) => {
    if (command === "hylla_graph_open") return encode(header);
    parts++;
    return new ArrayBuffer(0);
  });
  const client = createHyllaClient({ transport: { kind: "tauri" } });
  await expect(client.graphViewWatched(query).answer).rejects.toMatchObject({
    kind: "decode",
  });
  expect(parts).toBe(0);
});

for (const stage of ["open", "last part"]) {
  it(`does not continue or cache when synchronous work exhausts the deadline at ${stage}`, async () => {
    vi.useFakeTimers();
    const { header, bytes } = sample();
    let late = true;
    let parts = 0;
    mockIPC((command) => {
      const opening = command === "hylla_graph_open";
      if (!opening) parts++;
      if (late) {
        const remaining = stage === "open" ? 0 : 1;
        vi.advanceTimersByTime(
          opening ? GRAPH_VIEW_GIVE_UP_MS - remaining : remaining,
        );
      }
      return opening ? encode(header) : bytes.buffer;
    });
    const client = createHyllaClient({ transport: { kind: "tauri" } });
    const read = client.graphViewWatched(query);
    await expect(read.answer).rejects.toMatchObject({ kind: "tauri" });
    await expect(read.settled).resolves.toMatchObject({
      ok: false,
      error: { timeoutMs: GRAPH_VIEW_GIVE_UP_MS },
    });
    expect(parts).toBe(stage === "open" ? 0 : 1);
    late = false;
    parts = 0;
    await client.graphViewWatched(query).answer;
    expect(parts).toBe(1);
  });
}

it("rejects a short desktop graph header instead of publishing a partial view", async () => {
  mockIPC(() => new ArrayBuffer(3));
  const client = createHyllaClient({ transport: { kind: "tauri" } });
  const read = client.graphViewWatched(query);
  await expect(read.answer).rejects.toThrow(/graph header/i);
  await expect(read.settled).resolves.toMatchObject({ ok: false });
});

it("times the current open separately even when it reuses the body", async () => {
  vi.useFakeTimers();
  const { header, bytes } = sample();
  mockIPC((command) => {
    const opening = command === "hylla_graph_open";
    vi.advanceTimersByTime(opening ? 7 : 13);
    return opening ? encode(header) : bytes.buffer;
  });
  const client = createHyllaClient({ transport: { kind: "tauri" } });
  const first = client.graphViewWatched(query);
  const view = await first.answer;
  const next = client.graphViewWatched(query);
  expect(await next.answer).toBe(view);
  expect(first.timing).toEqual({
    asked: 0,
    header: 7,
    body: 20,
    cached: false,
  });
  expect(next.timing).toEqual({
    asked: 20,
    header: 27,
    body: 27,
    cached: true,
  });
});
