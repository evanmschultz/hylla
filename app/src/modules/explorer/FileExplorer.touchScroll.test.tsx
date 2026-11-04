// @vitest-environment jsdom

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
import {
  afterEach,
  beforeAll,
  beforeEach,
  describe,
  expect,
  it,
  vi,
} from "vitest";
import { FakeDisk, type FakeEntry } from "./fsBoundary.test-support";
import { LONG_PRESS_MS } from "./lib/useExplorerDnd";

/**
 * A finger sliding over the phone's file list is the reader scrolling it,
 * never a request to move a folder. The real explorer, its real tree hook and
 * its real drag hook run over a folder tree answered at the Tauri boundary
 * (Tauri's own `mockIPC`); every `fs_rename` the webview asks for is
 * recorded, so a move the reader never asked for is seen at the command that
 * would make it on disk. `FakeDisk` answers each command as the desktop's
 * does, and the real-app tier (`tests/real-app/explorer.test.ts`) runs the
 * same calls, renames included, on the real desktop and compares.
 */

const dir = (name: string): FakeEntry => ({ name, kind: "dir" });
const file = (name: string): FakeEntry => ({ name, kind: "file" });

/** The rows as the list draws them, top to bottom. */
const NAMES = ["hooks", "info", "lanes", "main", "readme.md"];

let disk: FakeDisk;
let renames: { from: string; to: string }[] = [];

/** Where a path is kept on the fake disk: every case shares one tree. */
const kept = (path: string) => path.replace(/^\/case\d+/, "");

beforeEach(() => {
  renames = [];
  // The shape of the folders that moved: a bare repository's root, where
  // `lanes` sits directly under `info`.
  disk = new FakeDisk(
    {
      "/hylla": [
        dir("hooks"),
        dir("info"),
        dir("lanes"),
        dir("main"),
        file("readme.md"),
      ],
      "/hylla/info": [],
      "/hylla/lanes": [],
    },
    kept,
  );
  mockWindows("main");
  mockIPC(
    (cmd, args) => {
      if (cmd === "fs_rename") {
        const a = args as { from: string; to: string };
        renames.push({ from: a.from, to: a.to });
        disk.rename(a.from, a.to);
        return null;
      }
      const answer = disk.handle(cmd, args);
      if (answer === undefined) throw new Error(`unexpected command ${cmd}`);
      return answer;
    },
    { shouldMockEvents: true },
  );
});

// jsdom lays nothing out, so the real virtualizer would mount no rows at all.
vi.mock("@tanstack/react-virtual", () => ({
  defaultRangeExtractor: () => [],
  useVirtualizer: ({ count }: { count: number }) => ({
    getTotalSize: () => count * 44,
    getVirtualItems: () =>
      Array.from({ length: count }, (_, index) => ({
        index,
        key: index,
        size: 44,
        start: index * 44,
      })),
    scrollToIndex: () => {},
    measure: () => {},
  }),
}));

import { FileExplorer } from "./FileExplorer";

beforeAll(() => {
  globalThis.ResizeObserver ??= class {
    observe() {}
    unobserve() {}
    disconnect() {}
  } as unknown as typeof ResizeObserver;
  Element.prototype.scrollIntoView ??= () => {};
});

// The explorer remembers where each root was left for the life of the page,
// so every case browses a root of its own.
let ROOT = "";
let cases = 0;
beforeEach(() => {
  cases += 1;
  ROOT = `/case${cases}/hylla`;
});

afterEach(() => {
  cleanup();
  vi.useRealTimers();
  clearMocks();
  vi.unstubAllEnvs();
  vi.restoreAllMocks();
});

function rowOf(name: string): HTMLElement {
  const row = document.querySelector<HTMLElement>(
    `[data-fs-path="${ROOT}/${name}"]`,
  );
  if (!row) throw new Error(`no row for ${name}`);
  return row;
}

/** Rows stacked as the phone draws them, a finger's height apart. */
const ROW_PX = 44;
const rowAt = (y: number): HTMLElement =>
  rowOf(NAMES[Math.floor(y / ROW_PX)] ?? "main");
/** A point on the row named, a little below its top. */
const onRow = (name: string) => NAMES.indexOf(name) * ROW_PX + 20;

type Pointer = "touch" | "mouse";

function point(
  type: string,
  target: EventTarget,
  y: number,
  pointer: Pointer,
): void {
  target.dispatchEvent(
    new PointerEvent(type, {
      bubbles: true,
      cancelable: true,
      pointerId: 7,
      pointerType: pointer,
      isPrimary: true,
      button: type === "pointermove" ? -1 : 0,
      clientX: 120,
      clientY: y,
    }),
  );
}

/** jsdom lays nothing out and has no hit test; the rows' order stands in. */
function hitTestByRowOrder(): void {
  Object.defineProperty(document, "elementFromPoint", {
    configurable: true,
    value: (_x: number, y: number) => rowAt(y),
  });
}

const wait = (ms: number) => new Promise((r) => setTimeout(r, ms));

/** The From and To paths as the reader sees them, inside `where`. */
function fromTo(where: HTMLElement): string[] {
  return ["explorer-move-from", "explorer-move-to"].map(
    (id) => within(where).getByTestId(id).textContent ?? "",
  );
}

/**
 * One upward flick that starts on `lanes` and lifts over `info`: how a reader
 * scrolls a list down. `cancelled` is whether WebKit took the gesture as a
 * scroll, which it does only when the list has more to show than fits.
 */
async function flickUp(cancelled: boolean): Promise<void> {
  hitTestByRowOrder();
  const start = onRow("lanes");
  const source = rowOf("lanes");
  await act(async () => {
    point("pointerdown", source, start, "touch");
    for (let y = start - 4; y >= start - 40; y -= 4) {
      point("pointermove", source, y, "touch");
    }
    point(
      cancelled ? "pointercancel" : "pointerup",
      source,
      start - 40,
      "touch",
    );
  });
  // `movePath` is async; give any rename it would ask for time to arrive.
  await wait(20);
}

/**
 * `name` dragged onto `onto` and let go. A finger first holds still for the
 * long press; a mouse moves at once.
 */
async function drag(name: string, onto: string, pointer: Pointer) {
  hitTestByRowOrder();
  const start = onRow(name);
  const end = onRow(onto);
  const source = rowOf(name);
  if (pointer === "touch") vi.useFakeTimers();
  try {
    await act(async () => {
      point("pointerdown", source, start, pointer);
    });
    if (pointer === "touch") {
      await act(async () => {
        await vi.advanceTimersByTimeAsync(LONG_PRESS_MS);
      });
      expect(screen.getByTestId("explorer-drag-ghost").textContent).toBe(name);
    }
    await act(async () => {
      const step = end < start ? -4 : 4;
      for (let y = start + step; step < 0 ? y >= end : y <= end; y += step) {
        point("pointermove", source, y, pointer);
      }
      point("pointerup", source, end, pointer);
      if (pointer === "touch") await vi.advanceTimersByTimeAsync(1);
    });
  } finally {
    if (pointer === "touch") vi.useRealTimers();
  }
  await wait(20);
}

async function list(
  mode: "phone" | "desktop",
  browseOnly = false,
): Promise<void> {
  if (mode === "phone") vi.stubEnv("MODE", "mobile");
  render(
    <FileExplorer
      rootPath={ROOT}
      onOpenFile={() => {}}
      drill={mode === "phone"}
      browseOnly={browseOnly}
    />,
  );
  await waitFor(() => {
    expect(screen.getAllByRole("treeitem")).toHaveLength(NAMES.length);
  });
}

describe("a finger sliding over the phone's file list moves nothing", () => {
  it("a flick over a list too short to scroll asks for no rename", async () => {
    await list("phone");
    await flickUp(false);
    expect(renames).toEqual([]);
    expect(screen.queryByRole("alertdialog")).toBeNull();
  });

  it("a flick WebKit takes as a scroll asks for no rename", async () => {
    await list("phone");
    await flickUp(true);
    expect(renames).toEqual([]);
  });

  it("a slide that starts before the long press ends never lifts the row", async () => {
    await list("phone");
    hitTestByRowOrder();
    const start = onRow("lanes");
    await act(async () => {
      point("pointerdown", rowOf("lanes"), start, "touch");
      point("pointermove", rowOf("lanes"), start - 12, "touch");
    });
    // Held past the long press after the slide: still a scroll.
    await act(() => wait(LONG_PRESS_MS + 30));
    expect(screen.queryByTestId("explorer-drag-ghost")).toBeNull();
    await act(async () => {
      point("pointermove", rowOf("lanes"), onRow("info"), "touch");
      point("pointerup", rowOf("lanes"), onRow("info"), "touch");
    });
    await wait(20);
    expect(renames).toEqual([]);
    expect(screen.queryByRole("alertdialog")).toBeNull();
  });
});

describe("the touch hold and the context menu share the real event path", () => {
  it("a bubbling move after the lift cancels the menu timer but keeps the drag", async () => {
    await list("phone");
    hitTestByRowOrder();
    vi.useFakeTimers();
    const source = rowOf("lanes");
    await act(async () => {
      point("pointerdown", source, onRow("lanes"), "touch");
      await vi.advanceTimersByTimeAsync(LONG_PRESS_MS);
    });
    expect(screen.getByTestId("explorer-drag-ghost").textContent).toBe("lanes");
    await act(async () => {
      point("pointermove", source, onRow("info"), "touch");
      await vi.advanceTimersByTimeAsync(701 - LONG_PRESS_MS);
    });
    expect(screen.queryByRole("menu")).toBeNull();
    expect(screen.getByTestId("explorer-drag-ghost").textContent).toBe("lanes");
    await act(async () => {
      point("pointerup", source, onRow("info"), "touch");
      await vi.advanceTimersByTimeAsync(1);
    });
    expect(fromTo(screen.getByRole("alertdialog"))).toEqual([
      "hylla/lanes",
      "hylla/info/lanes",
    ]);
    expect(renames).toEqual([]);
  });

  it("a stationary 700 ms hold opens the menu and cancels the lifted row", async () => {
    await list("phone");
    hitTestByRowOrder();
    vi.useFakeTimers();
    const source = rowOf("lanes");
    await act(async () => {
      point("pointerdown", source, onRow("lanes"), "touch");
      await vi.advanceTimersByTimeAsync(LONG_PRESS_MS);
    });
    expect(screen.getByTestId("explorer-drag-ghost").textContent).toBe("lanes");
    expect(screen.queryByRole("menu")).toBeNull();

    await act(async () => {
      await vi.advanceTimersByTimeAsync(701 - LONG_PRESS_MS);
    });
    expect(screen.getByRole("menu")).toBeTruthy();
    expect(screen.queryByTestId("explorer-drag-ghost")).toBeNull();
    await act(async () => {
      point("pointermove", rowOf("lanes"), onRow("info"), "touch");
      point("pointerup", rowOf("lanes"), onRow("info"), "touch");
      await vi.advanceTimersByTimeAsync(1);
    });
    expect(renames).toEqual([]);
    expect(screen.queryByRole("alertdialog")).toBeNull();
  });
});

describe("moving a folder asks first, names both paths, and can be undone", () => {
  it("on the phone, a long press lifts the folder and the move waits for a yes", async () => {
    await list("phone");
    await drag("lanes", "info", "touch");
    const ask = await screen.findByRole("alertdialog");
    expect(within(ask).getByText("Move this folder?")).toBeTruthy();
    // Named from the project's folder first, short enough to read at once.
    expect(fromTo(ask)).toEqual(["hylla/lanes", "hylla/info/lanes"]);
    // The safe answer has focus: Enter keeps the folder where it is.
    expect(document.activeElement?.textContent).toBe("Cancel");
    // In full on request.
    fireEvent.click(
      within(ask).getByRole("button", { name: "Show full paths" }),
    );
    expect(fromTo(ask)).toEqual([`${ROOT}/lanes`, `${ROOT}/info/lanes`]);
    expect(renames).toEqual([]);

    fireEvent.click(within(ask).getByRole("button", { name: "Move folder" }));
    await waitFor(() =>
      expect(renames).toEqual([
        { from: `${ROOT}/lanes`, to: `${ROOT}/info/lanes` },
      ]),
    );

    // The notice keeps the reader's choice of full paths.
    const notice = screen.getByTestId("explorer-move-notice");
    await waitFor(() =>
      expect(fromTo(notice)).toEqual([`${ROOT}/lanes`, `${ROOT}/info/lanes`]),
    );
    fireEvent.click(
      within(notice).getByRole("button", { name: "Show short paths" }),
    );
    expect(fromTo(notice)).toEqual(["hylla/lanes", "hylla/info/lanes"]);

    fireEvent.click(await screen.findByRole("button", { name: "Undo" }));
    await waitFor(() =>
      expect(renames).toEqual([
        { from: `${ROOT}/lanes`, to: `${ROOT}/info/lanes` },
        { from: `${ROOT}/info/lanes`, to: `${ROOT}/lanes` },
      ]),
    );
    expect(await screen.findByText("Moved lanes back")).toBeTruthy();
  });

  it("a long path breaks only after a slash, never inside a name", async () => {
    await list("phone");
    await drag("lanes", "info", "touch");
    const ask = await screen.findByRole("alertdialog");
    fireEvent.click(
      within(ask).getByRole("button", { name: "Show full paths" }),
    );
    for (const id of ["explorer-move-from", "explorer-move-to"]) {
      const shown = within(ask).getByTestId(id);
      const parts = (shown.textContent ?? "").split("/");
      // Every name is one unbreakable piece; the only break chances are the
      // <wbr> after each slash; a name wider than the box ends in an
      // ellipsis (`truncate` keeps it on one line too).
      const pieces = [...shown.querySelectorAll("span.truncate")];
      expect(pieces.map((p) => p.textContent)).toEqual(parts);
      expect(shown.querySelectorAll("wbr")).toHaveLength(parts.length - 1);
      for (const wbr of shown.querySelectorAll("wbr")) {
        expect(wbr.previousSibling?.textContent).toBe("/");
      }
    }
  });

  it("Cancel moves nothing", async () => {
    await list("phone");
    await drag("lanes", "info", "touch");
    const ask = await screen.findByRole("alertdialog");
    fireEvent.click(within(ask).getByRole("button", { name: "Cancel" }));
    await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull());
    await wait(20);
    expect(renames).toEqual([]);
  });

  it("on the desktop, a mouse drag of a folder asks too", async () => {
    await list("desktop");
    await drag("lanes", "info", "mouse");
    const ask = await screen.findByRole("alertdialog");
    expect(fromTo(ask)[1]).toBe("hylla/info/lanes");
    expect(renames).toEqual([]);
  });

  it("a file moves without asking and offers Undo", async () => {
    await list("desktop");
    await drag("readme.md", "info", "mouse");
    await waitFor(() =>
      expect(renames).toEqual([
        { from: `${ROOT}/readme.md`, to: `${ROOT}/info/readme.md` },
      ]),
    );
    expect(screen.queryByRole("alertdialog")).toBeNull();
    expect(await screen.findByRole("button", { name: "Undo" })).toBeTruthy();
  });
});

describe("a browser for choosing a folder changes nothing", () => {
  it.each([
    ["phone", "touch"],
    ["desktop", "mouse"],
  ] as const)("on the %s, a drag lifts and moves nothing", async (mode, pointer) => {
    await list(mode, true);
    hitTestByRowOrder();
    const start = onRow("lanes");
    await act(async () => {
      point("pointerdown", rowOf("lanes"), start, pointer);
    });
    await act(() => wait(LONG_PRESS_MS + 30));
    await act(async () => {
      point("pointermove", rowOf("lanes"), onRow("info"), pointer);
      point("pointerup", rowOf("lanes"), onRow("info"), pointer);
    });
    await wait(20);
    expect(screen.queryByTestId("explorer-drag-ghost")).toBeNull();
    expect(screen.queryByRole("alertdialog")).toBeNull();
    expect(renames).toEqual([]);
  });

  /** Every item of the menu open now, in order. */
  const menuItems = async () => {
    await screen.findByRole("menu");
    return screen.getAllByRole("menuitem").map((m) => m.textContent);
  };
  /** The list's own toolbar buttons, by name. */
  const tools = () =>
    ["Search files", "New file", "New folder", "Refresh"].filter(
      (name) => screen.queryByRole("button", { name }) !== null,
    );

  it("offers making a folder and nothing else, where the explorer offers everything", async () => {
    await list("desktop", true);
    expect(tools()).toEqual(["New folder", "Refresh"]);
    fireEvent.contextMenu(rowOf("lanes"));
    expect(await menuItems()).toEqual(["New Folder"]);
    fireEvent.keyDown(document.activeElement ?? document.body, {
      key: "Escape",
    });
    await waitFor(() => expect(screen.queryByRole("menu")).toBeNull());
    // The list's empty space too.
    fireEvent.contextMenu(screen.getByRole("tree"));
    expect(await menuItems()).toEqual(["New Folder"]);
    cleanup();

    cases += 1;
    ROOT = `/case${cases}/hylla`;
    await list("desktop", false);
    expect(tools()).toEqual([
      "Search files",
      "New file",
      "New folder",
      "Refresh",
    ]);
    fireEvent.contextMenu(rowOf("lanes"));
    expect(await menuItems()).toEqual(
      expect.arrayContaining([
        "Reveal in Finder",
        "New File",
        "New Folder",
        "Copy Path",
        "Delete",
      ]),
    );
  });
});

describe("an empty folder in the folder browser says what to do", () => {
  it("one line, never a blank box", async () => {
    render(
      <FileExplorer
        rootPath={`${ROOT}/info`}
        onOpenFile={() => {}}
        drill={false}
        browseOnly
      />,
    );
    expect((await screen.findByTestId("explorer-empty")).textContent).toBe(
      "No folders here yet. Use this one, or make a new folder.",
    );
  });
});
