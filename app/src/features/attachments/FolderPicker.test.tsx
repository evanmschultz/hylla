// @vitest-environment jsdom

import type { AttachmentPlace, HyllaClient } from "@/lib/hylla";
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

/**
 * The attachments folder browser, in the app: the real picker over the real
 * explorer, with the desktop's file commands answered at the Tauri boundary.
 * It opens at the project's attachments folder and never shows the project's
 * own files, so the worktree's root is not on offer.
 */

const dir = (name: string): FakeEntry => ({ name, kind: "dir" });

let renames = 0;

function disk(withAttachments: boolean): FakeDisk {
  return new FakeDisk(
    {
      "/proj": [dir(".git"), dir(".hylla"), dir("src")],
      "/proj/.hylla": withAttachments ? [dir("attachments")] : [],
      ...(withAttachments
        ? { "/proj/.hylla/attachments": [dir("screens")] }
        : {}),
      "/proj/src": [],
    },
    (path) => path.replace(/^\/case\d+/, ""),
  );
}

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

import FolderPicker from "./FolderPicker";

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
});

afterEach(() => {
  cleanup();
  clearMocks();
});

function place(): AttachmentPlace {
  return {
    project: PROJECT,
    in_repo: true,
    folder: null,
    chosen: true,
    choose_in: `${PROJECT}/.hylla/attachments`,
  };
}

function open(choose: HyllaClient["attachmentPlaceChoose"]) {
  const client = { attachmentPlaceChoose: choose } as unknown as HyllaClient;
  render(
    <FolderPicker
      client={client}
      project={PROJECT}
      current={place()}
      onChosen={() => {}}
      onCancel={() => {}}
    />,
  );
}

describe("the attachments folder browser", () => {
  it("opens at the project's attachments folder, shows nothing above it, and chooses it", async () => {
    answerFrom(disk(true));
    const choose = vi.fn(async () => place());
    open(choose);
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
      expect(choose).toHaveBeenCalledWith(
        PROJECT,
        `${PROJECT}/.hylla/attachments`,
      ),
    );
    expect(renames).toBe(0);
  });

  it("before the folder exists, says it will be made and chooses it", async () => {
    answerFrom(disk(false));
    const choose = vi.fn(async () => place());
    open(choose);
    expect(
      await screen.findByText(
        "Hylla makes this folder when it saves the first file.",
      ),
    ).toBeTruthy();
    expect(screen.queryByRole("tree")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Use this folder" }));
    await waitFor(() =>
      expect(choose).toHaveBeenCalledWith(
        PROJECT,
        `${PROJECT}/.hylla/attachments`,
      ),
    );
  });
});
