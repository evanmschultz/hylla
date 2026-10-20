// @vitest-environment jsdom

import { goBack, nextBackOrder, pushBack } from "@/lib/back";
import { usePreferencesStore } from "@/modules/settings/preferences";
import { roleOf } from "@/styles/textRole.test-support";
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
/** The path line's way up, nearest folder first, by each control's name. */
const ups = () =>
  [
    ...(screen
      .queryByRole("navigation", { name: "Folders above" })
      ?.querySelectorAll("button") ?? []),
  ].map((b) => b.getAttribute("aria-label"));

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
    // Back is a chevron and the folder it goes to: no words around it.
    expect(back()?.getAttribute("aria-label")).toBe("Up to proj");
    expect(back()?.textContent).toBe("proj");
    expect(back()?.querySelector("svg")).not.toBeNull();
    expect(screen.queryByText(/Back to/)).toBeNull();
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
    expect(ups()).toEqual(["Up to src", "Up to proj"]);
    tap("src/app/views");
    await shows(["src/app/views/Home.tsx"]);
    expect(folderName()).toBe("views");
    // Short: the two nearest folders, and the rest behind one control.
    expect(ups()).toEqual(["Up to app", "Up to src", "More folders above"]);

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
      expect(ups()).toEqual(["Up to proj"]);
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

  it("says so when a folder has nothing in it, and Left goes back out", async () => {
    vi.stubEnv("MODE", "mobile");
    render(<FileExplorer rootPath={ROOT} onOpenFile={() => {}} />);
    await shows(["docs", "src", "README.md"]);
    tap("src");
    await shows(["src/app", "src/lib", "src/main.ts"]);
    tap("src/lib");
    await waitFor(() => expect(screen.getByText("Empty folder")).toBeTruthy());
    expect(screen.queryAllByRole("treeitem")).toEqual([]);

    fireEvent.keyDown(screen.getByRole("tree"), { key: "ArrowLeft" });
    await shows(["src/app", "src/lib", "src/main.ts"]);
  });
});

describe("the phone's path line goes up on purpose", () => {
  it("a folder further up is one tap, and the reader lands beside where they were", async () => {
    vi.stubEnv("MODE", "mobile");
    render(<FileExplorer rootPath={ROOT} onOpenFile={() => {}} />);
    await shows(["docs", "src", "README.md"]);
    tap("src");
    await shows(["src/app", "src/lib", "src/main.ts"]);
    tap("src/app");
    await shows(["src/app/views", "src/app/App.tsx"]);
    tap("src/app/views");
    await shows(["src/app/views/Home.tsx"]);

    finger(screen.getByRole("button", { name: "Up to src" }));
    await shows(["src/app", "src/lib", "src/main.ts"]);
    expect(folderName()).toBe("src");
    // The folder on the way down is the one marked.
    expect(rowOf("src/app").getAttribute("aria-selected")).toBe("true");
  });

  it("the folders past the two nearest are in a menu, nearest first", async () => {
    vi.stubEnv("MODE", "mobile");
    render(<FileExplorer rootPath={ROOT} onOpenFile={() => {}} />);
    await shows(["docs", "src", "README.md"]);
    tap("src");
    await shows(["src/app", "src/lib", "src/main.ts"]);
    tap("src/app");
    await shows(["src/app/views", "src/app/App.tsx"]);
    tap("src/app/views");
    await shows(["src/app/views/Home.tsx"]);

    const more = screen.getByRole("button", { name: "More folders above" });
    fireEvent.keyDown(more, { key: "Enter" });
    const item = await screen.findByRole("menuitem", { name: "proj" });
    fireEvent.click(item);
    await shows(["docs", "src", "README.md"]);
    expect(folderName()).toBe("proj");
    expect(ups()).toEqual([]);
  });

  // The left-edge swipe is back (`lib/back`): inside a folder it goes up one,
  // and at the top the explorer holds no step, so back reaches the drawer.
  it("back goes up one folder, and at the top is left to what holds the list", async () => {
    vi.stubEnv("MODE", "mobile");
    render(<FileExplorer rootPath={ROOT} onOpenFile={() => {}} />);
    await shows(["docs", "src", "README.md"]);
    tap("src");
    await shows(["src/app", "src/lib", "src/main.ts"]);
    tap("src/app");
    await shows(["src/app/views", "src/app/App.tsx"]);

    act(() => {
      expect(goBack()).toBe(true);
    });
    await shows(["src/app", "src/lib", "src/main.ts"]);
    act(() => {
      expect(goBack()).toBe(true);
    });
    await shows(["docs", "src", "README.md"]);
    // Control: at the top the list has nowhere to go, and says so by taking
    // no step, so the drawer that holds it closes instead.
    act(() => {
      expect(goBack()).toBe(false);
    });
    expect(folderName()).toBe("proj");
  });

  it("back is drawn over by the drawer only when the list is at its top", async () => {
    vi.stubEnv("MODE", "mobile");
    const closed: string[] = [];
    // The drawer registered first, as it is drawn before the list moves.
    const release = pushBack(nextBackOrder(), () => closed.push("drawer"));
    try {
      render(<FileExplorer rootPath={ROOT} onOpenFile={() => {}} />);
      await shows(["docs", "src", "README.md"]);
      tap("src");
      await shows(["src/app", "src/lib", "src/main.ts"]);
      act(() => {
        goBack();
      });
      await shows(["docs", "src", "README.md"]);
      expect(closed).toEqual([]);
      act(() => {
        goBack();
      });
      expect(closed).toEqual(["drawer"]);
    } finally {
      release();
    }
  });

  it("the desktop's tree takes no back step", async () => {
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
    expect(goBack()).toBe(false);
  });
});

describe("the phone's file search", () => {
  afterEach(() => {
    DISK.searches.length = 0;
    usePreferencesStore.setState({ explorerSearchMatch: "fuzzy" });
  });

  /** Opens search inside src and types `text`. */
  async function searchInSrc(text: string): Promise<void> {
    render(<FileExplorer rootPath={ROOT} onOpenFile={() => {}} />);
    await shows(["docs", "src", "README.md"]);
    tap("src");
    await shows(["src/app", "src/lib", "src/main.ts"]);
    fireEvent.click(screen.getByRole("button", { name: "Search files" }));
    fireEvent.change(screen.getByRole("textbox", { name: "Search files" }), {
      target: { value: text },
    });
  }

  /** The search the list asked for last. */
  const lastSearch = () => DISK.searches[DISK.searches.length - 1];

  const hitNames = () =>
    [...document.querySelectorAll("[data-search-hit]")].map(
      (el) => el.getAttribute("data-search-hit") ?? "",
    );

  it("filters from the first letter, in the folder the reader is in", async () => {
    vi.stubEnv("MODE", "mobile");
    await searchInSrc("m");
    await waitFor(() =>
      expect(DISK.searches).toEqual([{ root: `${ROOT}/src`, query: "m" }]),
    );
    // A hit's path is from where the search began.
    await waitFor(() => expect(hitNames()).toContain("main.ts"));
    expect(screen.queryByText(/or more letters/)).toBeNull();
    // Nothing from outside the folder: README.md is a level up.
    expect(hitNames().some((p) => p.endsWith("README.md"))).toBe(false);
  });

  it("widens to the whole project only when asked", async () => {
    vi.stubEnv("MODE", "mobile");
    await searchInSrc("re");
    await waitFor(() => expect(lastSearch()?.root).toBe(`${ROOT}/src`));
    const scope = screen.getByRole("radiogroup", { name: "Search in" });
    const here = within(scope).getByRole("radio", { name: "src" });
    const everywhere = within(scope).getByRole("radio", { name: "Everywhere" });
    expect(
      [here, everywhere].map((r) => r.getAttribute("aria-checked")),
    ).toEqual(["true", "false"]);
    fireEvent.click(everywhere);
    expect(everywhere.getAttribute("aria-checked")).toBe("true");
    await waitFor(() => expect(lastSearch()?.root).toBe(ROOT));
    await waitFor(() => expect(hitNames()).toContain("README.md"));
    fireEvent.click(here);
    await waitFor(() => expect(lastSearch()?.root).toBe(`${ROOT}/src`));
  });

  it("a folder found by search opens in the list", async () => {
    vi.stubEnv("MODE", "mobile");
    await searchInSrc("view");
    await waitFor(() => expect(hitNames()).toContain("app/views"));
    finger(document.querySelector('[data-search-hit="app/views"]') as Element);
    await shows(["src/app/views/Home.tsx"]);
    expect(folderName()).toBe("views");
    expect(ups()).toEqual(["Up to app", "Up to src", "More folders above"]);
  });

  it("is fuzzy by default: letters in order, with gaps", async () => {
    vi.stubEnv("MODE", "mobile");
    await searchInSrc("mt");
    await waitFor(() =>
      expect(lastSearch()).toEqual({ root: `${ROOT}/src`, query: "mt" }),
    );
    // An m, then later a t: in main.ts, and across Home.tsx.
    await waitFor(() =>
      expect(hitNames()).toEqual(["app/views/Home.tsx", "main.ts"]),
    );
  });

  it("the setting asks for the letters side by side", async () => {
    vi.stubEnv("MODE", "mobile");
    usePreferencesStore.setState({ explorerSearchMatch: "consecutive" });
    await searchInSrc("mt");
    await waitFor(() =>
      expect(lastSearch()).toEqual({
        root: `${ROOT}/src`,
        query: "'mt",
      }),
    );
    // "m" and "t" are never side by side in main.ts.
    await waitFor(() => expect(screen.getByText("No matches")).toBeTruthy());
    expect(hitNames()).toEqual([]);
  });

  /** Picks one way in the filter-and-sort menu. */
  async function pick(name: string): Promise<void> {
    const button = screen.getByTestId("explorer-search-filter");
    fireEvent.keyDown(button, { key: "Enter" });
    fireEvent.click(await screen.findByRole("menuitemradio", { name }));
    await waitFor(() => expect(screen.queryByRole("menu")).toBeNull());
  }

  it("shows only folders, or only files, when asked", async () => {
    vi.stubEnv("MODE", "mobile");
    await searchInSrc("a");
    await waitFor(() => expect(hitNames()).toContain("main.ts"));
    await pick("Folders");
    await waitFor(() =>
      expect(hitNames().every((n) => !n.includes("."))).toBe(true),
    );
    expect(hitNames()).toContain("app");
    // The button says the list is not the usual one.
    expect(
      screen.getByTestId("explorer-search-filter").getAttribute("aria-label"),
    ).toBe("Filter and sort, changed");
    await pick("Files");
    await waitFor(() =>
      expect(hitNames().every((n) => n.includes("."))).toBe(true),
    );
  });

  it("sorts by name when asked, and by best match by default", async () => {
    vi.stubEnv("MODE", "mobile");
    await searchInSrc("a");
    await waitFor(() => expect(hitNames().length).toBeGreaterThan(2));
    const asSent = hitNames();
    await pick("A–Z");
    const byName = [...asSent].sort((a, b) => {
      const name = (p: string) => p.slice(p.lastIndexOf("/") + 1);
      return name(a).localeCompare(name(b), undefined, {
        sensitivity: "base",
      });
    });
    await waitFor(() => expect(hitNames()).toEqual(byName));
    await pick("Best match");
    await waitFor(() => expect(hitNames()).toEqual(asSent));
  });
});

describe("filesystem changes after an empty listing has finished", () => {
  it("shows a child from a late fs:changed event without refresh or a root change", async () => {
    const disk = new FakeDisk({ [ROOT]: [] });
    const reads: string[] = [];
    mockIPC(
      (cmd, args) => {
        if (cmd === "fs_read_dir") {
          reads.push((args as { path: string }).path);
        }
        const answer = disk.handle(cmd, args);
        if (answer === undefined) throw new Error(`unexpected command ${cmd}`);
        return answer;
      },
      { shouldMockEvents: true },
    );
    render(<FileExplorer rootPath={ROOT} drill onOpenFile={() => {}} />);

    // This status is rendered only after the real tree publishes a loaded list.
    expect((await screen.findByTestId("explorer-empty")).textContent).toBe(
      "Empty folder",
    );
    expect(screen.queryByText("Loading…")).toBeNull();
    expect(reads).toEqual([ROOT]);

    vi.useFakeTimers();
    try {
      disk.folders[ROOT] = [file("late-child.txt")];
      await act(async () => {
        await vi.advanceTimersByTimeAsync(2100);
      });
      expect(screen.getByTestId("explorer-empty")).toBeTruthy();
      expect(reads).toEqual([ROOT]);

      // Native broadcasts this event with { paths }; an unrelated path must
      // not refresh this folder, even when its external disk listing changed.
      await act(async () => {
        await emit("fs:changed", { paths: ["/unrelated/late-child.txt"] });
      });
      expect(screen.getByTestId("explorer-empty")).toBeTruthy();
      expect(reads).toEqual([ROOT]);

      await act(async () => {
        await emit("fs:changed", { paths: [`${ROOT}/late-child.txt`] });
      });
      expect(reads).toEqual([ROOT, ROOT]);
      expect(listed()).toEqual(["late-child.txt"]);
      expect(screen.queryByTestId("explorer-empty")).toBeNull();
      expect(folderName()).toBe("proj");
      expect(screen.queryByRole("alert")).toBeNull();
    } finally {
      vi.useRealTimers();
    }
  });
});

describe("filesystem-watch failures stay visible outside active search", () => {
  const failure = "The filesystem watch stopped while leaving app";

  async function leaveAppWithWatchFailure() {
    let rejectRelease: (() => void) | undefined;
    let failRelease = false;
    mockIPC(
      (cmd, args) => {
        const answer = DISK.handle(cmd, args);
        if (cmd === "fs_watch_remove" && failRelease) {
          failRelease = false;
          const response = answer as {
            outcomes: { status: string; message: string | null }[];
          };
          return new Promise((resolve) => {
            rejectRelease = () =>
              resolve({
                outcomes: response.outcomes.map((outcome) => ({
                  ...outcome,
                  status: "terminal",
                  message: failure,
                })),
              });
          });
        }
        if (answer === undefined) throw new Error(`unexpected command ${cmd}`);
        return answer;
      },
      { shouldMockEvents: true },
    );
    render(<FileExplorer rootPath={ROOT} drill onOpenFile={() => {}} />);
    await shows(["docs", "src", "README.md"]);
    tap("src");
    await shows(["src/app", "src/lib", "src/main.ts"]);
    tap("src/app");
    await shows(["src/app/views", "src/app/App.tsx"]);
    expect(screen.queryByRole("alert")).toBeNull();

    failRelease = true;
    fireEvent.click(screen.getByRole("button", { name: "Up to src" }));
    await shows(["src/app", "src/lib", "src/main.ts"]);
    await waitFor(() => expect(rejectRelease).toBeTypeOf("function"));
    return async () => {
      await act(async () => rejectRelease?.());
    };
  }

  function expectWatchAlert() {
    const alert = screen.getByRole("alert");
    expect(alert.textContent).toBe(failure);
    expect(alert.closest('[role="tree"]')).toBeNull();
    expect(screen.getAllByRole("alert")).toHaveLength(1);
    expect(folderName()).toBe("src");
  }

  it("shows a root watch failure while the reader is inside a loaded child", async () => {
    const fail = await leaveAppWithWatchFailure();
    await fail();
    await waitFor(expectWatchAlert);
  });

  it("restores a watch failure after clearing or closing active search, including an open empty search", async () => {
    const fail = await leaveAppWithWatchFailure();
    const toggle = screen.getByRole("button", { name: "Search files" });
    fireEvent.click(toggle);
    const box = screen.getByRole("textbox", { name: "Search files" });
    fireEvent.change(box, { target: { value: "main" } });
    await waitFor(() =>
      expect(
        document.querySelector('[data-search-hit="main.ts"]'),
      ).not.toBeNull(),
    );
    expect(screen.queryByRole("tree")).toBeNull();
    await fail();
    expect(screen.queryByRole("alert")).toBeNull();

    fireEvent.click(screen.getByRole("button", { name: "Clear search" }));
    await waitFor(expectWatchAlert);
    expect(screen.getByRole("textbox", { name: "Search files" })).toBe(box);
    expect((box as HTMLInputElement).value).toBe("");
    expect(screen.getByRole("tree", { name: "Files in src" })).toBeTruthy();

    fireEvent.change(box, { target: { value: "main" } });
    await waitFor(() => expect(screen.queryByRole("alert")).toBeNull());
    expect(screen.queryByRole("tree")).toBeNull();
    fireEvent.click(toggle);
    await waitFor(expectWatchAlert);
    expect(screen.queryByRole("textbox", { name: "Search files" })).toBeNull();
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
    // The bar naming the panel is a panel title, as every panel's is.
    const title = screen.getByTestId("explorer-folder-name");
    expect([roleOf(title), title.hasAttribute("data-panel-title")]).toEqual([
      "panel",
      true,
    ]);
    // Cut to the sidebar with an ellipsis, the full path shown on hover or
    // focus (`clipped-text.test.tsx`).
    expect(title.querySelector(".truncate")?.textContent).toBe("proj");
    expect(screen.getByRole("tree", { name: "File explorer" })).toBeTruthy();

    // A second click folds it again, in place.
    tap("src");
    await shows(["docs", "src", "README.md"]);
  });
});
