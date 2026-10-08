// @vitest-environment jsdom

import { usePreferencesStore } from "@/modules/settings/preferences";
import { useWorkspaceEnvStore } from "@/modules/workspace";
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  within,
} from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { judge } from "@/a11y.test-support";
import { CwdBreadcrumb } from "./CwdBreadcrumb";

type Call = { cmd: string; args: unknown };

/**
 * The desktop as the webview reaches it: the settings it has stored, and the
 * folders under a path. Every Hylla module in between is real. A command this
 * table does not answer fails loudly.
 */
function desktop(
  stored: [string, unknown][],
  subdirs: (args: unknown) => string[],
): Call[] {
  const calls: Call[] = [];
  mockIPC(
    (cmd, args) => {
      calls.push({ cmd, args });
      switch (cmd) {
        case "hylla_app_store_entries":
          return stored;
        // A first load migrates the font settings and writes them back.
        case "hylla_app_store_set":
          return null;
        case "list_subdirs":
          return subdirs(args);
      }
      throw new Error(`unanswered command: ${cmd}`);
    },
    { shouldMockEvents: true },
  );
  return calls;
}

beforeEach(() => {
  desktop([], () => {
    throw new Error("no folder listing was expected");
  });
});

afterEach(async () => {
  cleanup();
  await new Promise((r) => setTimeout(r, 0));
  clearMocks();
});

const base = { home: "/home/e", onCd: () => {} };

describe("CwdBreadcrumb without a cwd", () => {
  it("names the session a mirrored tab is attached to", () => {
    render(
      <CwdBreadcrumb {...base} cwd={null} fallbackLabel="Desktop session 3" />,
    );
    expect(screen.getByText("Desktop session 3")).toBeTruthy();
    expect(screen.queryByText("no directory")).toBeNull();
  });

  it("says there is no directory when nothing else names the tab", () => {
    render(<CwdBreadcrumb {...base} cwd={null} />);
    expect(screen.getByText("no directory")).toBeTruthy();
  });

  it("prefers a real cwd over the fallback", () => {
    render(
      <CwdBreadcrumb
        {...base}
        cwd="/w/api"
        fallbackLabel="Desktop session 3"
      />,
    );
    expect(screen.queryByText("Desktop session 3")).toBeNull();
    expect(screen.getByText("api")).toBeTruthy();
  });
});

const PATH_MENU = "Go to a folder in this path";

function openPathMenu(): HTMLElement[] {
  fireEvent.pointerDown(screen.getByRole("button", { name: PATH_MENU }), {
    button: 0,
    ctrlKey: false,
  });
  return screen.getAllByRole("menuitem");
}

/** A narrow window folds the folders between the top one and the current one. */
describe("the path menu", () => {
  it("is named for what it does", () => {
    render(
      <CwdBreadcrumb {...base} cwd={null} filePath="/w/deep/nested/file.txt" />,
    );
    expect(screen.getByRole("button", { name: PATH_MENU })).toBeTruthy();
    expect(screen.queryByRole("button", { name: /hidden/i })).toBeNull();
  });

  it("holds the folders under the top one, the top one staying in the strip", () => {
    render(<CwdBreadcrumb {...base} cwd="/w/deep/nested" />);
    expect(openPathMenu().map((el) => el.textContent)).toEqual(["w", "deep"]);
  });

  /**
   * Measured with VoiceOver's frames: rows whose name sat in a box that clips
   * (`truncate`) were each reported far taller than the menu; a row whose name
   * is its own text was reported at its drawn height. A long name wraps.
   */
  it("gives each row its name as its own text, wrapping a long one", () => {
    render(
      <CwdBreadcrumb
        {...base}
        cwd="/w/a-folder-name-far-too-long-for-the-menu/nested"
      />,
    );
    const rows = openPathMenu();
    expect(rows.map((el) => el.textContent)).toEqual([
      "w",
      "a-folder-name-far-too-long-for-the-menu",
    ]);
    const clips =
      /^(?:truncate|overflow-(?:[xy]-)?(?:hidden|clip|auto|scroll)|text-ellipsis)$/;
    for (const row of rows) {
      const boxes = [...row.querySelectorAll("*")].filter((el) =>
        (el.getAttribute("class") ?? "")
          .split(/\s+/)
          .some((c) => clips.test(c)),
      );
      expect(boxes, row.textContent ?? "").toEqual([]);
      expect(row.className.split(/\s+/)).toContain("wrap-anywhere");
    }
  });
});

/** Opens the current folder's menu, the way a pointer does. */
async function openCurrentFolder(): Promise<void> {
  const current = document.querySelector("[aria-current=page]");
  if (!current) throw new Error("no current folder drawn");
  await act(async () => {
    fireEvent.pointerDown(current, { button: 0, ctrlKey: false });
  });
}

describe("the current folder's menu", () => {
  it("lists the folders the desktop reports, asked with the stored settings", async () => {
    const calls = desktop([["showHidden", true]], () => ["api", "web"]);
    // The real store hydrates from what the desktop has saved.
    await act(async () => {
      await usePreferencesStore.getState().init();
    });
    const onCd = vi.fn();
    render(<CwdBreadcrumb home="/home/e" onCd={onCd} cwd="/w/deep" />);
    await openCurrentFolder();
    const rows = await screen.findAllByRole("menuitem");
    const shown = rows.map((el) => el.textContent);
    await act(async () => {
      fireEvent.click(rows[0]);
    });

    expect({
      asked: calls.filter((c) => c.cmd === "list_subdirs").map((c) => c.args),
      shown,
      went: onCd.mock.calls,
    }).toEqual({
      // The shape `src-tauri` deserializes: `WorkspaceEnv` is tagged by `kind`.
      asked: [
        { path: "/w/deep", showHidden: true, workspace: { kind: "local" } },
      ],
      shown: ["api", "web"],
      went: [["/w/deep/api"]],
    });
  });

  it("names the workspace a WSL tab lives in", async () => {
    const calls = desktop([], () => []);
    useWorkspaceEnvStore.setState({ env: { kind: "wsl", distro: "Ubuntu" } });
    try {
      render(<CwdBreadcrumb home="/home/e" onCd={() => {}} cwd="/w/deep" />);
      await openCurrentFolder();
      await screen.findByText("No subfolders");
    } finally {
      useWorkspaceEnvStore.setState({ env: { kind: "local" } });
    }
    expect(
      calls.filter((c) => c.cmd === "list_subdirs").map((c) => c.args),
    ).toEqual([
      {
        path: "/w/deep",
        showHidden: expect.any(Boolean),
        workspace: { kind: "wsl", distro: "Ubuntu" },
      },
    ]);
  });

  /** What the open menu says when the desktop refuses to list the folder. */
  async function refusedWith(reason: string) {
    desktop([], () => {
      throw reason;
    });
    const view = render(
      <CwdBreadcrumb home="/home/e" onCd={() => {}} cwd="/w/locked" />,
    );
    await openCurrentFolder();
    const alert = await screen.findByRole("alert");
    const said = {
      text: alert.textContent,
      tone: alert.getAttribute("data-tone"),
      red: alert.className.split(/\s+/).includes("text-destructive"),
      // Folders to go to; the line itself is a disabled item.
      rows: screen
        .queryAllByRole("menuitem")
        .filter((el) => el.getAttribute("aria-disabled") !== "true").length,
    };
    view.unmount();
    return said;
  }

  // A refused read is an error the person must hear, not a quiet empty menu,
  // and in words they can act on rather than the system's.
  it("says a refused folder in plain words, in the error tone", async () => {
    expect(await refusedWith("Permission denied (os error 13)")).toEqual({
      text: "Hylla can't open this folder: you don't have permission.",
      tone: "error",
      red: true,
      rows: 0,
    });
  });

  it("names each kind of refusal the system reports", async () => {
    const said = async (reason: string) => (await refusedWith(reason)).text;
    expect({
      // macOS privacy settings refuse with EPERM, not EACCES.
      privacy: await said("Operation not permitted (os error 1)"),
      windows: await said("Access is denied. (os error 5)"),
      gone: await said("No such file or directory (os error 2)"),
      goneWindows: await said(
        "The system cannot find the path specified. (os error 3)",
      ),
      notFolder: await said("Not a directory (os error 20)"),
    }).toEqual({
      privacy: "Hylla can't open this folder: you don't have permission.",
      windows: "Hylla can't open this folder: you don't have permission.",
      gone: "Hylla can't open this folder: it isn't there any more.",
      goneWindows: "Hylla can't open this folder: it isn't there any more.",
      notFolder: "Hylla can't open this folder: it isn't a folder.",
    });
  });

  it("keeps a reason it has no words for, its code never split from it", async () => {
    desktop([], () => {
      throw "Input/output error (os error 5)";
    });
    render(<CwdBreadcrumb home="/home/e" onCd={() => {}} cwd="/w/locked" />);
    await openCurrentFolder();
    const alert = await screen.findByRole("alert");
    const code = within(alert).getByText("(os error 5)");
    expect({
      text: alert.textContent,
      whole: code.className.split(/\s+/).includes("whitespace-nowrap"),
    }).toEqual({
      text: "Hylla can't open this folder.Input/output error (os error 5)",
      whole: true,
    });
  });

  it("an open menu that was refused passes axe", async () => {
    desktop([], () => {
      throw "Permission denied (os error 13)";
    });
    render(<CwdBreadcrumb home="/home/e" onCd={() => {}} cwd="/w/locked" />);
    await openCurrentFolder();
    await screen.findByRole("alert");
    await judge(screen.getByRole("menu"));
  });

  it("control: an empty folder is no error, and passes axe", async () => {
    desktop([], () => []);
    render(<CwdBreadcrumb home="/home/e" onCd={() => {}} cwd="/w/empty" />);
    await openCurrentFolder();
    expect(await screen.findByText("No subfolders")).toBeTruthy();
    expect(screen.queryByRole("alert")).toBeNull();
    await judge(screen.getByRole("menu"));
  });
});

describe("the current folder", () => {
  it("ends a long name in an ellipsis, not a cut", () => {
    render(<CwdBreadcrumb {...base} cwd="/w/deep/nested" />);
    const current = document.querySelector("[aria-current=page]");
    const name = current?.querySelector("[data-crumb-name]");
    expect({
      item: current?.closest("li")?.className.split(/\s+/).includes("min-w-0"),
      name: name?.className.split(/\s+/).includes("truncate"),
      text: name?.textContent,
    }).toEqual({ item: true, name: true, text: "nested" });
  });
});
