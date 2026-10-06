// @vitest-environment jsdom

import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { cleanup, fireEvent, render, waitFor } from "@testing-library/react";
import { afterEach, beforeAll, beforeEach, expect, it, vi } from "vitest";
import { FakeDisk } from "./fsBoundary.test-support";

/**
 * A listing never follows a link, so the desktop names one only as a link.
 * The person's own click is what learns where it leads: a folder opens in
 * place, a file opens in the editor. The real explorer and tree hook, over
 * the file commands answered at the Tauri boundary in their wire shapes.
 */

const DISK = new FakeDisk({
  "/proj": [
    { name: "src", kind: "dir" },
    { name: "to-src", kind: "symlink", to: "dir" },
    { name: "to-readme", kind: "symlink", to: "file" },
    { name: "README.md", kind: "file" },
  ],
  "/proj/src": [{ name: "main.ts", kind: "file" }],
  "/proj/to-src": [{ name: "main.ts", kind: "file" }],
});

/** Every command the explorer sent, in order. */
let sent: string[] = [];

beforeEach(() => {
  sent = [];
  mockWindows("main");
  mockIPC(
    (cmd, args) => {
      sent.push(cmd);
      const answer = DISK.handle(cmd, args);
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

afterEach(() => {
  cleanup();
  clearMocks();
});

const row = (path: string) =>
  document.querySelector<HTMLElement>(`[data-fs-path="${path}"]`);

async function listed(): Promise<void> {
  await waitFor(() => expect(row("/proj/to-src")).not.toBeNull());
}

it("names a link as a link and asks nothing of where it leads", async () => {
  render(<FileExplorer rootPath="/proj" onOpenFile={() => {}} />);
  await listed();
  for (const name of ["to-src", "to-readme"]) {
    const link = row(`/proj/${name}`);
    expect(link?.getAttribute("aria-label")).toBe(`${name}, link`);
    expect(link?.hasAttribute("aria-expanded")).toBe(false);
    expect(
      link?.querySelector('[data-testid="explorer-link-mark"]'),
    ).not.toBeNull();
  }
  // The control: a folder and a file carry no link mark.
  for (const path of ["/proj/src", "/proj/README.md"]) {
    expect(
      row(path)?.querySelector('[data-testid="explorer-link-mark"]'),
    ).toBeNull();
  }
  expect(sent).not.toContain("fs_stat");
});

it("a click on a link to a folder opens it in place", async () => {
  const onOpenFile = vi.fn();
  render(<FileExplorer rootPath="/proj" onOpenFile={onOpenFile} />);
  await listed();
  fireEvent.click(row("/proj/to-src") as HTMLElement);
  await waitFor(() => expect(row("/proj/to-src/main.ts")).not.toBeNull());
  expect(row("/proj/to-src")?.getAttribute("aria-expanded")).toBe("true");
  expect(sent.filter((c) => c === "fs_stat")).toHaveLength(1);
  expect(onOpenFile).not.toHaveBeenCalled();
  // A second click folds it, as any folder.
  fireEvent.click(row("/proj/to-src") as HTMLElement);
  await waitFor(() => expect(row("/proj/to-src/main.ts")).toBeNull());
});

it("a folder opened again shows what changed in it while it was folded", async () => {
  render(<FileExplorer rootPath="/proj" onOpenFile={() => {}} />);
  await listed();
  fireEvent.click(row("/proj/to-src") as HTMLElement);
  await waitFor(() => expect(row("/proj/to-src/main.ts")).not.toBeNull());
  fireEvent.click(row("/proj/to-src") as HTMLElement);
  await waitFor(() => expect(row("/proj/to-src/main.ts")).toBeNull());
  // Folded, nothing watches it: only a fresh read can learn of this.
  const folder = DISK.folders["/proj/to-src"];
  folder.push({ name: "added.ts", kind: "file" });
  try {
    fireEvent.click(row("/proj/to-src") as HTMLElement);
    await waitFor(() => expect(row("/proj/to-src/added.ts")).not.toBeNull());
  } finally {
    folder.pop();
  }
  // Folded again: the tree remembers what was open for the next case's mount.
  fireEvent.click(row("/proj/to-src") as HTMLElement);
  await waitFor(() => expect(row("/proj/to-src/main.ts")).toBeNull());
});

/** Arrows down the tree, as the keyboard does, until `path` is selected. */
function arrowTo(path: string): HTMLElement {
  const tree = document.querySelector<HTMLElement>('[role="tree"]');
  if (!tree) throw new Error("no tree");
  for (let i = 0; i < 10; i++) {
    const at = tree.getAttribute("aria-activedescendant");
    if (at && document.getElementById(at) === row(path)) return tree;
    fireEvent.keyDown(tree, { key: "ArrowDown" });
  }
  throw new Error(`the arrows never reached ${path}`);
}

it("Enter opens a link as a click does: a folder in place, a file in the editor", async () => {
  const onOpenFile = vi.fn();
  render(<FileExplorer rootPath="/proj" onOpenFile={onOpenFile} />);
  await listed();
  fireEvent.keyDown(arrowTo("/proj/to-src"), { key: "Enter" });
  await waitFor(() => expect(row("/proj/to-src/main.ts")).not.toBeNull());
  expect(row("/proj/to-src")?.getAttribute("aria-expanded")).toBe("true");
  fireEvent.keyDown(arrowTo("/proj/to-readme"), { key: "Enter" });
  await waitFor(() =>
    expect(onOpenFile).toHaveBeenCalledWith("/proj/to-readme"),
  );
  expect(onOpenFile).toHaveBeenCalledTimes(1);
  fireEvent.click(row("/proj/to-src") as HTMLElement);
  await waitFor(() => expect(row("/proj/to-src/main.ts")).toBeNull());
});

it("a link that leads nowhere opens in the editor, which says why", async () => {
  // `fs_stat` follows the link, so one to nothing is refused as missing.
  mockIPC(
    (cmd, args) => {
      if (cmd === "fs_stat") throw "No such file or directory (os error 2)";
      return DISK.handle(cmd, args);
    },
    { shouldMockEvents: true },
  );
  const onOpenFile = vi.fn();
  render(<FileExplorer rootPath="/proj" onOpenFile={onOpenFile} />);
  await listed();
  fireEvent.click(row("/proj/to-src") as HTMLElement);
  await waitFor(() => expect(onOpenFile).toHaveBeenCalledWith("/proj/to-src"));
  expect(row("/proj/to-src")?.hasAttribute("aria-expanded")).toBe(false);
});

it("a click on a link to a file opens it in the editor", async () => {
  const onOpenFile = vi.fn();
  render(<FileExplorer rootPath="/proj" onOpenFile={onOpenFile} />);
  await listed();
  fireEvent.click(row("/proj/to-readme") as HTMLElement);
  await waitFor(() =>
    expect(onOpenFile).toHaveBeenCalledWith("/proj/to-readme"),
  );
  expect(row("/proj/to-readme")?.hasAttribute("aria-expanded")).toBe(false);
});
