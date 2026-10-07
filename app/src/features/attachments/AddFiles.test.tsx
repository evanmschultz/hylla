// @vitest-environment jsdom

import {
  createHyllaClient,
  type HyllaClient,
  HyllaClientError,
} from "@/lib/hylla";
import {
  FakeDisk,
  type FakeEntry,
} from "@/modules/explorer/fsBoundary.test-support";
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
import { createHash } from "node:crypto";
import { createRef, StrictMode } from "react";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import {
  AddFiles,
  folderLabel,
  NO_FOLDER,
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

beforeAll(() => {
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

const repo = (options?: ConstructorParameters<typeof FakeAttachments>[2]) =>
  new FakeAttachments("/work/hylla", true, options);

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

  it.each([
    [false],
    [true],
  ])("with no folder open (compact %s), holds the + back and says why before anything is picked", (compact) => {
    render(
      <AddFiles
        client={desktop(repo())}
        dir={null}
        compact={compact}
        onSaved={vi.fn()}
      />,
    );
    // No picker is offered that could only refuse what it picked.
    const button = screen.getByTestId("add-files-button");
    expect(button.hasAttribute("disabled")).toBe(true);
    expect(
      (screen.getByTestId("add-files-input") as HTMLInputElement).disabled,
    ).toBe(true);
    // The reason is drawn, compact too, and heard with the button.
    const place = screen.getByTestId("add-files-place");
    expect(place.textContent).toBe(NO_FOLDER);
    expect(place.className).not.toContain("sr-only");
    expect(button.getAttribute("aria-describedby")?.split(" ")).toContain(
      place.id,
    );
  });

  it("refuses a pasted file when no folder is open, in the same words", async () => {
    const place = repo();
    const box = createRef<HTMLTextAreaElement>();
    render(
      <>
        <textarea ref={box} aria-label="Answer" />
        <AddFiles
          client={desktop(place)}
          dir={null}
          pasteFrom={box}
          onSaved={vi.fn()}
        />
      </>,
    );
    const pasted = new Event("paste", { bubbles: true, cancelable: true });
    Object.defineProperty(pasted, "clipboardData", {
      value: { files: [new File(["x"], "a.png")] },
    });
    act(() => {
      box.current?.dispatchEvent(pasted);
    });
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toBe(`File not added${NO_FOLDER}`);
    expect(place.parts).toEqual([]);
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
