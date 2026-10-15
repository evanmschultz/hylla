// @vitest-environment jsdom

import { setLinkRemoved } from "@/lib/remote/linkStatus";
import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { act, cleanup, render, screen, waitFor } from "@testing-library/react";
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

/**
 * The real explorer and its real tree hook over a folder answered at the
 * Tauri boundary with Tauri's own mock, in the commands' wire shapes.
 */

const dir = (name: string): FakeEntry => ({ name, kind: "dir" });
const file = (name: string): FakeEntry => ({ name, kind: "file" });

const DISK = new FakeDisk(
  { "/proj": [dir("src"), file("README.md")], "/proj/src": [] },
  (path) => path.replace(/^\/case\d+/, ""),
);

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

afterEach(() => {
  cleanup();
  clearMocks();
  setLinkRemoved(false);
});

const rowCount = () => screen.queryAllByRole("treeitem").length;

/**
 * The ruling: on a phone the computer removed, the Files panel says it is
 * off, as Terminals and Source control do, and only the band says why. An
 * empty folder, "no current directory" or an error would give a wrong reason
 * for a read that never reached the computer.
 */
describe("files on a phone the computer removed", () => {
  it("says only that files are off, over a folder it was showing", async () => {
    render(<FileExplorer rootPath={ROOT} onOpenFile={() => {}} />);
    // Control: before the removal the folder is listed.
    await waitFor(() => expect(rowCount()).toBe(2));

    act(() => setLinkRemoved(true));
    const off = screen.getByTestId("explorer-off");
    expect({
      said: off.textContent,
      role: off.getAttribute("role"),
      rows: rowCount(),
      tree: screen.queryByRole("tree"),
      tools: screen.queryByRole("button", {
        name: /new file|new folder|refresh/i,
      }),
      cause: /removed|pair again/i.test(document.body.textContent ?? ""),
    }).toEqual({
      said: "Files are off.",
      role: "status",
      rows: 0,
      tree: null,
      tools: null,
      cause: false,
    });

    // The mark lifted, the same panel lists the folder again.
    act(() => setLinkRemoved(false));
    expect(screen.queryByTestId("explorer-off")).toBeNull();
    await waitFor(() => expect(rowCount()).toBe(2));
  });

  it("says files are off, not that there is no current directory", () => {
    render(<FileExplorer rootPath={null} onOpenFile={() => {}} />);
    // Control: with no root and no removal, the panel names the missing folder.
    const before = screen.queryByText("No current directory") !== null;

    act(() => setLinkRemoved(true));
    expect({
      before,
      off: screen.queryByTestId("explorer-off")?.textContent ?? null,
      noDir: screen.queryByText("No current directory"),
    }).toEqual({ before: true, off: "Files are off.", noDir: null });
  });
});
