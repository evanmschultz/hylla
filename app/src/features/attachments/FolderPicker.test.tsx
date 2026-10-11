// @vitest-environment jsdom

import { createHyllaClient } from "@/lib/hylla";
import {
  FakeDisk,
  type FakeEntry,
} from "@/modules/explorer/fsBoundary.test-support";
import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import {
  afterEach,
  beforeAll,
  beforeEach,
  describe,
  expect,
  it,
  vi,
} from "vitest";
import {
  answerAttachments,
  FakeAttachments,
} from "./attachmentBoundary.test-support";

/**
 * The attachments folder browser, in the app: the real picker over the real
 * explorer and the real client, with the desktop's commands answered at the
 * Tauri boundary (`mockIPC`). `FakeDisk` and `FakeAttachments` answer as the
 * desktop does; the real-app tier holds both to the real commands.
 * It opens at the project's attachments folder and never shows the project's
 * own files, so the worktree's root is not on offer.
 */

const dir = (name: string): FakeEntry => ({ name, kind: "dir" });

let renames = 0;

function disk(attachments: FakeEntry[] | null): FakeDisk {
  return new FakeDisk(
    {
      "/proj": [dir(".git"), dir(".hylla"), dir("src")],
      "/proj/.hylla": attachments ? [dir("attachments")] : [],
      ...(attachments ? { "/proj/.hylla/attachments": attachments } : {}),
      "/proj/src": [],
    },
    (path) => path.replace(/^\/case\d+/, ""),
  );
}

let place: FakeAttachments;

function answerFrom(d: FakeDisk): void {
  mockWindows("main");
  mockIPC(
    (cmd, args) => {
      if (cmd === "fs_rename") {
        renames += 1;
        return null;
      }
      const answer = d.handle(cmd, args);
      if (answer === undefined) throw new Error(`unexpected command ${cmd}`);
      return answer;
    },
    { shouldMockEvents: true },
  );
  answerAttachments(place);
}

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

import FolderPicker, { ProjectPicker } from "./FolderPicker";

beforeAll(() => {
  globalThis.ResizeObserver ??= class {
    observe() {}
    unobserve() {}
    disconnect() {}
  } as unknown as typeof ResizeObserver;
  Element.prototype.scrollIntoView ??= () => {};
});

let PROJECT = "";
let cases = 0;
beforeEach(() => {
  cases += 1;
  PROJECT = `/case${cases}/proj`;
  renames = 0;
  place = new FakeAttachments(PROJECT, true);
});

afterEach(async () => {
  cleanup();
  // The dialog's focus trap hands focus back on a timer it starts as it
  // unmounts; it must run while this file's document still exists.
  await new Promise((r) => setTimeout(r, 0));
  clearMocks();
});

function open(onChosen = vi.fn()) {
  render(
    <FolderPicker
      client={createHyllaClient({ transport: { kind: "tauri" } })}
      project={PROJECT}
      current={place.place()}
      onChosen={onChosen}
      onCancel={() => {}}
    />,
  );
  return onChosen;
}

describe("the attachments folder browser", () => {
  it("opens at the project's attachments folder, shows nothing above it, and chooses it", async () => {
    answerFrom(disk([dir("screens")]));
    const onChosen = open();
    await waitFor(() =>
      expect(screen.getByTestId("explorer-folder-name").textContent).toBe(
        "attachments",
      ),
    );
    await waitFor(() =>
      expect(
        screen
          .getAllByRole("treeitem")
          .map((r) => r.getAttribute("data-fs-path")),
      ).toEqual([`${PROJECT}/.hylla/attachments/screens`]),
    );
    // The project's own files, and its root, are not on offer.
    expect(
      document.querySelector(`[data-fs-path="${PROJECT}/src"]`),
    ).toBeNull();
    expect(screen.getByTestId("attachment-folder-chosen").textContent).toBe(
      "Files will go to proj/.hylla/attachments",
    );
    fireEvent.click(screen.getByRole("button", { name: "Use this folder" }));
    await waitFor(() =>
      expect(onChosen).toHaveBeenCalledWith({
        project: PROJECT,
        in_repo: true,
        folder: `${PROJECT}/.hylla/attachments`,
        chosen: true,
        choose_in: `${PROJECT}/.hylla/attachments`,
      }),
    );
    expect(place.choices).toEqual([`${PROJECT}/.hylla/attachments`]);
    expect(renames).toBe(0);
  });

  it("an empty attachments folder says what to do in one line", async () => {
    answerFrom(disk([]));
    open();
    expect((await screen.findByTestId("explorer-empty")).textContent).toBe(
      "No folders here yet. Use this one, or make a new folder.",
    );
    // Its frame is sized for a few folders, never the whole dialog.
    expect(screen.getByTestId("attachment-folder-frame").className).toContain(
      "h-[min(16rem,40vh)]",
    );
  });

  it("before the folder exists, says it will be made and chooses it", async () => {
    answerFrom(disk(null));
    const onChosen = open();
    expect(
      await screen.findByText(
        "Hylla makes this folder when it saves the first file.",
      ),
    ).toBeTruthy();
    expect(screen.queryByRole("tree")).toBeNull();
    // The box names the folder itself, never only a note.
    expect(screen.getByTestId("attachment-folder-frame").textContent).toContain(
      "proj/.hylla/attachments",
    );
    fireEvent.click(screen.getByRole("button", { name: "Use this folder" }));
    await waitFor(() => expect(onChosen).toHaveBeenCalledTimes(1));
    expect(place.choices).toEqual([`${PROJECT}/.hylla/attachments`]);
  });
});

describe("the project chooser", () => {
  let HOME = "";
  beforeEach(() => {
    HOME = `/case${cases}/home`;
    PROJECT = `${HOME}/proj`;
    place = new FakeAttachments(PROJECT, true, { home: HOME });
  });

  /** A home folder holding a repository and a loose folder of notes. */
  function homeDisk(): FakeDisk {
    return new FakeDisk(
      {
        "": [dir("home")],
        "/home": [dir("notes"), dir("proj")],
        "/home/notes": [],
        "/home/proj": [dir(".git"), dir("src")],
        "/home/proj/src": [],
      },
      (path) => path.replace(/^\/case\d+/, ""),
    );
  }

  const rows = () =>
    screen.getAllByRole("treeitem").map((r) => r.getAttribute("data-fs-path"));

  function choose(onChosen = vi.fn()) {
    render(
      <ProjectPicker
        client={createHyllaClient({ transport: { kind: "tauri" } })}
        onChosen={onChosen}
        onCancel={() => {}}
      />,
    );
    return onChosen;
  }

  // A long path wrapped a few letters a line on the phone; the name is what
  // a person knows a project by, and the path is there to check.
  it("browses up to the home folder from wherever the desktop started, opened at that folder", async () => {
    place = new FakeAttachments(PROJECT, true, {
      home: HOME,
      startedIn: `${PROJECT}/src`,
    });
    answerFrom(homeDisk());
    const onChosen = choose();
    // Home's own folders are on offer, with the way down to where the
    // desktop started open and that folder shown.
    await waitFor(() =>
      expect(rows()).toEqual([
        `${HOME}/notes`,
        `${HOME}/proj`,
        `${HOME}/proj/.git`,
        `${HOME}/proj/src`,
      ]),
    );
    await waitFor(() =>
      expect(screen.getByTestId("project-picker-path").textContent).toBe(
        `${PROJECT}/src`,
      ),
    );
    fireEvent.click(
      document.querySelector(`[data-fs-path="${PROJECT}"]`) as Element,
    );
    await waitFor(() =>
      expect(screen.getByTestId("project-picker-path").textContent).toBe(
        PROJECT,
      ),
    );
    fireEvent.click(screen.getByRole("button", { name: "Open this project" }));
    await waitFor(() => expect(onChosen).toHaveBeenCalledWith(PROJECT));
  });

  it("opens a folder outside any repository, because the person chose it", async () => {
    const notes = `${HOME}/notes`;
    place = new FakeAttachments(notes, false, { home: HOME, startedIn: HOME });
    answerFrom(homeDisk());
    const onChosen = choose();
    await waitFor(() => expect(rows()).toContain(notes));
    fireEvent.click(
      document.querySelector(`[data-fs-path="${notes}"]`) as Element,
    );
    await waitFor(() =>
      expect(screen.getByTestId("project-picker-path").textContent).toBe(notes),
    );
    fireEvent.click(screen.getByRole("button", { name: "Open this project" }));
    await waitFor(() => expect(onChosen).toHaveBeenCalledWith(notes));
    expect(place.opens).toEqual([{ dir: notes, chosen: true }]);
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("refuses a folder Hylla cannot write in, in plain words", async () => {
    place = new FakeAttachments(PROJECT, true, {
      home: HOME,
      startedIn: HOME,
      unwritable: [`${HOME}/notes`],
    });
    answerFrom(homeDisk());
    const onChosen = choose();
    await waitFor(() => expect(rows()).toContain(`${HOME}/notes`));
    fireEvent.click(
      document.querySelector(`[data-fs-path="${HOME}/notes"]`) as Element,
    );
    fireEvent.click(screen.getByRole("button", { name: "Open this project" }));
    expect((await screen.findByRole("alert")).textContent).toBe(
      "Hylla cannot write in that folder, so it cannot be a project. Choose a folder of your own.",
    );
    expect(onChosen).not.toHaveBeenCalled();
    // Choosing another folder takes the refusal away: it was about the folder
    // left, and kept it reads as one about the folder now shown.
    fireEvent.click(
      document.querySelector(`[data-fs-path="${PROJECT}"]`) as Element,
    );
    await waitFor(() =>
      expect(screen.getByTestId("project-picker-path").textContent).toBe(
        PROJECT,
      ),
    );
    expect(screen.queryByRole("alert")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Open this project" }));
    await waitFor(() => expect(onChosen).toHaveBeenCalledWith(PROJECT));
  });

  it("names the project shown by its folder's name, with its full path under it", async () => {
    answerFrom(homeDisk());
    const onChosen = choose();
    const chosen = await screen.findByTestId("attachment-folder-chosen");
    await waitFor(() =>
      expect(screen.getByTestId("project-picker-name").textContent).toBe(
        "proj",
      ),
    );
    const full = screen.getByTestId("project-picker-path");
    expect(full.textContent).toBe(PROJECT);
    expect(full.getAttribute("title")).toBe(PROJECT);
    expect(full.className).toContain("truncate");
    expect(chosen.textContent).toBe(`Project: proj${PROJECT}`);
    fireEvent.click(screen.getByRole("button", { name: "Open this project" }));
    await waitFor(() => expect(onChosen).toHaveBeenCalledWith(PROJECT));
  });

  it("says plainly when the desktop cannot say where to start, and never waits forever", async () => {
    mockWindows("main");
    mockIPC(() => {
      throw "No such file or directory (os error 2)";
    });
    const err = vi.spyOn(console, "error").mockImplementation(() => {});
    choose();
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toBe(
      "Hylla could not find a folder to start from. Close this and try again.",
    );
    expect(screen.queryByText("Finding the folder…")).toBeNull();
    expect(
      screen
        .getByRole("button", { name: "Open this project" })
        .hasAttribute("disabled"),
    ).toBe(true);
    err.mockRestore();
  });
});
