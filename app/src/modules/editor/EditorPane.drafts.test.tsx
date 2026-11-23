// @vitest-environment jsdom

import { createHash } from "node:crypto";
import { DeviceDrafts } from "@/lib/deviceDrafts";
import { deviceDrafts, installDeviceDrafts } from "@/lib/fieldDraft";
import { MemoryRecoveryStore } from "@/lib/fieldDraft.test-support";
import { flushDrafts } from "@/lib/flushDrafts";
import { setAsideKept } from "@/lib/setAside";
import { ThemeProvider } from "@/modules/theme";
import { EditorView } from "@codemirror/view";
import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import {
  act,
  cleanup,
  fireEvent,
  render,
  renderHook,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { toast } from "sonner";
import {
  afterEach,
  beforeAll,
  beforeEach,
  describe,
  expect,
  it,
  vi,
} from "vitest";
import { EditorPane } from "./EditorPane";
import { baseOf, readDraft, useDraftNotice, writeDraft } from "./lib/drafts";

// The editor, its document, its kept drafts and the theme run for real. Only
// the desktop answers, through Tauri's own IPC mock, in its reply shapes; the
// device's recovery store answers from memory under the real store's rules,
// and its web storage, which keeps only the closed notice, is a Map, as jsdom
// here has none.
await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("main");
  mocks.mockIPC(() => null, { shouldMockEvents: true });
});

function memoryStorage(): Storage {
  const m = new Map<string, string>();
  return {
    get length() {
      return m.size;
    },
    clear: () => m.clear(),
    getItem: (k) => m.get(k) ?? null,
    key: (i) => [...m.keys()][i] ?? null,
    removeItem: (k) => void m.delete(k),
    setItem: (k, v) => void m.set(k, String(v)),
  };
}

const GONE = "/w/gone.txt";
const MISSING = "No such file or directory (os error 2)";
/** What a reader is told first when the file is not there. */
const GONE_WORDS = "This file is gone or was moved.";

/** The desktop's files: a path absent here is gone. */
let files: Record<string, string>;
/** Every create and write the desktop was asked for, in order. */
let asked: string[];
let storage: Storage;
/** What the desktop does between this test's create and its write. */
let betweenCreateAndWrite: () => void;

/** The desktop's content version: SHA-256 of the bytes, as `fs/file.rs`. */
const version = (text: string) =>
  createHash("sha256").update(text, "utf8").digest("hex");

beforeAll(() => {
  Range.prototype.getClientRects ??= () =>
    ({ length: 0, item: () => null }) as unknown as DOMRectList;
  Range.prototype.getBoundingClientRect ??= () => new DOMRect();
  globalThis.ResizeObserver ??= class {
    observe() {}
    unobserve() {}
    disconnect() {}
  } as unknown as typeof ResizeObserver;
});

beforeEach(() => {
  vi.stubEnv("MODE", "mobile");
  storage = memoryStorage();
  vi.stubGlobal("localStorage", storage);
  installDeviceDrafts(DeviceDrafts.loaded(new MemoryRecoveryStore(), 1));
  files = {};
  asked = [];
  betweenCreateAndWrite = () => {};
  mockWindows("main");
  // Each answer in the shape and with the refusals of the desktop's own
  // command: create is create-new, a write may require the file and a version.
  mockIPC(
    (cmd, args) => {
      const a = (args ?? {}) as Record<string, unknown>;
      const path = String(a.path);
      switch (cmd) {
        case "fs_read_file": {
          const content = files[path];
          if (content === undefined) throw MISSING;
          return {
            kind: "text",
            content,
            size: content.length,
            mtime: 1,
            version: version(content),
          };
        }
        case "fs_stat": {
          const content = files[path];
          if (content === undefined) throw MISSING;
          return { size: content.length, mtime: 1, kind: "file" };
        }
        case "fs_create_file":
          asked.push(`create ${path}`);
          if (files[path] !== undefined) throw `already exists: ${path}`;
          files[path] = "";
          betweenCreateAndWrite();
          return null;
        case "fs_write_file": {
          asked.push(`write ${path} ${JSON.stringify(a.content)}`);
          const current = files[path];
          if (a.requireExisting === true && current === undefined)
            throw `not found: ${path}`;
          if (
            typeof a.expectedVersion === "string" &&
            version(current ?? "") !== a.expectedVersion
          ) {
            return {
              status: "version-conflict",
              currentVersion: version(current ?? ""),
            };
          }
          files[path] = String(a.content);
          return { status: "saved", mtime: 2, version: version(files[path]) };
        }
        default:
          return null;
      }
    },
    { shouldMockEvents: true },
  );
});

afterEach(async () => {
  cleanup();
  await new Promise((r) => setTimeout(r, 0));
  clearMocks();
  installDeviceDrafts(null);
  vi.unstubAllEnvs();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

const mount = () =>
  render(
    <ThemeProvider>
      <EditorPane path={GONE} />
    </ThemeProvider>,
  );

/** The kept-edits offer, once the file's read has failed. */
const offer = () => screen.findByRole("alert", { name: /Unsaved edits/ });

/** The boot notice one launch raises, if any. */
function bootNotice(): { description: string; onDismiss: () => void } | null {
  const warn = vi.spyOn(toast, "warning");
  const { unmount } = renderHook(() => useDraftNotice(true, () => {}));
  unmount();
  const call = warn.mock.calls[0];
  warn.mockRestore();
  return call
    ? (call[1] as { description: string; onDismiss: () => void })
    : null;
}

describe("a file that is gone", () => {
  it("says so in plain words, with the system's own words behind More", async () => {
    mount();
    const why = (await screen.findByText(GONE_WORDS)).closest('[role="alert"]');
    expect(why?.getAttribute("data-tone")).toBe("error");
    // Folded away until asked for.
    expect(screen.getByText(MISSING).closest("[hidden]")).not.toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Show more" }));
    expect(screen.getByText(MISSING).closest("[hidden]")).toBeNull();
  });

  it("any other refusal is said as the system said it", async () => {
    mockIPC(
      (cmd) => {
        if (cmd === "fs_read_file") throw "Permission denied (os error 13)";
        return null;
      },
      { shouldMockEvents: true },
    );
    mount();
    expect(
      await screen.findByText("Permission denied (os error 13)"),
    ).toBeTruthy();
    expect(screen.queryByText(GONE_WORDS)).toBeNull();
  });
});

describe("on the desktop, a file with unsaved changes at a quit", () => {
  const NOTES = "/w/notes.md";
  let dirty: boolean[];

  beforeEach(() => {
    vi.stubEnv("MODE", "test");
    dirty = [];
  });

  const open = () =>
    render(
      <ThemeProvider>
        <EditorPane path={NOTES} onDirtyChange={(d) => dirty.push(d)} />
      </ThemeProvider>,
    );

  const shown = (container: HTMLElement) =>
    container.querySelector(".cm-content")?.textContent;

  it("is kept as a recovery copy, and opens again with it as unsaved changes, the file on disk as it was", async () => {
    files[NOTES] = "on disk\n";
    const first = open();
    await waitFor(() => expect(shown(first.container)).toBe("on disk"));
    const content = first.container.querySelector<HTMLElement>(".cm-content");
    if (content === null) throw new Error("the editor did not mount");
    const view = EditorView.findFromDOM(content);
    act(() =>
      view?.dispatch({
        changes: { from: 0, insert: "typed " },
        userEvent: "input",
      }),
    );
    await waitFor(() => expect(dirty[dirty.length - 1]).toBe(true));
    // The quit's own save: it does not wait for the keystroke pause.
    let left: unknown;
    await act(async () => {
      left = await flushDrafts();
    });
    expect(left).toEqual([]);
    expect(readDraft(NOTES)?.content).toBe("typed on disk\n");

    // The next launch: the same store, a new page.
    cleanup();
    dirty = [];
    const second = open();
    await waitFor(() => expect(shown(second.container)).toBe("typed on disk"));
    await waitFor(() => expect(dirty[dirty.length - 1]).toBe(true));
    // Nothing asked, nothing written: the text is back as unsaved changes.
    expect(screen.queryByRole("alert", { name: /Unsaved edits/ })).toBeNull();
    expect(asked).toEqual([]);
    expect(files[NOTES]).toBe("on disk\n");
    expect(readDraft(NOTES)?.content).toBe("typed on disk\n");
  });

  it("keeps newer typing and the unanswered older copy through quit and reopen", async () => {
    files[NOTES] = "on disk\n";
    const store = new MemoryRecoveryStore();
    const seed = new DeviceDrafts(store);
    installDeviceDrafts(seed);
    await seed.load();
    writeDraft(NOTES, "older unsaved words\n", baseOf("earlier disk\n"));
    expect(await seed.flush()).toEqual([]);

    const load = store.recoveryLoad.bind(store);
    let release!: () => void;
    const held = new Promise<void>((resolve) => {
      release = resolve;
    });
    const loader = vi
      .spyOn(store, "recoveryLoad")
      .mockImplementation(async () => {
        await held;
        return load();
      });
    const firstDrafts = new DeviceDrafts(store);
    installDeviceDrafts(firstDrafts);
    const loading = firstDrafts.load();
    try {
      const first = open();
      await waitFor(() => expect(shown(first.container)).toBe("on disk"));
      const content = first.container.querySelector<HTMLElement>(".cm-content");
      if (content === null) throw new Error("the editor did not mount");
      const view = EditorView.findFromDOM(content);
      if (!view) throw new Error("no editor view");
      act(() => {
        view.dispatch({
          changes: { from: 0, insert: "newer typing: " },
          userEvent: "input",
        });
      });
      await waitFor(() =>
        expect(shown(first.container)).toBe("newer typing: on disk"),
      );
      await act(async () => {
        release();
        await loading;
      });
      const pending = await offer();
      expect(
        within(pending).getByRole("button", { name: "Restore" }),
      ).toBeTruthy();
      expect(
        within(pending).getByText(
          "You typed here since. Restore replaces what you typed.",
        ),
      ).toBeTruthy();
      await act(async () => {
        expect(await flushDrafts()).toEqual([]);
      });
      first.unmount();
      loader.mockRestore();

      const reopenedDrafts = new DeviceDrafts(store);
      installDeviceDrafts(reopenedDrafts);
      await reopenedDrafts.load();
      const second = open();
      await waitFor(() =>
        expect(shown(second.container)).toBe("newer typing: on disk"),
      );
      fireEvent.click(
        await screen.findByRole("button", {
          name: "Restore kept copy",
        }),
      );
      await waitFor(() =>
        expect(shown(second.container)).toBe("older unsaved words"),
      );
      expect(files[NOTES]).toBe("on disk\n");
      expect(asked).toEqual([]);
    } finally {
      release();
      await loading;
      loader.mockRestore();
    }
  });

  it("keeps a deliberate empty edit recoverable after restoring older words and reloading recovery", async () => {
    files[NOTES] = "on disk\n";
    const store = new MemoryRecoveryStore();
    const drafts = new DeviceDrafts(store);
    installDeviceDrafts(drafts);
    await drafts.load();
    await setAsideKept(drafts, `editor/${NOTES}`, "older words", "box-text");
    const first = open();
    await waitFor(() => expect(shown(first.container)).toBe("on disk"));
    const content = first.container.querySelector<HTMLElement>(".cm-content");
    if (!content) throw new Error("the editor did not mount");
    const view = EditorView.findFromDOM(content);
    if (!view) throw new Error("no editor view");
    act(() => {
      view.dispatch({
        changes: { from: 0, to: view.state.doc.length, insert: "" },
        userEvent: "input",
      });
    });
    await waitFor(() => expect(shown(first.container)).toBe(""));
    await waitFor(() => expect(dirty[dirty.length - 1]).toBe(true));
    fireEvent.click(
      await screen.findByRole("button", { name: "Restore kept copy" }),
    );
    await waitFor(() => expect(shown(first.container)).toBe("older words"));
    await act(async () => {
      expect(await flushDrafts()).toEqual([]);
    });
    first.unmount();

    const reopened = new DeviceDrafts(store);
    installDeviceDrafts(reopened);
    await reopened.load();
    const second = open();
    await waitFor(() => expect(shown(second.container)).toBe("older words"));
    // Both choices must survive a fresh recovery load, including deleting all text.
    const copies = await screen.findAllByRole("button", {
      name: "Restore kept copy",
    });
    expect(copies).toHaveLength(2);
    const empty = copies.find(
      (button) =>
        button.closest("details")?.querySelector("pre")?.textContent === "",
    );
    expect(empty).toBeDefined();
    expect(screen.getByText("Empty copy (no text).")).toBeTruthy();
    if (!empty) throw new Error("the empty recovery copy is missing");
    fireEvent.click(empty);
    await waitFor(() => expect(shown(second.container)).toBe(""));
    expect(files[NOTES]).toBe("on disk\n");
    expect(asked).toEqual([]);
  });

  it("shows a failed discard even when the copy leaves the local list", async () => {
    files[NOTES] = "on disk\n";
    const store = new MemoryRecoveryStore();
    installDeviceDrafts(DeviceDrafts.loaded(store, 1));
    await setAsideKept(
      deviceDrafts(),
      `editor/${NOTES}`,
      "kept words",
      "box-text",
    );
    const { container } = open();
    await waitFor(() => expect(shown(container)).toBe("on disk"));
    store.failWith = new Error("disk full");
    fireEvent.click(
      await screen.findByRole("button", { name: "Discard kept copy" }),
    );
    expect(
      (await screen.findByRole("alert", { name: "" })).textContent,
    ).toContain("Could not finish your choice");
    expect(shown(container)).toBe("on disk");
    store.failWith = null;
    await act(async () => {
      await deviceDrafts().flush();
    });
  });

  it("discovers an aside-only file once and restores it only by choice", async () => {
    files[NOTES] = "on disk\n";
    await setAsideKept(
      deviceDrafts(),
      `editor/${NOTES}`,
      "kept words\n",
      "box-text",
    );
    expect(readDraft(NOTES)).toBeNull();
    expect(bootNotice()?.description).toBe("notes.md");
    const { container } = open();
    await waitFor(() => expect(shown(container)).toBe("on disk"));
    const restore = await screen.findByRole("button", {
      name: "Restore kept copy",
    });
    expect(shown(container)).toBe("on disk");
    fireEvent.click(restore);
    await waitFor(() => expect(shown(container)).toBe("kept words"));
    await waitFor(() => expect(restore.hasAttribute("disabled")).toBe(false));
    expect(files[NOTES]).toBe("on disk\n");
    expect(bootNotice()?.description).toBe("notes.md");
    fireEvent.click(screen.getByRole("button", { name: "Discard kept copy" }));
    await waitFor(() =>
      expect(
        screen.queryByRole("button", { name: "Restore kept copy" }),
      ).toBeNull(),
    );
    expect(shown(container)).toBe("kept words");
  });

  it("with the file changed on disk since, offers the kept text and puts nothing into the file unasked", async () => {
    files[NOTES] = "changed by another program\n";
    writeDraft(NOTES, "typed on disk\n", baseOf("on disk\n"));
    const { container } = open();
    await waitFor(() =>
      expect(shown(container)).toBe("changed by another program"),
    );
    expect(await screen.findByRole("button", { name: "Restore" })).toBeTruthy();
    // The newer file is what the editor holds, saved: no auto save can write
    // the kept text over it until the person chooses.
    expect(shown(container)).toBe("changed by another program");
    expect(dirty).not.toContain(true);
    expect(asked).toEqual([]);
    expect(files[NOTES]).toBe("changed by another program\n");
    expect(readDraft(NOTES)?.content).toBe("typed on disk\n");
  });

  it("with the file gone at the next launch, offers the kept text and writes nothing unasked", async () => {
    writeDraft(GONE, "kept edit");
    mount();
    await offer();
    expect(
      screen.getByRole("button", { name: "Save as new file" }),
    ).toBeTruthy();
    expect(asked).toEqual([]);
    expect(readDraft(GONE)?.content).toBe("kept edit");
  });
});

describe("on the phone, kept edits for a file that is gone", () => {
  it("are offered where the file was, and Discard deletes them for good", async () => {
    writeDraft(GONE, "kept edit");
    expect(bootNotice()?.description).toBe("gone.txt");

    mount();
    const alert = await offer();
    expect(alert.getAttribute("data-tone")).toBe("warning");
    const save = screen.getByRole("button", { name: "Save as new file" });
    const discard = screen.getByRole("button", { name: "Discard" });
    // Why it could not open stays said, beside the choice, as an error.
    const why = screen.getByText(GONE_WORDS).closest('[role="alert"]');
    expect(why?.getAttribute("data-tone")).toBe("error");
    expect(save).toBeTruthy();

    fireEvent.click(discard);
    await waitFor(() =>
      expect(screen.queryByRole("alert", { name: /Unsaved edits/ })).toBeNull(),
    );
    expect(readDraft(GONE)).toBeNull();
    expect(asked).toEqual([]);

    // Relaunch: no notice, no offer.
    cleanup();
    expect(bootNotice()).toBeNull();
    mount();
    await screen.findByText(GONE_WORDS);
    expect(screen.queryByRole("alert", { name: /Unsaved edits/ })).toBeNull();
  });

  it("Save as new file writes them where the file was, then opens it", async () => {
    writeDraft(GONE, "kept edit\n");
    const { container } = mount();
    await offer();
    const dismiss = vi.spyOn(toast, "dismiss");
    fireEvent.click(screen.getByRole("button", { name: "Save as new file" }));
    // Answered: the boot notice naming it comes down too.
    await waitFor(() => expect(dismiss).toHaveBeenCalledWith("editor-drafts"));
    await waitFor(() =>
      expect(container.querySelector(".cm-content")?.textContent).toBe(
        "kept edit",
      ),
    );
    expect(asked).toEqual([`create ${GONE}`, `write ${GONE} "kept edit\\n"`]);
    expect(files[GONE]).toBe("kept edit\n");
    expect(readDraft(GONE)).toBeNull();
    expect(screen.queryByRole("alert")).toBeNull();
    cleanup();
    expect(bootNotice()).toBeNull();
  });

  it("Save as new file never writes over a file that is there", async () => {
    writeDraft(GONE, "kept edit\n");
    const error = vi.spyOn(toast, "error");
    mount();
    await offer();
    // The file is back, though its read failed: a write would replace it.
    files[GONE] = "theirs\n";
    fireEvent.click(screen.getByRole("button", { name: "Save as new file" }));
    await waitFor(() => expect(error).toHaveBeenCalled());
    expect(error.mock.calls[0][0]).toBe("Not saved: gone.txt is there");
    expect(asked).toEqual([`create ${GONE}`]);
    expect(files[GONE]).toBe("theirs\n");
    expect(readDraft(GONE)?.content).toBe("kept edit\n");
    // It opens what is there, and the kept edits are offered against it.
    await screen.findByRole("button", { name: "Restore" });
  });

  it("nor over one written between its create and its write", async () => {
    writeDraft(GONE, "kept edit\n");
    const error = vi.spyOn(toast, "error");
    betweenCreateAndWrite = () => {
      files[GONE] = "theirs\n";
    };
    mount();
    await offer();
    fireEvent.click(screen.getByRole("button", { name: "Save as new file" }));
    await waitFor(() => expect(error).toHaveBeenCalled());
    expect(error.mock.calls[0][0]).toBe("Not saved: gone.txt is there");
    expect(files[GONE]).toBe("theirs\n");
    expect(readDraft(GONE)?.content).toBe("kept edit\n");
    await screen.findByRole("button", { name: "Restore" });
  });

  it("says why when it cannot be saved there, and keeps the edits and the choice", async () => {
    writeDraft(GONE, "kept edit\n");
    const error = vi.spyOn(toast, "error");
    // The folder went too: the desktop refuses the create, and nothing is there.
    const refused = `${MISSING}: /w`;
    mockIPC(
      (cmd) => {
        if (cmd === "fs_create_file") throw refused;
        if (cmd === "fs_read_file" || cmd === "fs_stat") throw MISSING;
        if (cmd.startsWith("fs_")) throw `unexpected ${cmd}`;
        return null;
      },
      { shouldMockEvents: true },
    );
    mount();
    await offer();
    fireEvent.click(screen.getByRole("button", { name: "Save as new file" }));
    await waitFor(() => expect(error).toHaveBeenCalled());
    expect(error.mock.calls[0][0]).toBe("Couldn't save gone.txt");
    expect(error.mock.calls[0][1]?.description).toBe(refused);
    expect(readDraft(GONE)?.content).toBe("kept edit\n");
    await waitFor(() =>
      expect(
        screen
          .getByRole("button", { name: "Save as new file" })
          .hasAttribute("disabled"),
      ).toBe(false),
    );
    expect(screen.getByRole("button", { name: "Discard" })).toBeTruthy();
  });

  it("a closed boot notice stays closed on the next launch, and the edits stay kept", async () => {
    writeDraft(GONE, "kept edit");
    const first = bootNotice();
    expect(first).not.toBeNull();
    act(() => first?.onDismiss());
    expect(bootNotice()).toBeNull();
    expect(readDraft(GONE)?.content).toBe("kept edit");
    mount();
    await offer();
  });
});

describe("on the phone, older edits offered over what was typed", () => {
  const HERE = "/w/here.txt";
  const TYPED = "You typed here since. Restore replaces what you typed.";
  const DISCARD_EXPLANATION =
    "Discard dismisses this offer and leaves your current text in the editor.";

  /**
   * The file open and read while the drafts are still opening, with the
   * older edits kept before; `typing` is put in before they open.
   */
  async function openedLate(typing: string | null) {
    vi.spyOn(console, "error").mockImplementation(() => {});
    files[HERE] = "disk";
    const store = new MemoryRecoveryStore();
    store.epoch = 1;
    await store.recoveryWrite({
      key: `editor/${HERE}`,
      generation: { epoch: 1, seq: 1 },
      body: { draft: JSON.stringify({ content: "older", savedAt: 1 }) },
    });
    const drafts = new DeviceDrafts(store);
    installDeviceDrafts(drafts);
    const { container } = render(
      <ThemeProvider>
        <EditorPane path={HERE} />
      </ThemeProvider>,
    );
    const text = () => container.querySelector(".cm-content")?.textContent;
    const el = await waitFor(() => {
      const found = container.querySelector(".cm-content");
      if (!(found instanceof HTMLElement)) throw new Error("editor not up");
      return found;
    });
    const view = EditorView.findFromDOM(el);
    if (!view) throw new Error("no editor view");
    if (typing !== null) {
      act(() => {
        view.dispatch({
          changes: { from: view.state.doc.length, insert: typing },
          userEvent: "input",
        });
      });
    }
    await act(() => drafts.load());
    return { alert: await offer(), text };
  }

  it("say nothing of typing when nothing was typed", async () => {
    const { alert } = await openedLate(null);
    expect(within(alert).queryByText(TYPED)).toBeNull();
    expect(within(alert).queryByText(DISCARD_EXPLANATION)).toBeNull();
  });

  it("say what Restore replaces, and both lines go with Discard, which keeps the typing", async () => {
    const { alert, text } = await openedLate(" typed");
    expect(within(alert).getByText(TYPED)).toBeTruthy();
    expect(within(alert).getByText(DISCARD_EXPLANATION)).toBeTruthy();
    fireEvent.click(within(alert).getByRole("button", { name: "Discard" }));
    await waitFor(() =>
      expect(screen.queryByRole("alert", { name: /Unsaved edits/ })).toBeNull(),
    );
    expect(screen.queryByText(TYPED)).toBeNull();
    expect(screen.queryByText(DISCARD_EXPLANATION)).toBeNull();
    expect(text()).toBe("disk typed");
  });

  it("both lines go with Restore, which puts the older edits in", async () => {
    const { alert, text } = await openedLate(" typed");
    expect(within(alert).getByText(TYPED)).toBeTruthy();
    fireEvent.click(within(alert).getByRole("button", { name: "Restore" }));
    await waitFor(() =>
      expect(screen.queryByRole("alert", { name: /Unsaved edits/ })).toBeNull(),
    );
    expect(screen.queryByText(TYPED)).toBeNull();
    expect(screen.queryByText(DISCARD_EXPLANATION)).toBeNull();
    expect(text()).toBe("older");
  });
});
