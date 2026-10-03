// @vitest-environment jsdom

import { emit } from "@tauri-apps/api/event";
import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import {
  act,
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
  FakeDisk,
  type FakeEntry,
  MISSING_FOLDER,
} from "./fsBoundary.test-support";

/**
 * The real explorer, its real tree hook, its real watch leases and Tauri's
 * real event and webview modules, over a folder tree answered at the Tauri
 * boundary with Tauri's own mock (`mockIPC`), in the commands' wire shapes.
 * What moves between a tap and the list is all the app's own code.
 */

const dir = (name: string): FakeEntry => ({ name, kind: "dir" });
const file = (name: string): FakeEntry => ({ name, kind: "file" });

/** Every case browses its own root over this one tree. */
const DISK = new FakeDisk(
  {
    "/proj": [dir("docs"), dir("src"), file("README.md")],
    "/proj/docs": [file("guide.md")],
    "/proj/src": [dir("app"), dir("lib"), file("main.ts")],
    "/proj/src/app": [dir("views"), file("App.tsx")],
    "/proj/src/app/views": [file("Home.tsx")],
    "/proj/src/lib": [],
  },
  (path) => path.replace(/^\/case\d+/, ""),
);

beforeEach(() => {
  mockWindows("main");
  mockIPC(
    (cmd, args) => {
      const answer = DISK.handle(cmd, args);
      if (answer === undefined) throw new Error(`unexpected command ${cmd}`);
      return answer;
    },
    { shouldMockEvents: true },
  );
});

/** Files dropped on the window at a point, as the webview reports a drop. */
async function dropOnWindow(paths: string[], at: { x: number; y: number }) {
  await act(async () => {
    await emit("tauri://drag-drop", { paths, position: at });
  });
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
  ROOT = `/case${cases}/proj`;
});

afterEach(() => {
  cleanup();
  clearMocks();
  vi.unstubAllEnvs();
});

/** The list as a reader meets it: each row's name, top to bottom. */
function listed(): string[] {
  return screen
    .getAllByRole("treeitem")
    .map((row) => row.getAttribute("data-fs-path") ?? "")
    .map((path) => path.slice(ROOT.length + 1));
}

/** The list holds these rows and has stopped moving, so a tap now counts. */
async function shows(names: string[]): Promise<void> {
  await waitFor(() => {
    expect(listed()).toEqual(names);
    expect(document.querySelector("[data-moving]")).toBeNull();
  });
}

/** A finger's tap: a click that carries a count, which a key press does not. */
function finger(target: Element): void {
  fireEvent.click(target, { detail: 1 });
}

function rowOf(path: string): Element {
  const row = document.querySelector(`[data-fs-path="${ROOT}/${path}"]`);
  if (!row) throw new Error(`no row for ${path}; the list has ${listed()}`);
  return row;
}

function tap(path: string): void {
  finger(rowOf(path));
}

const folderName = () => screen.getByTestId("explorer-folder-name").textContent;
const back = () => screen.queryByTestId("explorer-back");

describe("the phone's file list moves into a folder", () => {
  it("tapping a folder leaves none of its parent's other entries in the list", async () => {
    vi.stubEnv("MODE", "mobile");
    render(<FileExplorer rootPath={ROOT} onOpenFile={() => {}} />);
    await shows(["docs", "src", "README.md"]);
    // The top folder has nowhere to go back to.
    expect(back()).toBeNull();

    tap("src");
    await shows(["src/app", "src/lib", "src/main.ts"]);
    expect(folderName()).toBe("src");
    expect(back()?.textContent).toBe("Back to proj");
    // A flat list of one folder: nothing nested, nothing that claims to expand.
    for (const row of screen.getAllByRole("treeitem")) {
      expect(row.getAttribute("aria-level")).toBe("1");
      expect(row.hasAttribute("aria-expanded")).toBe(false);
    }
    expect(screen.getByRole("tree", { name: "Files in src" })).toBeTruthy();
    // One name on the row itself: iOS reads a row's text pieces as separate
    // stops, and read ", folder" alone.
    expect(rowOf("src/app").getAttribute("aria-label")).toBe("app, folder");
    expect(rowOf("src/main.ts").hasAttribute("aria-label")).toBe(false);
  });

  it("goes three folders deep and back out, one folder at a time", async () => {
    vi.stubEnv("MODE", "mobile");
    render(<FileExplorer rootPath={ROOT} onOpenFile={() => {}} />);
    await shows(["docs", "src", "README.md"]);

    tap("src");
    await shows(["src/app", "src/lib", "src/main.ts"]);
    tap("src/app");
    await shows(["src/app/views", "src/app/App.tsx"]);
    expect(back()?.textContent).toBe("Back to src");
    tap("src/app/views");
    await shows(["src/app/views/Home.tsx"]);
    expect(folderName()).toBe("views");
    expect(back()?.textContent).toBe("Back to app");

    finger(back() as HTMLElement);
    await shows(["src/app/views", "src/app/App.tsx"]);
    expect(folderName()).toBe("app");
    // The folder just left is the one marked, so the reader keeps their place.
    expect(
      document
        .querySelector(`[data-fs-path="${ROOT}/src/app/views"]`)
        ?.getAttribute("aria-selected"),
    ).toBe("true");
    finger(back() as HTMLElement);
    await shows(["src/app", "src/lib", "src/main.ts"]);
    finger(back() as HTMLElement);
    await shows(["docs", "src", "README.md"]);
    expect(folderName()).toBe("proj");
    expect(back()).toBeNull();
  });

  // The new list lands under the finger: the back control where the first
  // row was, a folder or a file where the others were.
  it("ignores the second tap of a double tap, wherever it lands", async () => {
    vi.stubEnv("MODE", "mobile");
    const opened: string[] = [];
    render(
      <FileExplorer rootPath={ROOT} onOpenFile={(path) => opened.push(path)} />,
    );
    await shows(["docs", "src", "README.md"]);

    const inSrc = ["src/app", "src/lib", "src/main.ts"];
    tap("src");
    await waitFor(() => expect(listed()).toEqual(inSrc));
    // Control: the list is still inside its moment of moving.
    expect(document.querySelector("[data-moving]")).not.toBeNull();
    finger(back() as HTMLElement);
    tap("src/app");
    tap("src/main.ts");
    await shows(inSrc);
    expect(folderName()).toBe("src");
    expect(opened).toEqual([]);

    // Once it has settled, the same taps count.
    tap("src/main.ts");
    expect(opened).toEqual([`${ROOT}/src/main.ts`]);
    tap("src/app");
    await shows(["src/app/views", "src/app/App.tsx"]);
  });

  // A double tap's second tap lands where the first did. An activation
  // anywhere else — a screen reader's, which taps the item it has focused,
  // or a second finger — is not the stray half of one, and counts.
  it("a tap away from where the move began counts at once", async () => {
    vi.stubEnv("MODE", "mobile");
    render(<FileExplorer rootPath={ROOT} onOpenFile={() => {}} />);
    await shows(["docs", "src", "README.md"]);
    tap("src");
    await shows(["src/app", "src/lib", "src/main.ts"]);
    fireEvent.click(rowOf("src/app"), { detail: 1, clientX: 40, clientY: 60 });
    await waitFor(() =>
      expect(listed()).toEqual(["src/app/views", "src/app/App.tsx"]),
    );
    expect(document.querySelector("[data-moving]")).not.toBeNull();
    // Control: on the very spot, the second tap of a double tap is dropped.
    fireEvent.click(back() as HTMLElement, {
      detail: 2,
      clientX: 42,
      clientY: 61,
    });
    expect(listed()).toEqual(["src/app/views", "src/app/App.tsx"]);
    // Well away from it, the tap is the reader's own.
    fireEvent.click(back() as HTMLElement, {
      detail: 1,
      clientX: 40,
      clientY: 200,
    });
    await shows(["src/app", "src/lib", "src/main.ts"]);
  });

  // Going up leaves the back control where it was, so a second quick tap on
  // it is the reader going up again, not the stray half of a double tap.
  it("two quick taps on the back control go up two folders", async () => {
    vi.stubEnv("MODE", "mobile");
    render(<FileExplorer rootPath={ROOT} onOpenFile={() => {}} />);
    await shows(["docs", "src", "README.md"]);
    tap("src");
    await shows(["src/app", "src/lib", "src/main.ts"]);
    tap("src/app");
    await shows(["src/app/views", "src/app/App.tsx"]);
    tap("src/app/views");
    await shows(["src/app/views/Home.tsx"]);

    const at = { clientX: 40, clientY: 30 };
    fireEvent.click(back() as HTMLElement, { detail: 1, ...at });
    await waitFor(() =>
      expect(listed()).toEqual(["src/app/views", "src/app/App.tsx"]),
    );
    expect(document.querySelector("[data-moving]")).not.toBeNull();
    fireEvent.click(back() as HTMLElement, { detail: 2, ...at });
    await shows(["src/app", "src/lib", "src/main.ts"]);
    expect(folderName()).toBe("src");
  });

  // Back to the top folder takes the back control away, and a row moves
  // under the finger: there the second tap is still the stray one.
  it("a quick second tap after going up to the top opens nothing", async () => {
    vi.stubEnv("MODE", "mobile");
    render(<FileExplorer rootPath={ROOT} onOpenFile={() => {}} />);
    await shows(["docs", "src", "README.md"]);
    tap("src");
    await shows(["src/app", "src/lib", "src/main.ts"]);
    const at = { clientX: 40, clientY: 30 };
    fireEvent.click(back() as HTMLElement, { detail: 1, ...at });
    await waitFor(() => expect(listed()).toEqual(["docs", "src", "README.md"]));
    expect(document.querySelector("[data-moving]")).not.toBeNull();
    fireEvent.click(rowOf("docs"), { detail: 2, ...at });
    await shows(["docs", "src", "README.md"]);
    expect(folderName()).toBe("proj");
  });

  it("a key press on the back control counts at once", async () => {
    vi.stubEnv("MODE", "mobile");
    render(<FileExplorer rootPath={ROOT} onOpenFile={() => {}} />);
    await shows(["docs", "src", "README.md"]);
    tap("src");
    await shows(["src/app", "src/lib", "src/main.ts"]);
    tap("src/app");
    await waitFor(() =>
      expect(listed()).toEqual(["src/app/views", "src/app/App.tsx"]),
    );
    expect(document.querySelector("[data-moving]")).not.toBeNull();
    // Enter or Space on a focused button is a click with no count.
    fireEvent.click(back() as HTMLElement);
    await shows(["src/app", "src/lib", "src/main.ts"]);
  });

  it("opens a file as before, and a reopened drawer is in the same folder", async () => {
    vi.stubEnv("MODE", "mobile");
    const opened: string[] = [];
    const open = (path: string) => opened.push(path);
    const first = render(<FileExplorer rootPath={ROOT} onOpenFile={open} />);
    await shows(["docs", "src", "README.md"]);
    tap("src");
    await shows(["src/app", "src/lib", "src/main.ts"]);
    tap("src/app");
    await shows(["src/app/views", "src/app/App.tsx"]);

    tap("src/app/App.tsx");
    expect(opened).toEqual([`${ROOT}/src/app/App.tsx`]);
    // A tap on a file moves nowhere.
    expect(listed()).toEqual(["src/app/views", "src/app/App.tsx"]);

    // Opening a file shuts the drawer, which unmounts the list.
    first.unmount();
    render(<FileExplorer rootPath={ROOT} onOpenFile={open} />);
    await shows(["src/app/views", "src/app/App.tsx"]);
    expect(folderName()).toBe("app");
  });

  // A folder removed while the reader is inside it: Refresh lands them in the
  // nearest folder that is still there, and never shows the read's own error.
  it("Refresh in a folder that was deleted moves up to the folder still there", async () => {
    vi.stubEnv("MODE", "mobile");
    const disk = DISK.folders;
    const keep = {
      src: disk["/proj/src"],
      app: disk["/proj/src/app"],
      views: disk["/proj/src/app/views"],
    };
    try {
      render(<FileExplorer rootPath={ROOT} onOpenFile={() => {}} />);
      await shows(["docs", "src", "README.md"]);
      tap("src");
      await shows(["src/app", "src/lib", "src/main.ts"]);
      tap("src/app");
      await shows(["src/app/views", "src/app/App.tsx"]);
      tap("src/app/views");
      await shows(["src/app/views/Home.tsx"]);

      // Two levels go at once, as `rm -r src/app` takes them.
      disk["/proj/src"] = keep.src.filter((e) => e.name !== "app");
      delete disk["/proj/src/app"];
      delete disk["/proj/src/app/views"];
      fireEvent.click(screen.getByRole("button", { name: "Refresh" }));

      await shows(["src/lib", "src/main.ts"]);
      expect(folderName()).toBe("src");
      expect(back()?.textContent).toBe("Back to proj");
      expect(screen.queryByRole("alert")).toBeNull();
      expect(screen.queryByText(MISSING_FOLDER, { exact: false })).toBeNull();
    } finally {
      disk["/proj/src"] = keep.src;
      disk["/proj/src/app"] = keep.app;
      disk["/proj/src/app/views"] = keep.views;
    }
  });

  it("Refresh in a folder that is still there reads it again in place", async () => {
    vi.stubEnv("MODE", "mobile");
    const keep = DISK.folders["/proj/src/app"];
    try {
      render(<FileExplorer rootPath={ROOT} onOpenFile={() => {}} />);
      await shows(["docs", "src", "README.md"]);
      tap("src");
      await shows(["src/app", "src/lib", "src/main.ts"]);
      tap("src/app");
      await shows(["src/app/views", "src/app/App.tsx"]);
      DISK.folders["/proj/src/app"] = [...keep, file("new.ts")];
      fireEvent.click(screen.getByRole("button", { name: "Refresh" }));
      await shows(["src/app/views", "src/app/App.tsx", "src/app/new.ts"]);
      expect(folderName()).toBe("app");
    } finally {
      DISK.folders["/proj/src/app"] = keep;
    }
  });

  // A drop on the list's empty space lands in the folder on screen, as a
  // move by drag does, never in the top folder the reader left.
  it("files dropped on the list go into the folder on screen", async () => {
    vi.stubEnv("MODE", "mobile");
    DISK.copies.length = 0;
    render(<FileExplorer rootPath={ROOT} onOpenFile={() => {}} />);
    await shows(["docs", "src", "README.md"]);
    tap("src");
    await shows(["src/app", "src/lib", "src/main.ts"]);

    // jsdom lays nothing out, so the point the drop lands on is answered.
    const list = screen.getByRole("tree");
    const at = document.elementFromPoint;
    document.elementFromPoint = () => list;
    try {
      await dropOnWindow(["/Users/me/photo.png"], { x: 10, y: 400 });
      await waitFor(() =>
        expect(DISK.copies).toEqual([
          { sources: ["/Users/me/photo.png"], destDir: `${ROOT}/src` },
        ]),
      );
    } finally {
      document.elementFromPoint = at;
    }
  });

  // jsdom lays nothing out, so this reads the size the box asks for; the
  // measured size is the real-app and simulator pass's to see.
  it("the search box and its clear control ask for the touch size", async () => {
    vi.stubEnv("MODE", "mobile");
    render(<FileExplorer rootPath={ROOT} onOpenFile={() => {}} />);
    await shows(["docs", "src", "README.md"]);
    fireEvent.click(screen.getByRole("button", { name: "Search files" }));
    const box = screen.getByPlaceholderText("Search files…");
    const classes = (el: Element) => el.className.split(/\s+/);
    expect(classes(box)).toContain("h-(--touch-target)");
    expect(classes(box)).not.toContain("h-7");
    fireEvent.change(box, { target: { value: "gu" } });
    const clear = screen.getByRole("button", { name: "Clear search" });
    expect(classes(clear)).toContain("size-(--touch-target)");
  });

  // The search matches case, and iOS capitalises the first letter of a box
  // that does not say otherwise: "rather" typed on the phone arrived as
  // "Rather" and found nothing.
  it("the search box takes a file name as typed: no capital, no correction", async () => {
    vi.stubEnv("MODE", "mobile");
    render(<FileExplorer rootPath={ROOT} onOpenFile={() => {}} />);
    await shows(["docs", "src", "README.md"]);
    fireEvent.click(screen.getByRole("button", { name: "Search files" }));
    const box = screen.getByPlaceholderText("Search files…");
    expect([
      box.getAttribute("autocapitalize"),
      box.getAttribute("autocorrect"),
      box.getAttribute("spellcheck"),
    ]).toEqual(["off", "off", "false"]);
  });

  it("the desktop's search box keeps its compact size", async () => {
    render(<FileExplorer rootPath={ROOT} onOpenFile={() => {}} />);
    await shows(["docs", "src", "README.md"]);
    fireEvent.click(screen.getByRole("button", { name: "Search files" }));
    const box = screen.getByPlaceholderText("Search files…");
    expect(box.className.split(/\s+/)).toContain("h-7");
    expect(box.className).not.toContain("touch-target");
  });

  // iOS takes a `title` as the element's name, so a header carrying the full
  // path was read out as the path.
  it("names the folder on screen by its name, never its full path", async () => {
    vi.stubEnv("MODE", "mobile");
    render(<FileExplorer rootPath={ROOT} onOpenFile={() => {}} />);
    await shows(["docs", "src", "README.md"]);
    tap("src");
    await shows(["src/app", "src/lib", "src/main.ts"]);
    const header = screen.getByTestId("explorer-folder-name");
    expect(header.hasAttribute("title")).toBe(false);
    expect(header.textContent).toBe("src");
  });

  it("one letter in the search box asks for another, not 'No matches'", async () => {
    vi.stubEnv("MODE", "mobile");
    render(<FileExplorer rootPath={ROOT} onOpenFile={() => {}} />);
    await shows(["docs", "src", "README.md"]);
    fireEvent.click(screen.getByRole("button", { name: "Search files" }));
    fireEvent.change(screen.getByPlaceholderText("Search files…"), {
      target: { value: "a" },
    });
    expect(screen.getByText("Type 2 or more letters to search.")).toBeTruthy();
    expect(screen.queryByText("No matches")).toBeNull();
  });

  it("says so when a folder has nothing in it, and Left goes back out", async () => {
    vi.stubEnv("MODE", "mobile");
    render(<FileExplorer rootPath={ROOT} onOpenFile={() => {}} />);
    await shows(["docs", "src", "README.md"]);
    tap("src");
    await shows(["src/app", "src/lib", "src/main.ts"]);
    tap("src/lib");
    await waitFor(() =>
      expect(screen.getByText("No files to show")).toBeTruthy(),
    );
    expect(screen.queryAllByRole("treeitem")).toEqual([]);

    fireEvent.keyDown(screen.getByRole("tree"), { key: "ArrowLeft" });
    await shows(["src/app", "src/lib", "src/main.ts"]);
  });
});

describe("the desktop's file tree is unchanged", () => {
  it("a folder opens beneath itself and its neighbours stay", async () => {
    render(<FileExplorer rootPath={ROOT} onOpenFile={() => {}} />);
    await shows(["docs", "src", "README.md"]);

    tap("src");
    await shows([
      "docs",
      "src",
      "src/app",
      "src/lib",
      "src/main.ts",
      "README.md",
    ]);
    const row = (path: string) =>
      document.querySelector(`[data-fs-path="${ROOT}/${path}"]`);
    expect(row("src")?.getAttribute("aria-expanded")).toBe("true");
    expect(row("src")?.getAttribute("aria-level")).toBe("1");
    expect(row("src/app")?.getAttribute("aria-level")).toBe("2");
    expect(row("docs")?.getAttribute("aria-expanded")).toBe("false");
    expect(row("src")?.className).toContain("h-6");
    expect(back()).toBeNull();
    expect(folderName()).toBe("proj");
    // A pointer hovers for the full path.
    expect(
      screen.getByTestId("explorer-folder-name").getAttribute("title"),
    ).toBe(ROOT);
    expect(screen.getByRole("tree", { name: "File explorer" })).toBeTruthy();

    // A second click folds it again, in place.
    tap("src");
    await shows(["docs", "src", "README.md"]);
  });
});
