// @vitest-environment jsdom

import {
  type AttachmentPlace,
  type HyllaClient,
  HyllaClientError,
  type SavedAttachment,
} from "@/lib/hylla";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { createRef, StrictMode } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
  AddFiles,
  folderLabel,
  NO_FOLDER,
  NOT_IN_OWN,
  NOT_IN_REPO,
  pastedName,
  placeLabel,
} from "./AddFiles";

// The folder browser is the app's file explorer, which reads the desktop's
// folders over IPC; here a stand-in says which folder the person chose.
vi.mock("./FolderPicker", () => ({
  default: ({
    project,
    current,
    onChosen,
    onCancel,
  }: {
    project: string;
    current: AttachmentPlace | null;
    onChosen: (p: AttachmentPlace) => void;
    onCancel: () => void;
  }) => (
    <div
      data-testid="folder-picker"
      data-project={project}
      data-opens-at={current?.choose_in}
    >
      <button
        type="button"
        onClick={() =>
          onChosen({
            project,
            in_repo: false,
            folder: `${project}/.hylla/attachments`,
            chosen: true,
            choose_in: `${project}/.hylla/attachments`,
          })
        }
      >
        Use this folder
      </button>
      <button type="button" onClick={onCancel}>
        Cancel
      </button>
    </div>
  ),
}));

afterEach(cleanup);

const REPO: AttachmentPlace = {
  project: "/work/hylla",
  in_repo: true,
  folder: "/work/hylla/.hylla/attachments",
  chosen: false,
  choose_in: "/work/hylla/.hylla/attachments",
};

function savedAs(name: string, folder = REPO.folder): SavedAttachment {
  return {
    path: `${folder}/${name}`,
    file_name: name,
    size: 3,
    sha256: "b".repeat(64),
    media_type: "image/png",
  };
}

function fakeClient(over: Partial<HyllaClient> = {}): HyllaClient {
  return {
    attachmentPlace: vi.fn(async () => REPO),
    attachmentSave: vi.fn(async (_dir: string, _blob: Blob, name: string) =>
      savedAs(name),
    ),
    attachmentCopyIn: vi.fn(),
    attachmentPlaceChoose: vi.fn(),
    ...over,
  } as unknown as HyllaClient;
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
          client={fakeClient()}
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
    const client = fakeClient();
    const onSaved = vi.fn();
    render(
      <AddFiles client={client} dir="/work/hylla/src" onSaved={onSaved} />,
    );
    await screen.findByText(/Saves to/);
    pick([new File(["png"], "shot.png", { type: "image/png" })]);
    await waitFor(() =>
      expect(onSaved).toHaveBeenCalledWith(savedAs("shot.png")),
    );
    expect(client.attachmentSave).toHaveBeenCalledWith(
      "/work/hylla/src",
      expect.any(File),
      "shot.png",
    );
    expect(screen.getByTestId("add-files-status").textContent).toBe(
      "Added shot.png.",
    );
  });

  it("takes files pasted into the text box beside it, and leaves text alone", async () => {
    const client = fakeClient();
    const onSaved = vi.fn();
    const box = createRef<HTMLTextAreaElement>();
    render(
      <>
        <textarea ref={box} aria-label="Answer" />
        <AddFiles
          client={client}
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
    const name = vi.mocked(client.attachmentSave).mock.calls[0][2];
    expect(name).toMatch(/^Pasted \d{4}-\d\d-\d\d \d\d\.\d\d\.\d\d\.png$/);

    const textOnly = new Event("paste", { bubbles: true, cancelable: true });
    Object.defineProperty(textOnly, "clipboardData", { value: { files: [] } });
    act(() => {
      box.current?.dispatchEvent(textOnly);
    });
    expect(textOnly.defaultPrevented).toBe(false);
    expect(onSaved).toHaveBeenCalledTimes(1);
  });

  it("says a refusal in words and hands nothing on", async () => {
    const refusal = {
      error:
        'big.mov is 30.0 MB, over the 25.0 MB limit. To add it, raise "Largest attachment" in Settings.',
    };
    const client = fakeClient({
      attachmentSave: vi.fn(async () => {
        throw new HyllaClientError("tauri", refusal.error, { body: refusal });
      }),
    });
    const onSaved = vi.fn();
    render(<AddFiles client={client} dir="/work/hylla" onSaved={onSaved} />);
    await screen.findByText(/Saves to/);
    pick([new File(["x"], "big.mov")]);
    const alert = await screen.findByRole("alert");
    expect(alert.getAttribute("data-tone")).toBe("error");
    expect(alert.textContent).toContain(refusal.error);
    expect(onSaved).not.toHaveBeenCalled();
  });

  it("shows a refusal from what the file was for, too", async () => {
    const onSaved = vi.fn(async () => {
      throw new HyllaClientError(
        "tauri",
        "This card changed, so the file was not attached.",
      );
    });
    render(
      <AddFiles client={fakeClient()} dir="/work/hylla" onSaved={onSaved} />,
    );
    await screen.findByText(/Saves to/);
    pick([new File(["x"], "a.png")]);
    expect((await screen.findByRole("alert")).textContent).toContain(
      "This card changed",
    );
  });

  it("outside a repository, asks for a folder, then saves the waiting file there", async () => {
    const plain: AttachmentPlace = {
      project: "/work/notes",
      in_repo: false,
      folder: null,
      chosen: false,
      choose_in: "/work/notes/.hylla/attachments",
    };
    let chosen = false;
    const client = fakeClient({
      attachmentPlace: vi.fn(async () => plain),
      attachmentSave: vi.fn(async (_d: string, _b: Blob, name: string) => {
        if (!chosen) {
          throw new HyllaClientError(
            "tauri",
            "This folder is not in a git repository.",
            {
              body: {
                error: "This folder is not in a git repository.",
                choose_folder_for: "/work/notes",
              },
            },
          );
        }
        return savedAs(name, "/work/notes/.hylla/attachments");
      }),
    });
    const onSaved = vi.fn();
    render(<AddFiles client={client} dir="/work/notes" onSaved={onSaved} />);
    expect(await screen.findByText(NOT_IN_REPO)).toBeTruthy();
    pick([new File(["x"], "a.png")]);
    const picker = await screen.findByTestId("folder-picker");
    expect(picker.getAttribute("data-project")).toBe("/work/notes");
    // The browser opens at the project's attachments folder, not its root.
    expect(picker.getAttribute("data-opens-at")).toBe(
      "/work/notes/.hylla/attachments",
    );
    expect(onSaved).not.toHaveBeenCalled();
    chosen = true;
    fireEvent.click(screen.getByText("Use this folder"));
    await waitFor(() =>
      expect(onSaved).toHaveBeenCalledWith(
        savedAs("a.png", "/work/notes/.hylla/attachments"),
      ),
    );
    expect(screen.queryByTestId("folder-picker")).toBeNull();
    expect(screen.getByTestId("add-files-place").textContent).toBe(
      "Saves to notes/.hylla/attachments",
    );
  });

  it("a folder set outside the project's .hylla folder is never shown as where files go", async () => {
    // A row the desktop keeps but will not save into: the project's root.
    const stale: AttachmentPlace = {
      ...REPO,
      folder: null,
      chosen: true,
    };
    const client = fakeClient({
      attachmentPlace: vi.fn(async () => stale),
      attachmentSave: vi.fn(async () => {
        throw new HyllaClientError("tauri", NOT_IN_OWN, {
          body: { error: NOT_IN_OWN, choose_folder_for: REPO.project },
        });
      }),
    });
    render(
      <AddFiles client={client} dir="/work/hylla/src" onSaved={vi.fn()} />,
    );
    expect(await screen.findByText(NOT_IN_OWN)).toBeTruthy();
    expect(screen.queryByText(/Saves to/)).toBeNull();
    pick([new File(["x"], "a.png")]);
    const picker = await screen.findByTestId("folder-picker");
    expect(picker.getAttribute("data-opens-at")).toBe(
      "/work/hylla/.hylla/attachments",
    );
  });

  it("saves nothing when the folder choice is cancelled, and says so", async () => {
    const client = fakeClient({
      attachmentSave: vi.fn(async () => {
        throw new HyllaClientError("tauri", "x", {
          body: { error: "x", choose_folder_for: "/work/notes" },
        });
      }),
    });
    const onSaved = vi.fn();
    render(<AddFiles client={client} dir="/work/notes" onSaved={onSaved} />);
    pick([new File(["x"], "a.png"), new File(["y"], "b.png")]);
    await screen.findByTestId("folder-picker");
    fireEvent.click(screen.getByText("Cancel"));
    expect((await screen.findByRole("alert")).textContent).toContain(
      "Not added: a.png, b.png. Hylla saves nothing until you choose a folder.",
    );
    expect(onSaved).not.toHaveBeenCalled();
  });

  it.each([
    [false],
    [true],
  ])("with no folder open (compact %s), holds the + back and says why before anything is picked", (compact) => {
    const client = fakeClient();
    render(
      <AddFiles
        client={client}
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
    const client = fakeClient();
    const box = createRef<HTMLTextAreaElement>();
    render(
      <>
        <textarea ref={box} aria-label="Answer" />
        <AddFiles
          client={client}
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
    expect(client.attachmentSave).not.toHaveBeenCalled();
  });

  it("draws a refusal where its caller says, and never moves the + for it", async () => {
    const client = fakeClient({
      attachmentSave: vi.fn(async () => {
        throw new HyllaClientError("tauri", "Too big.");
      }),
    });
    const slot = document.createElement("div");
    document.body.append(slot);
    try {
      render(
        <AddFiles
          client={client}
          dir="/work/hylla"
          compact
          alertsIn={slot}
          onSaved={vi.fn()}
        />,
      );
      await screen.findByText(/Saves to/);
      pick([new File(["x"], "a.png")]);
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
