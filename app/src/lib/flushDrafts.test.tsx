// @vitest-environment jsdom

import { saveBeforeQuit, tauriQuitClient } from "@/app/hooks/useAppCloseGuard";
import { useBoardDraft } from "@/features/kanban/boardDraft";
import { DraftBoard } from "@/features/kanban/boardDraft.test-support";
import { readDraft, useEditorDraft } from "@/modules/editor/lib/drafts";
import { initWorkbench } from "@/modules/workbench/store";
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { act, cleanup, renderHook, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
  DeviceDrafts,
  type StoreRecord,
  type WriteAnswer,
} from "./deviceDrafts";
import { installDeviceDrafts, useFieldDraft, writeParts } from "./fieldDraft";
import { flushDrafts, unsavedDrafts } from "./flushDrafts";
import { createHyllaClient, type LinkRequest } from "./hylla";

const transport = () => createHyllaClient({ transport: { kind: "tauri" } });

afterEach(() => {
  cleanup();
  installDeviceDrafts(null);
  clearMocks();
  vi.restoreAllMocks();
});

async function recovery(answer: () => Promise<WriteAnswer>) {
  mockIPC(async (command) => {
    if (command === "hylla_recovery_load")
      return { epoch: 31, records: [], unreadable: [] };
    if (command === "hylla_recovery_write") return answer();
    throw new Error(`unanswered command: ${command}`);
  });
  const drafts = new DeviceDrafts(transport());
  installDeviceDrafts(drafts);
  await drafts.load();
  return drafts;
}

describe("the shared quit and update draft drain", () => {
  it.each([
    "reject",
    "stale",
    "unreadable",
  ] as const)("keeps a device %s visible when the board owes nothing", async (kind) => {
    const drafts = await recovery(async () => {
      if (kind === "reject") return Promise.reject("disk refused");
      if (kind === "stale") return { kind, kept: { epoch: 32, seq: 9 } };
      return { kind, why: "record cannot be read" };
    });
    writeParts("new-card", [["title", "Keep these words"]]);
    const left = await flushDrafts();
    expect(left).toHaveLength(1);
    expect(left[0].id).toBe("device/new-card");
    expect(left[0].why).toContain(
      kind === "reject"
        ? "disk refused"
        : kind === "stale"
          ? "newer copy"
          : "record cannot be read",
    );
    expect(drafts.unsuccessfulKeys()).toEqual(["new-card"]);
  });

  /** An open file with unsaved changes the keystroke pause has not kept yet. */
  function unsavedFile(path: string, text: string) {
    const editor = renderHook(
      ({ dirty }) =>
        useEditorDraft({
          enabled: true,
          path,
          ready: true,
          failed: false,
          diskContent: "on disk\n",
          dirty,
          apply: () => {},
        }),
      { initialProps: { dirty: false } },
    );
    act(() => editor.result.current.note(text));
    editor.rerender({ dirty: true });
  }

  it("keeps a recovery copy of an unsaved file, then waits for the store to hold it", async () => {
    const drafts = await recovery(async () => ({ kind: "written" }));
    unsavedFile("/w/notes.md", "typed, not saved\n");
    expect(drafts.read("editor//w/notes.md")).toBeUndefined();
    let left: unknown;
    await act(async () => {
      left = await flushDrafts();
    });
    expect(left).toEqual([]);
    expect(readDraft("/w/notes.md")?.content).toBe("typed, not saved\n");
    expect(drafts.state("editor//w/notes.md").kind).toBe("kept");
  });

  it("names an unsaved file whose recovery copy the store refuses", async () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    await recovery(async () => Promise.reject("disk refused"));
    unsavedFile("/w/notes.md", "typed, not saved\n");
    let left: { id: string; why: string }[] = [];
    await act(async () => {
      left = await flushDrafts();
    });
    expect(left.map((d) => d.id)).toEqual(["device/editor//w/notes.md"]);
    expect(left[0].why).toContain("disk refused");
  });

  it("reports a pending device write at the quit deadline", async () => {
    await initWorkbench({ persist: false });
    let release!: () => void;
    const gate = new Promise<void>((resolve) => {
      release = resolve;
    });
    const drafts = await recovery(async () => {
      await gate;
      return { kind: "written" };
    });
    writeParts("new-card", [["title", "Pending words"]]);
    try {
      expect(unsavedDrafts().map((d) => d.id)).toEqual(["device/new-card"]);
      const left = await saveBeforeQuit({
        ...tauriQuitClient,
        saveWithinMs: 10,
      });
      expect(left?.drafts.map((d) => d.id)).toEqual(["device/new-card"]);
      expect(left?.drafts[0].why).toContain("pending");
    } finally {
      release();
      await drafts.flush();
    }
    expect(unsavedDrafts()).toEqual([]);
  });

  it("reports a failed recovery load even without a named box", async () => {
    mockIPC(async () => Promise.reject("recovery cannot open"));
    const drafts = new DeviceDrafts(transport());
    installDeviceDrafts(drafts);
    const left = await flushDrafts();
    expect(left).toHaveLength(1);
    expect(left[0].why).toContain("recovery cannot open");
    expect(drafts.unsuccessfulKeys()).toEqual(["(recovery store)"]);
  });

  it("does not turn an unavailable recovery store into empty success", async () => {
    expect(await flushDrafts()).toEqual([
      expect.objectContaining({
        id: "device/store",
        why: expect.stringContaining("not installed"),
      }),
    ]);
  });

  it("does not turn a rejected client flush and empty fallback into success", async () => {
    await initWorkbench({ persist: false });
    vi.spyOn(console, "error").mockImplementation(() => {});
    const left = await saveBeforeQuit({
      ...tauriQuitClient,
      flushDrafts: async () => {
        throw new Error("device disconnected");
      },
      unsavedDrafts: () => [],
    });
    expect(left?.drafts).toEqual([
      {
        id: "draft/save",
        what: "The drafts' save",
        why: "device disconnected",
      },
    ]);
  });

  it.each([
    false,
    true,
  ])("reports unreadable recovery files with unnamed=%s", async (unnamed) => {
    mockIPC(async (command) => {
      if (command === "hylla_recovery_load")
        return {
          epoch: 31,
          records: [],
          unreadable: [
            {
              file: "damaged.json",
              key: unnamed ? null : "comment/damaged",
              why: "damaged",
            },
          ],
        };
      throw new Error(`unanswered command: ${command}`);
    });
    const drafts = new DeviceDrafts(transport());
    installDeviceDrafts(drafts);
    expect(await flushDrafts()).toHaveLength(1);
    expect(drafts.unsuccessfulKeys()).toEqual([
      unnamed ? "(unreadable recovery file)" : "comment/damaged",
    ]);
  });

  it("preserves both the board refusal and the device failure in one drain", async () => {
    const board = new DraftBoard();
    const boardAnswers = board.answers();
    let reads = 0;
    mockIPC(async (command, args) => {
      if (command === "hylla_recovery_load")
        return { epoch: 31, records: [], unreadable: [] };
      if (command === "hylla_recovery_write")
        return Promise.reject("device disk refused");
      if (command === "hylla_draft_save")
        return Promise.reject({ error: "board save refused" });
      const answer = boardAnswers[command];
      if (answer) {
        const value = answer(args as Record<string, unknown>);
        if (command === "hylla_draft_get") reads++;
        return value;
      }
      throw new Error(`unanswered command: ${command}`);
    });
    const client = transport();
    const drafts = new DeviceDrafts(client);
    installDeviceDrafts(drafts);
    await drafts.load();
    const target = { card_id: "hylla.work@main/card/plan" };
    const key = "board-comment:plan";
    const { result } = renderHook(() => {
      const [text, setText] = useFieldDraft(key);
      useBoardDraft({
        client,
        target,
        key,
        text,
        setText,
        to: [],
        setTo: () => {},
        links: [] as LinkRequest[],
        setLinks: () => {},
      });
      return { text, setText };
    });
    await waitFor(() => expect(reads).toBeGreaterThan(0));
    await act(async () => {
      await drafts.flush();
    });
    act(() => result.current.setText("Words neither store kept"));
    let left!: Awaited<ReturnType<typeof flushDrafts>>;
    await act(async () => {
      left = await flushDrafts();
    });
    expect(left).toHaveLength(2);
    expect(left).toEqual(
      expect.arrayContaining([
        expect.objectContaining({
          id: `${target.card_id}|`,
          why: expect.stringContaining("board save refused"),
        }),
        expect.objectContaining({
          id: "device/comment/plan",
          why: expect.stringContaining("device disk refused"),
        }),
      ]),
    );
    expect(result.current.text).toBe("Words neither store kept");
    expect(drafts.read("comment/plan")?.text).toBe("Words neither store kept");
    expect(board.read(target)).toBeUndefined();
  });

  it("drains the place enqueued by the board answer before completing", async () => {
    const board = new DraftBoard();
    const boardAnswers = board.answers();
    const writes: StoreRecord[] = [];
    let release!: () => void;
    const gate = new Promise<void>((resolve) => {
      release = resolve;
    });
    let holdPlace = false;
    let reads = 0;
    mockIPC(async (command, args) => {
      if (command === "hylla_recovery_load")
        return { epoch: 31, records: [], unreadable: [] };
      if (command === "hylla_recovery_write") {
        const record = structuredClone(
          (args as { record: StoreRecord }).record,
        );
        writes.push(record);
        if (
          holdPlace &&
          typeof record.body.place === "string" &&
          JSON.parse(record.body.place).base === "v1"
        )
          await gate;
        return { kind: "written" };
      }
      const answer = boardAnswers[command];
      if (answer) {
        const value = answer(args as Record<string, unknown>);
        if (command === "hylla_draft_get") reads++;
        return value;
      }
      throw new Error(`unanswered command: ${command}`);
    });
    const client = transport();
    const drafts = new DeviceDrafts(client);
    installDeviceDrafts(drafts);
    await drafts.load();
    const target = { card_id: "hylla.work@main/card/plan" };
    const key = "board-comment:plan";
    const { result } = renderHook(() => {
      const [text, setText] = useFieldDraft(key);
      useBoardDraft({
        client,
        target,
        key,
        text,
        setText,
        to: [],
        setTo: () => {},
        links: [] as LinkRequest[],
        setLinks: () => {},
      });
      return { text, setText };
    });
    try {
      // The initial board read must settle before this test holds its save's place.
      await waitFor(() => expect(reads).toBeGreaterThan(0));
      await act(async () => {
        await drafts.flush();
      });
      holdPlace = true;
      act(() => result.current.setText("Words sent to the board"));
      let done = false;
      let drain!: Promise<unknown>;
      act(() => {
        drain = flushDrafts().then((left) => {
          done = true;
          return left;
        });
      });
      await waitFor(() =>
        expect(board.read(target)?.text).toBe("Words sent to the board"),
      );
      await waitFor(() =>
        expect(
          writes.some(
            (r) =>
              typeof r.body.place === "string" &&
              JSON.parse(r.body.place).base === "v1",
          ),
        ).toBe(true),
      );
      expect(done).toBe(false);
      await act(async () => {
        release();
        expect(await drain).toEqual([]);
      });
      expect(drafts.unsuccessfulKeys()).toEqual([]);
    } finally {
      cleanup();
      release();
      await drafts.flush();
    }
  });
});
