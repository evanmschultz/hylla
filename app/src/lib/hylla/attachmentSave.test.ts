import { invoke } from "@tauri-apps/api/core";
import { afterEach, describe, expect, it, vi } from "vitest";
import { asciiJson, createHyllaClient, SAVE_PART_BYTES } from "./client";
import { HyllaClientError } from "./transport";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));

const invokeMock = vi.mocked(invoke);
afterEach(() => {
  vi.restoreAllMocks();
  invokeMock.mockReset();
});

const saved = {
  path: "/work/project/.hylla/attachments/photo.jpg",
  file_name: "photo.jpg",
  size: SAVE_PART_BYTES + 10,
  sha256: "a".repeat(64),
  media_type: "image/jpeg",
};

/** The error `call` was refused with; a call that resolved fails the test. */
async function refused(call: Promise<unknown>): Promise<HyllaClientError> {
  const got = await call.then(
    (value) => ({ value }),
    (error: unknown) => ({ error }),
  );
  if (!("error" in got)) throw new Error("the call was not refused");
  expect(got.error).toBeInstanceOf(HyllaClientError);
  return got.error as HyllaClientError;
}

/** The `x-hylla-part` header of one recorded raw call, parsed. */
function partOf(call: unknown[]): Record<string, unknown> {
  const options = call[2] as { headers: Record<string, string> };
  return JSON.parse(options.headers["x-hylla-part"]);
}

describe("a new attachment is sent in parts the link can carry", () => {
  it("splits a file larger than one part, in order, under one id, and the last part saves it", async () => {
    const bytes = new Uint8Array(SAVE_PART_BYTES + 10).map((_, i) => i % 251);
    invokeMock
      .mockResolvedValueOnce({ state: "receiving", received: SAVE_PART_BYTES })
      .mockResolvedValueOnce({ state: "saved", saved });
    const client = createHyllaClient({ transport: { kind: "tauri" } });
    await expect(
      client.attachmentSave(
        "/work/project/src",
        new Blob([bytes]),
        "photo.jpg",
      ),
    ).resolves.toEqual(saved);

    expect(invokeMock.mock.calls.map((c) => c[0])).toEqual([
      "hylla_attachment_save",
      "hylla_attachment_save",
    ]);
    const [first, second] = invokeMock.mock.calls.map(partOf);
    expect(first).toMatchObject({
      dir: "/work/project/src",
      name: "photo.jpg",
      offset: 0,
      total: SAVE_PART_BYTES + 10,
    });
    expect(second).toMatchObject({ offset: SAVE_PART_BYTES });
    expect(second.upload).toBe(first.upload);
    expect(String(first.upload)).toMatch(/^[0-9a-f]{32}$/);
    const sent = invokeMock.mock.calls.map((c) => c[1] as Uint8Array);
    expect(sent.map((b) => b.byteLength)).toEqual([SAVE_PART_BYTES, 10]);
    expect(Array.from(sent[1])).toEqual(
      Array.from(bytes.slice(SAVE_PART_BYTES)),
    );
  });

  it("refuses loudly when the desktop holds other than what was sent", async () => {
    invokeMock.mockResolvedValueOnce({ state: "receiving", received: 5 });
    const client = createHyllaClient({ transport: { kind: "tauri" } });
    const err = await client
      .attachmentSave(
        "/w",
        new Blob([new Uint8Array(SAVE_PART_BYTES + 1)]),
        "a",
      )
      .catch((e: unknown) => e);
    expect(err).toBeInstanceOf(HyllaClientError);
    expect((err as Error).message).toContain("holds 5 bytes");
  });

  it("names a folder to choose when the desktop says one is needed, in its own words, on both legs", async () => {
    const refusal = {
      error:
        "This folder is not in a git repository. Choose a folder for its attachments.",
      detail: "Project: /work/notes",
      choose_folder_for: "/work/notes",
    };
    invokeMock.mockRejectedValueOnce(JSON.stringify(refusal));
    const tauri = createHyllaClient({ transport: { kind: "tauri" } });
    const fromPhone = await refused(
      tauri.attachmentSave("/work/notes", new Blob(["x"]), "a.txt"),
    );
    expect(fromPhone.message).toBe(refusal.error);
    expect(fromPhone.body?.choose_folder_for).toBe("/work/notes");

    vi.spyOn(globalThis, "fetch").mockResolvedValue(
      new Response(JSON.stringify(refusal), { status: 409 }),
    );
    const http = createHyllaClient({
      transport: { kind: "http", baseUrl: "http://127.0.0.1:4952" },
    });
    const fromBrowser = await refused(
      http.attachmentSave("/work/notes", new Blob(["x"]), "a.txt"),
    );
    expect(fromBrowser.message).toBe(refusal.error);
    expect(fromBrowser.status).toBe(409);
    expect(fromBrowser.body?.choose_folder_for).toBe("/work/notes");
  });

  it("keeps the part header in ASCII so any file or folder name crosses", () => {
    const header = asciiJson({ name: "Skärmbild 😀.png", dir: "/Users/åsa" });
    expect(header).toMatch(/^[\x20-\x7e]*$/);
    expect(JSON.parse(header)).toEqual({
      name: "Skärmbild 😀.png",
      dir: "/Users/åsa",
    });
  });

  it("sends an answer's recipients and files beside its text, and no files when there are none", async () => {
    invokeMock.mockResolvedValue({
      answer_id: "a",
      run_id: null,
      step_key: null,
      run_status: null,
    });
    const client = createHyllaClient({ transport: { kind: "tauri" } });
    await client.kanbanCardAnswer(
      "c",
      "q",
      "yes",
      ["asker", "lead"],
      [saved.path],
    );
    await client.kanbanCardAnswer("c", "q", "no", ["asker"]);
    expect(invokeMock.mock.calls).toEqual([
      [
        "hylla_card_answer",
        {
          request: {
            card_id: "c",
            question_id: "q",
            text: "yes",
            to: ["asker", "lead"],
            attachments: [saved.path],
          },
        },
      ],
      [
        "hylla_card_answer",
        {
          request: {
            card_id: "c",
            question_id: "q",
            text: "no",
            to: ["asker"],
          },
        },
      ],
    ]);
  });

  it("sends a new card's and a comment's recipients, the field the desktop requires", async () => {
    invokeMock.mockResolvedValue({ node_id: "n", card_id: "c", attached: 0 });
    const client = createHyllaClient({ transport: { kind: "tauri" } });
    await client.kanbanCardCreate({
      key: "k",
      title: "T",
      body: "",
      column: "todo",
      to: ["lead"],
      attachments: [],
    });
    await client.kanbanCardComment("c", "k2", "hi", ["lead", "builder"], []);
    expect(invokeMock.mock.calls).toEqual([
      [
        "hylla_card_create",
        {
          request: {
            key: "k",
            title: "T",
            body: "",
            column: "todo",
            to: ["lead"],
          },
        },
      ],
      [
        "hylla_card_comment",
        {
          request: {
            card_id: "c",
            key: "k2",
            text: "hi",
            to: ["lead", "builder"],
          },
        },
      ],
    ]);
  });

  it("attaches saved files to a card or a node on it", async () => {
    invokeMock.mockResolvedValue([]);
    const client = createHyllaClient({ transport: { kind: "tauri" } });
    await client.cardAttach("card", null, ["/p"]);
    await client.cardAttach("card", "answer", ["/p"]);
    expect(invokeMock.mock.calls).toEqual([
      ["hylla_card_attach", { request: { card_id: "card", paths: ["/p"] } }],
      [
        "hylla_card_attach",
        { request: { card_id: "card", target_id: "answer", paths: ["/p"] } },
      ],
    ]);
  });
});
