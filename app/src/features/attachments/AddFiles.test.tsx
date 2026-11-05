// @vitest-environment jsdom

import { createHash } from "node:crypto";
import {
  createHyllaClient,
  type HyllaClient,
  HyllaClientError,
} from "@/lib/hylla";
import {
  FakeDisk,
  type FakeEntry,
} from "@/modules/explorer/fsBoundary.test-support";
import { emit } from "@tauri-apps/api/event";
import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { createRef, StrictMode, useState } from "react";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import {
  AddFiles,
  folderLabel,
  HELD_UNTIL_SENT,
  NO_PROJECT,
  NOT_IN_OWN,
  NOT_IN_REPO,
  pastedName,
  placeLabel,
} from "./AddFiles";
import {
  answerAttachments,
  FakeAttachments,
} from "./attachmentBoundary.test-support";

/**
 * The "+" that adds a file, in the app: the real component, the real client
 * and the real folder browser, with the desktop's commands answered at the
 * Tauri boundary (`mockIPC`). `FakeAttachments` and `FakeDisk` answer as the
 * desktop does; the real-app tier holds both to the real commands.
 */

// jsdom lays nothing out, so the real virtualizer would mount no rows at all.
vi.mock("@tanstack/react-virtual", () => ({
  defaultRangeExtractor: () => [],
  useVirtualizer: ({ count }: { count: number }) => ({
    getTotalSize: () => count * 24,
    getVirtualItems: () =>
      Array.from({ length: count }, (_, index) => ({
        index,
        key: index,
        size: 24,
        start: index * 24,
      })),
    scrollToIndex: () => {},
    measure: () => {},
  }),
}));

beforeAll(async () => {
  // The folder browser is loaded lazily. Its first load is the module's
  // first transform, which under a busy machine outlasts a `findBy` wait.
  await import("./FolderPicker");
  globalThis.ResizeObserver ??= class {
    observe() {}
    unobserve() {}
    disconnect() {}
  } as unknown as typeof ResizeObserver;
  Element.prototype.scrollIntoView ??= () => {};
});

afterEach(() => {
  cleanup();
  clearMocks();
});

const dir = (name: string): FakeEntry => ({ name, kind: "dir" });

/**
 * The desktop for one project: its attachment commands from `place`, and
 * its folders, where no attachments folder has been made yet.
 */
function desktop(place: FakeAttachments): HyllaClient {
  const disk = new FakeDisk({
    "": [dir("work")],
    "/work": [dir("hylla")],
    [place.project]: [dir(".hylla"), dir("src")],
    [`${place.project}/.hylla`]: [],
    [`${place.project}/src`]: [],
  });
  mockWindows("main");
  mockIPC(
    (cmd, args) => {
      const answer = disk.handle(cmd, args);
      if (answer === undefined) throw new Error(`unexpected command ${cmd}`);
      return answer;
    },
    { shouldMockEvents: true },
  );
  answerAttachments(place);
  return createHyllaClient({ transport: { kind: "tauri" } });
}

/** A repository in the home folder `/work`, where the project picker can go up to. */
const repo = (options?: ConstructorParameters<typeof FakeAttachments>[2]) =>
  new FakeAttachments("/work/hylla", true, { home: "/work", ...options });

/** What the desktop answers for a file saved whole in `folder`. */
function savedAs(name: string, bytes: string, folder: string) {
  return {
    path: `${folder}/${name}`,
    file_name: name,
    size: bytes.length,
    sha256: createHash("sha256").update(bytes).digest("hex"),
    media_type: "text/plain",
  };
}

function pick(files: File[]): void {
  const input = screen.getByTestId("add-files-input") as HTMLInputElement;
  Object.defineProperty(input, "files", { value: files, configurable: true });
  fireEvent.change(input);
}

describe("AddFiles", () => {
  it("says where a file goes before one is added", async () => {
    render(
      <StrictMode>
        <AddFiles
          client={desktop(repo())}
          dir="/work/hylla/src"
          onSaved={vi.fn()}
        />
      </StrictMode>,
    );
    expect(
      await screen.findByText("Saves to hylla/.hylla/attachments"),
    ).toBeTruthy();
  });

  it("saves a picked file on the desktop, then hands it on", async () => {
    const place = repo();
    const onSaved = vi.fn();
    render(
      <AddFiles
        client={desktop(place)}
        dir="/work/hylla/src"
        onSaved={onSaved}
      />,
    );
    await screen.findByText(/Saves to/);
    pick([new File(["png"], "shot.png", { type: "image/png" })]);
    await waitFor(() =>
      expect(onSaved).toHaveBeenCalledWith(
        savedAs("shot.png", "png", "/work/hylla/.hylla/attachments"),
      ),
    );
    // Sent as from the folder the person works in, which names the project.
    expect(place.parts).toEqual([
      expect.objectContaining({
        dir: "/work/hylla/src",
        name: "shot.png",
        offset: 0,
        total: 3,
      }),
    ]);
    expect(screen.getByTestId("add-files-status").textContent).toBe(
      "Added shot.png.",
    );
  });

  it("takes files pasted into the text box beside it, and leaves text alone", async () => {
    const place = repo();
    const onSaved = vi.fn();
    const box = createRef<HTMLTextAreaElement>();
    render(
      <>
        <textarea ref={box} aria-label="Answer" />
        <AddFiles
          client={desktop(place)}
          dir="/work/hylla"
          onSaved={onSaved}
          pasteFrom={box}
        />
      </>,
    );
    await screen.findByText(/Saves to/);
    const pasted = new File(["x"], "image.png", { type: "image/png" });
    const withFile = new Event("paste", { bubbles: true, cancelable: true });
    Object.defineProperty(withFile, "clipboardData", {
      value: { files: [pasted] },
    });
    act(() => {
      box.current?.dispatchEvent(withFile);
    });
    expect(withFile.defaultPrevented).toBe(true);
    await waitFor(() => expect(onSaved).toHaveBeenCalledTimes(1));
    expect(place.saved[0].file_name).toMatch(
      /^Pasted \d{4}-\d\d-\d\d \d\d\.\d\d\.\d\d\.png$/,
    );

    const textOnly = new Event("paste", { bubbles: true, cancelable: true });
    Object.defineProperty(textOnly, "clipboardData", { value: { files: [] } });
    act(() => {
      box.current?.dispatchEvent(textOnly);
    });
    expect(textOnly.defaultPrevented).toBe(false);
    expect(onSaved).toHaveBeenCalledTimes(1);
  });

  it("says a refusal in words and hands nothing on", async () => {
    const place = repo({ maxBytes: 1024 });
    const onSaved = vi.fn();
    render(
      <AddFiles client={desktop(place)} dir="/work/hylla" onSaved={onSaved} />,
    );
    await screen.findByText(/Saves to/);
    pick([new File(["x".repeat(2048)], "big.mov")]);
    const alert = await screen.findByRole("alert");
    expect(alert.getAttribute("data-tone")).toBe("error");
    expect(alert.textContent).toContain(
      'big.mov is 2.0 KB, over the 1.0 KB limit. To add it, raise "Largest attachment" in Settings.',
    );
    expect(onSaved).not.toHaveBeenCalled();
    expect(place.saved).toEqual([]);
  });

  it("shows a refusal from what the file was for, too", async () => {
    const onSaved = vi.fn(async () => {
      throw new HyllaClientError(
        "tauri",
        "This card changed, so the file was not attached.",
      );
    });
    render(
      <AddFiles client={desktop(repo())} dir="/work/hylla" onSaved={onSaved} />,
    );
    await screen.findByText(/Saves to/);
    pick([new File(["x"], "a.png")]);
    expect((await screen.findByRole("alert")).textContent).toContain(
      "This card changed",
    );
  });

  it("outside a repository, asks for a folder, then saves the waiting file there", async () => {
    const place = new FakeAttachments("/work/notes", false);
    const onSaved = vi.fn();
    render(
      <AddFiles client={desktop(place)} dir="/work/notes" onSaved={onSaved} />,
    );
    expect(await screen.findByText(NOT_IN_REPO)).toBeTruthy();
    pick([new File(["x"], "a.png")]);
    const picker = await screen.findByTestId("attachment-folder-picker");
    // The browser opens at the project's attachments folder, not its root.
    expect(
      within(picker).getByTestId("attachment-folder-chosen").textContent,
    ).toBe("Files will go to notes/.hylla/attachments");
    expect(onSaved).not.toHaveBeenCalled();
    fireEvent.click(
      within(picker).getByRole("button", { name: "Use this folder" }),
    );
    await waitFor(() =>
      expect(onSaved).toHaveBeenCalledWith(
        savedAs("a.png", "x", "/work/notes/.hylla/attachments"),
      ),
    );
    expect(place.choices).toEqual(["/work/notes/.hylla/attachments"]);
    expect(screen.queryByTestId("attachment-folder-picker")).toBeNull();
    expect(screen.getByTestId("add-files-place").textContent).toBe(
      "Saves to notes/.hylla/attachments",
    );
  });

  it("a folder set outside the project's .hylla folder is never shown as where files go", async () => {
    // A row the desktop keeps but will not save into: the project's root.
    const place = repo({ chosen: "/work/hylla" });
    render(
      <AddFiles
        client={desktop(place)}
        dir="/work/hylla/src"
        onSaved={vi.fn()}
      />,
    );
    expect(await screen.findByText(NOT_IN_OWN)).toBeTruthy();
    expect(screen.queryByText(/Saves to/)).toBeNull();
    pick([new File(["x"], "a.png")]);
    const picker = await screen.findByTestId("attachment-folder-picker");
    expect(
      within(picker).getByTestId("attachment-folder-chosen").textContent,
    ).toBe("Files will go to hylla/.hylla/attachments");
    expect(place.saved).toEqual([]);
  });

  it("saves nothing when the folder choice is cancelled, and says so", async () => {
    const place = new FakeAttachments("/work/notes", false);
    const onSaved = vi.fn();
    render(
      <AddFiles client={desktop(place)} dir="/work/notes" onSaved={onSaved} />,
    );
    await screen.findByText(NOT_IN_REPO);
    pick([new File(["x"], "a.png"), new File(["y"], "b.png")]);
    const picker = await screen.findByTestId("attachment-folder-picker");
    fireEvent.click(within(picker).getByRole("button", { name: "Cancel" }));
    expect((await screen.findByRole("alert")).textContent).toContain(
      "Not added: a.png, b.png. Hylla saves nothing until you choose a folder.",
    );
    expect(onSaved).not.toHaveBeenCalled();
    expect(place.saved).toEqual([]);
    expect(place.choices).toEqual([]);
  });

  // The person was told those files were not added: a folder chosen later by
  // its own link must not save them behind that word.
  it("a folder chosen after a cancel saves none of the files the cancel refused", async () => {
    const place = new FakeAttachments("/work/notes", false);
    const onSaved = vi.fn();
    render(
      <AddFiles client={desktop(place)} dir="/work/notes" onSaved={onSaved} />,
    );
    await screen.findByText(NOT_IN_REPO);
    pick([new File(["x"], "a.png")]);
    const first = await screen.findByTestId("attachment-folder-picker");
    fireEvent.click(within(first).getByRole("button", { name: "Cancel" }));
    expect((await screen.findByRole("alert")).textContent).toContain(
      "Not added: a.png.",
    );
    // Chosen by the link, with no file picked: no new file waits on it.
    fireEvent.click(
      screen.getByRole("button", { name: "Choose folder for files" }),
    );
    const second = await screen.findByTestId("attachment-folder-picker");
    fireEvent.click(
      within(second).getByRole("button", { name: "Use this folder" }),
    );
    await waitFor(() =>
      expect(screen.getByTestId("add-files-place").textContent).toBe(
        "Saves to notes/.hylla/attachments",
      ),
    );
    expect(place.choices).toEqual(["/work/notes/.hylla/attachments"]);
    // A file picked now is saved, and is the only one: a refused file that
    // still waited would have been saved by the choice, before it.
    pick([new File(["y"], "b.png")]);
    await waitFor(() =>
      expect(onSaved).toHaveBeenCalledWith(
        savedAs("b.png", "y", "/work/notes/.hylla/attachments"),
      ),
    );
    expect(onSaved).toHaveBeenCalledTimes(1);
    expect(place.saved.map((s) => s.file_name)).toEqual(["b.png"]);
  });

  it.each([
    [false],
    [true],
  ])("with no project open (compact %s), says why and asks for a project before anything is picked", async (compact) => {
    const place = repo();
    render(
      <AddFiles
        client={desktop(place)}
        dir={null}
        compact={compact}
        onSaved={vi.fn()}
      />,
    );
    // No file picker is offered that could only refuse what it picked.
    expect(
      (screen.getByTestId("add-files-input") as HTMLInputElement).disabled,
    ).toBe(true);
    // The reason is drawn, compact too, and heard with the button.
    const why = screen.getByTestId("add-files-place");
    expect(why.textContent).toBe(NO_PROJECT);
    expect(why.className).not.toContain("sr-only");
    const button = screen.getByTestId("add-files-button");
    expect(button.getAttribute("aria-describedby")?.split(" ")).toContain(
      why.id,
    );
    // The "+" asks for a project, where Hylla would never refuse to save.
    expect(button.hasAttribute("disabled")).toBe(false);
    // Its press keeps focus in the box being typed in: on the phone, focus
    // leaving it dropped the keyboard and moved the "+" from under the
    // finger, so the first tap did nothing.
    expect(fireEvent.mouseDown(button)).toBe(false);
    fireEvent.click(button);
    const picker = await screen.findByTestId("project-picker");
    fireEvent.click(
      within(picker).getByRole("button", { name: "Open this project" }),
    );
    await waitFor(() => expect(place.opened).toBe("/work/hylla"));
    expect(screen.queryByTestId("project-picker")).toBeNull();
  });

  // At the foot of a scrolling form it read "No project is open. Choose one
  // to", cut off at the fold. A reason wholly below the fold is left there:
  // nothing is shown cut, and the form does not move under the person.
  it.each([
    ["cut by the fold, is scrolled up just far enough to read whole", 90, 20],
    ["wholly below the fold, is left where it is", 110, 0],
    ["already whole, is left where it is", 60, 0],
  ])("with no project open, a reason %s", (_, top, scrolled) => {
    const rect = (t: number, b: number) =>
      ({
        top: t,
        bottom: b,
        left: 0,
        right: 0,
        width: 0,
        height: b - t,
        x: 0,
        y: t,
      }) as DOMRect;
    const rects = vi
      .spyOn(HTMLElement.prototype, "getBoundingClientRect")
      .mockImplementation(function (this: HTMLElement) {
        if (this.dataset.testid === "form-pane") return rect(0, 100);
        if (this.dataset.testid === "add-files-place")
          return rect(top, top + 30);
        return rect(0, 0);
      });
    const heights = vi
      .spyOn(HTMLElement.prototype, "clientHeight", "get")
      .mockImplementation(function (this: HTMLElement) {
        return this.dataset.testid === "form-pane" ? 100 : 0;
      });
    try {
      render(
        <div data-testid="form-pane" style={{ overflowY: "auto" }}>
          <AddFiles client={desktop(repo())} dir={null} onSaved={vi.fn()} />
        </div>,
      );
      expect(screen.getByTestId("add-files-place").textContent).toBe(
        NO_PROJECT,
      );
      expect(screen.getByTestId("form-pane").scrollTop).toBe(scrolled);
    } finally {
      rects.mockRestore();
      heights.mockRestore();
    }
  });

  it("with the open project's folder gone, says so and asks for a project", async () => {
    const place = repo();
    place.gone = true;
    render(
      <AddFiles client={desktop(place)} dir="/work/hylla" onSaved={vi.fn()} />,
    );
    const why = screen.getByTestId("add-files-place");
    await waitFor(() => expect(why.textContent).toBe(NO_PROJECT));
    place.gone = false;
    fireEvent.click(screen.getByTestId("add-files-button"));
    const picker = await screen.findByTestId("project-picker");
    fireEvent.click(
      within(picker).getByRole("button", { name: "Open this project" }),
    );
    await waitFor(() => expect(place.opened).toBe("/work/hylla"));
  });

  // Moved or deleted while the box was open: the next time the person comes
  // back to the window, or into the box, it says so, never a place Hylla
  // would refuse.
  it.each([
    ["the window comes back", () => window.dispatchEvent(new Event("focus"))],
    [
      "the box is clicked into",
      () => screen.getByTestId("add-files-button").focus(),
    ],
  ])("re-reads where files go when %s, and asks for a project once the folder has gone", async (_, back) => {
    const place = repo();
    render(
      <AddFiles client={desktop(place)} dir="/work/hylla" onSaved={vi.fn()} />,
    );
    const why = screen.getByTestId("add-files-place");
    await waitFor(() =>
      expect(why.textContent).toBe("Saves to hylla/.hylla/attachments"),
    );
    place.gone = true;
    act(back);
    await waitFor(() => expect(why.textContent).toBe(NO_PROJECT));
    // Put back, it is read as it is again.
    place.gone = false;
    act(() => {
      window.dispatchEvent(new Event("focus"));
    });
    await waitFor(() =>
      expect(why.textContent).toBe("Saves to hylla/.hylla/attachments"),
    );
  });

  it("refuses a project Hylla would not save in, in the dialog, and keeps it open", async () => {
    const place = repo({ startedIn: "/work", noProject: ["/work"] });
    render(<AddFiles client={desktop(place)} dir={null} onSaved={vi.fn()} />);
    fireEvent.click(screen.getByTestId("add-files-button"));
    const picker = await screen.findByTestId("project-picker");
    fireEvent.click(
      within(picker).getByRole("button", { name: "Open this project" }),
    );
    const alert = await within(picker).findByRole("alert");
    expect(alert.textContent).toBe(
      "That folder is not a project Hylla saves files in. Choose a project.",
    );
    expect(place.opened).toBeNull();
    expect(screen.getByTestId("project-picker")).toBeTruthy();
  });

  it("compact, beside Send, shows where files go and lets the person change it before adding", async () => {
    const place = repo();
    const onSaved = vi.fn();
    const note = document.createElement("div");
    document.body.append(note);
    try {
      render(
        <AddFiles
          client={desktop(place)}
          dir="/work/hylla/src"
          compact
          noteIn={note}
          onSaved={onSaved}
        />,
      );
      const where = await screen.findByText(
        "Saves to hylla/.hylla/attachments",
      );
      // Drawn on the line beside Send, not only heard with the "+".
      expect(note.contains(where)).toBe(true);
      expect(where.className).not.toContain("sr-only");
      const change = screen.getByRole("button", {
        name: "Change where files go",
      });
      // Its press keeps focus in the box being typed in, so the phone's
      // keyboard stays and the button stays under the finger.
      expect(fireEvent.mouseDown(change)).toBe(false);
      fireEvent.click(change);
      const picker = await screen.findByTestId("attachment-folder-picker");
      fireEvent.click(
        within(picker).getByRole("button", { name: "Use this folder" }),
      );
      await waitFor(() =>
        expect(place.choices).toEqual(["/work/hylla/.hylla/attachments"]),
      );
      expect(screen.queryByTestId("attachment-folder-picker")).toBeNull();
      // Nothing was added by choosing.
      expect(onSaved).not.toHaveBeenCalled();
    } finally {
      note.remove();
    }
  });

  it("in a bar of keys, keeps where files go heard only, with no change link", async () => {
    render(
      <AddFiles
        client={desktop(repo())}
        dir="/work/hylla"
        compact
        inBar
        onSaved={vi.fn()}
      />,
    );
    const where = await screen.findByText("Saves to hylla/.hylla/attachments");
    expect(where.className).toContain("sr-only");
    expect(screen.queryByTestId("add-files-change")).toBeNull();
  });

  it("in a bar of keys with no project open, says why only to the ear: drawn, it pushed the keys off the screen", () => {
    render(
      <AddFiles
        client={desktop(repo())}
        dir={null}
        compact
        inBar
        onSaved={vi.fn()}
      />,
    );
    const place = screen.getByTestId("add-files-place");
    expect(place.textContent).toBe(NO_PROJECT);
    expect(place.className).toContain("sr-only");
  });

  it("holds a file pasted with no project open until one is chosen, then saves it there", async () => {
    const place = repo();
    const onSaved = vi.fn();
    const box = createRef<HTMLTextAreaElement>();
    render(
      <>
        <textarea ref={box} aria-label="Answer" />
        <AddFiles
          client={desktop(place)}
          dir={null}
          pasteFrom={box}
          onSaved={onSaved}
        />
      </>,
    );
    const paste = () => {
      const pasted = new Event("paste", { bubbles: true, cancelable: true });
      Object.defineProperty(pasted, "clipboardData", {
        value: { files: [new File(["x"], "a.png")] },
      });
      act(() => {
        box.current?.dispatchEvent(pasted);
      });
    };
    paste();
    // Cancelled, nothing is saved, and that is said.
    const first = await screen.findByTestId("project-picker");
    fireEvent.click(within(first).getByRole("button", { name: "Cancel" }));
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toBe(
      "File not addedNot added: a.png. Hylla saves nothing until you choose a project.",
    );
    expect(place.parts).toEqual([]);

    paste();
    const picker = await screen.findByTestId("project-picker");
    fireEvent.click(
      within(picker).getByRole("button", { name: "Open this project" }),
    );
    await waitFor(() => expect(onSaved).toHaveBeenCalledTimes(1));
    expect(onSaved.mock.calls[0][0].path).toBe(
      "/work/hylla/.hylla/attachments/a.png",
    );
    expect(place.parts.map((p) => p.dir)).toEqual(["/work/hylla"]);
  });

  it("draws a refusal where its caller says, and never moves the + for it", async () => {
    const slot = document.createElement("div");
    document.body.append(slot);
    try {
      render(
        <AddFiles
          client={desktop(repo({ maxBytes: 1 }))}
          dir="/work/hylla"
          compact
          alertsIn={slot}
          onSaved={vi.fn()}
        />,
      );
      await screen.findByText(/Saves to/);
      pick([new File(["xx"], "a.png")]);
      const alert = await screen.findByRole("alert");
      expect(slot.contains(alert)).toBe(true);
      expect(screen.getByTestId("add-files").contains(alert)).toBe(false);
      // The group keeps its place beside Send; nothing makes it a row of its own.
      expect(screen.getByTestId("add-files").className).not.toContain(
        "basis-full",
      );
    } finally {
      slot.remove();
    }
  });
});

/**
 * The app's answer to `file_drop_kept`, in front of the desktop already
 * mocked: what the drop's catcher kept, or `null` where it kept nothing, as
 * for files that stay where they are.
 */
function keeps(kept: { paths: string[]; problems: string[] } | null): void {
  const internals = (
    window as unknown as {
      __TAURI_INTERNALS__: {
        invoke: (cmd: string, args?: unknown, options?: unknown) => unknown;
      };
    }
  ).__TAURI_INTERNALS__;
  const inner = internals.invoke;
  internals.invoke = async (cmd, args, options) =>
    cmd === "file_drop_kept" ? kept : inner(cmd, args, options);
}

const SAYS = "Drop files to send with your comment";

/**
 * A card: a thread and a box to write in, with the "+" beside Send, whose
 * drops are taken anywhere on the card.
 */
function Card({
  client,
  onSaved,
  inner,
  disabled = false,
}: {
  client: HyllaClient;
  onSaved: (s: unknown) => void;
  /** A second "+" with its own drop region inside the card. */
  inner?: (s: unknown) => void;
  /** Held back, as while the comment it adds to is sending. */
  disabled?: boolean;
}) {
  const [region, setRegion] = useState<HTMLElement | null>(null);
  return (
    <>
      <p data-testid="beside">Outside the card</p>
      <section ref={setRegion} data-testid="card" className="relative">
        <p data-testid="thread">The thread</p>
        {inner !== undefined && (
          <div data-testid="inner">
            <AddFiles
              client={client}
              dir="/work/hylla/src"
              label="Add to the inner box"
              onSaved={inner}
            />
          </div>
        )}
        <textarea aria-label="Comment" />
        <AddFiles
          client={client}
          dir="/work/hylla/src"
          compact
          disabled={disabled}
          dropRegion={region}
          dropSays={SAYS}
          onSaved={onSaved}
        />
      </section>
    </>
  );
}

/** Points every drop at `el`, as a drop over it would land. */
function over(el: Element): void {
  document.elementFromPoint = () => el;
}

async function native(
  kind: "enter" | "over" | "drop" | "leave",
  paths: string[] = [],
): Promise<void> {
  const position = { x: 10, y: 10 };
  const payload =
    kind === "leave"
      ? null
      : kind === "over"
        ? { position }
        : { paths, position };
  await act(async () => {
    await emit(`tauri://drag-${kind}`, payload);
  });
}

describe("files dropped from Finder", () => {
  const unlaid = document.elementFromPoint;
  afterEach(() => {
    document.elementFromPoint = unlaid;
  });
  const SOURCE = "/Users/me/Desktop/notes.md";
  const NOTES = new TextEncoder().encode("# notes");

  it("are added from anywhere on the card, with a sign while they are over it", async () => {
    const place = repo();
    place.offer(SOURCE, NOTES);
    const client = desktop(place);
    keeps(null);
    const onSaved = vi.fn();
    render(<Card client={client} onSaved={onSaved} />);
    await screen.findByText(/Saves to/);
    const card = screen.getByTestId("card");

    over(screen.getByTestId("thread"));
    await native("enter", [SOURCE]);
    expect(within(card).getByText(SAYS)).toBeTruthy();
    await native("drop", [SOURCE]);
    expect(screen.queryByText(SAYS)).toBeNull();
    await waitFor(() =>
      expect(onSaved).toHaveBeenCalledWith({
        ...savedAs("notes.md", "# notes", "/work/hylla/.hylla/attachments"),
        media_type: "text/markdown",
      }),
    );

    // On the box being written in, too.
    over(screen.getByRole("textbox", { name: "Comment" }));
    await native("drop", [SOURCE]);
    await waitFor(() => expect(onSaved).toHaveBeenCalledTimes(2));
    expect(place.saved.map((s) => s.file_name)).toEqual([
      "notes.md",
      "notes (2).md",
    ]);
  });

  it("leave the sign off once the drag leaves the card", async () => {
    const client = desktop(repo());
    keeps(null);
    render(<Card client={client} onSaved={vi.fn()} />);
    await screen.findByText(/Saves to/);
    over(screen.getByTestId("thread"));
    await native("enter", [SOURCE]);
    expect(screen.getByText(SAYS)).toBeTruthy();
    over(screen.getByTestId("beside"));
    await native("over");
    expect(screen.queryByText(SAYS)).toBeNull();
    over(screen.getByTestId("thread"));
    await native("over");
    expect(screen.getByText(SAYS)).toBeTruthy();
    await native("leave");
    expect(screen.queryByText(SAYS)).toBeNull();
  });

  it("go nowhere when dropped off the card, and to the inner box when dropped on it", async () => {
    const place = repo();
    place.offer(SOURCE, NOTES);
    const client = desktop(place);
    keeps(null);
    const card = vi.fn();
    const inner = vi.fn();
    render(<Card client={client} onSaved={card} inner={inner} />);
    await waitFor(() =>
      expect(screen.getAllByText(/Saves to/)).toHaveLength(2),
    );

    over(screen.getByTestId("beside"));
    await native("drop", [SOURCE]);

    over(within(screen.getByTestId("inner")).getByTestId("add-files-button"));
    await native("enter", [SOURCE]);
    expect(screen.queryByText(SAYS)).toBeNull();
    await native("drop", [SOURCE]);
    await waitFor(() => expect(inner).toHaveBeenCalledTimes(1));
    expect(card).not.toHaveBeenCalled();
    expect(place.saved).toHaveLength(1);
  });

  it("dropped while the comment sends are held, said, and added once it is sent", async () => {
    const place = repo();
    place.offer(SOURCE, NOTES);
    const client = desktop(place);
    keeps(null);
    const onSaved = vi.fn();
    const { rerender } = render(
      <Card client={client} onSaved={onSaved} disabled />,
    );
    await screen.findByText(/Saves to/);
    over(screen.getByTestId("thread"));
    await native("enter", [SOURCE]);
    expect(screen.getByText(SAYS)).toBeTruthy();
    await native("drop", [SOURCE]);
    expect(screen.queryByText(SAYS)).toBeNull();
    // Said in sight and heard, never saved into a comment already going.
    const held = await screen.findByTestId("add-files-held");
    expect(held.textContent).toBe(`${HELD_UNTIL_SENT} notes.md`);
    expect(screen.getByTestId("add-files-status").textContent).toBe(
      `${HELD_UNTIL_SENT} notes.md`,
    );
    expect(onSaved).not.toHaveBeenCalled();
    expect(place.saved).toEqual([]);

    rerender(<Card client={client} onSaved={onSaved} />);
    await waitFor(() =>
      expect(onSaved).toHaveBeenCalledWith({
        ...savedAs("notes.md", "# notes", "/work/hylla/.hylla/attachments"),
        media_type: "text/markdown",
      }),
    );
    expect(onSaved).toHaveBeenCalledTimes(1);
    expect(screen.queryByTestId("add-files-held")).toBeNull();
  });

  it("dropped as bytes while the comment sends are held too", async () => {
    const place = repo();
    const client = desktop(place);
    const onSaved = vi.fn();
    const { rerender } = render(
      <Card client={client} onSaved={onSaved} disabled />,
    );
    await screen.findByText(/Saves to/);
    const thread = screen.getByTestId("thread");
    const file = new File(["png"], "shot.png", { type: "image/png" });
    const dataTransfer = { files: [file], types: ["Files"], dropEffect: "" };
    fireEvent.dragOver(thread, { dataTransfer });
    fireEvent.drop(thread, { dataTransfer });
    expect((await screen.findByTestId("add-files-held")).textContent).toBe(
      `${HELD_UNTIL_SENT} shot.png`,
    );
    expect(onSaved).not.toHaveBeenCalled();
    rerender(<Card client={client} onSaved={onSaved} />);
    await waitFor(() =>
      expect(onSaved).toHaveBeenCalledWith(
        savedAs("shot.png", "png", "/work/hylla/.hylla/attachments"),
      ),
    );
  });

  it("take the copy the app kept of a file macOS removes after the drag", async () => {
    const place = repo();
    const kept = "/data/drops/1-ab/Screenshot.png";
    place.offer(kept, NOTES);
    const client = desktop(place);
    keeps({ paths: [kept], problems: [] });
    const onSaved = vi.fn();
    render(<Card client={client} onSaved={onSaved} />);
    await screen.findByText(/Saves to/);
    over(screen.getByTestId("thread"));
    await native("drop", [
      "/private/var/folders/x/TemporaryItems/Screenshot.png",
    ]);
    await waitFor(() =>
      expect(onSaved).toHaveBeenCalledWith(
        expect.objectContaining({ file_name: "Screenshot.png" }),
      ),
    );
  });

  it("say in words what the app could not keep, and add nothing", async () => {
    const place = repo();
    const client = desktop(place);
    const gone =
      "The dropped file was deleted before Hylla could save it: a.png.";
    keeps({ paths: [], problems: [gone] });
    const onSaved = vi.fn();
    render(<Card client={client} onSaved={onSaved} />);
    await screen.findByText(/Saves to/);
    over(screen.getByTestId("thread"));
    await native("drop", ["/private/var/folders/x/a.png"]);
    const alert = await screen.findByRole("alert");
    expect(alert.getAttribute("data-tone")).toBe("error");
    expect(alert.textContent).toBe(`File not added${gone}`);
    expect(onSaved).not.toHaveBeenCalled();
    expect(place.saved).toEqual([]);
  });

  it("in a browser page, are taken from anywhere on the card as their bytes", async () => {
    const place = repo();
    const client = desktop(place);
    const onSaved = vi.fn();
    render(<Card client={client} onSaved={onSaved} />);
    await screen.findByText(/Saves to/);
    const thread = screen.getByTestId("thread");
    const file = new File(["png"], "shot.png", { type: "image/png" });
    const dataTransfer = { files: [file], types: ["Files"], dropEffect: "" };
    fireEvent.dragOver(thread, { dataTransfer });
    expect(screen.getByText(SAYS)).toBeTruthy();
    fireEvent.drop(thread, { dataTransfer });
    expect(screen.queryByText(SAYS)).toBeNull();
    await waitFor(() =>
      expect(onSaved).toHaveBeenCalledWith(
        savedAs("shot.png", "png", "/work/hylla/.hylla/attachments"),
      ),
    );
  });
});

describe("names and places", () => {
  it("names a generic pasted picture by when it was pasted, and keeps a real name", () => {
    const at = new Date(2026, 9, 5, 9, 4, 7);
    expect(
      pastedName(new File(["x"], "image.png", { type: "image/png" }), at),
    ).toBe("Pasted 2026-10-05 09.04.07.png");
    expect(pastedName(new File(["x"], "", { type: "image/jpeg" }), at)).toBe(
      "Pasted 2026-10-05 09.04.07.jpg",
    );
    expect(pastedName(new File(["x"], "diagram.png"), at)).toBe("diagram.png");
  });

  it("says a folder inside the project from the project's name, and one outside in full", () => {
    const REPO = repo().place();
    expect(placeLabel(REPO)).toBe("hylla/.hylla/attachments");
    expect(placeLabel({ ...REPO, folder: "/elsewhere/files" })).toBe(
      "/elsewhere/files",
    );
    expect(placeLabel({ ...REPO, folder: null })).toBeNull();
  });

  it("with no project known, says a project's attachments folder from the project's name, never the desktop's full path", () => {
    expect(
      folderLabel("/Volumes/Build/lane/workspace/.hylla/attachments", null),
    ).toBe("workspace/.hylla/attachments");
    expect(folderLabel("/work/hylla/.hylla/attachments/2026", null)).toBe(
      "hylla/.hylla/attachments/2026",
    );
    // A folder the person chose outside any project has nothing shorter.
    expect(folderLabel("/elsewhere/files", null)).toBe("/elsewhere/files");
  });
});
