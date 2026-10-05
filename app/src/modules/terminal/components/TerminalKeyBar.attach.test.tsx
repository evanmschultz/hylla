// @vitest-environment jsdom

import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import {
  cleanup,
  fireEvent,
  render,
  renderHook,
  screen,
  waitFor,
} from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

/** Imported once the IPC mock stands: the terminal modules listen at import. */
const bar = () => import("./TerminalKeyBar");

// The bar is the app's own, for a terminal with no shell behind it; only the
// desktop's answers are stood in for, through Tauri's own IPC mock.

/** What the desktop is asked, in order. */
let asked: { cmd: string; args: unknown }[] = [];
/** What the desktop answers a part with; a thrown value is a refusal. */
let saveAnswer: () => unknown = () => null;

const SAVED = "/work/project/.hylla/attachments/shot (2).png";

beforeEach(() => {
  Object.defineProperty(document, "fonts", {
    configurable: true,
    value: { ready: Promise.resolve() },
  });
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  );
  // jsdom has no media queries; xterm asks for one.
  vi.stubGlobal("matchMedia", (media: string) => ({
    matches: false,
    media,
    onchange: null,
    addListener: () => {},
    removeListener: () => {},
    addEventListener: () => {},
    removeEventListener: () => {},
    dispatchEvent: () => false,
  }));
  asked = [];
  saveAnswer = () => ({
    state: "saved",
    saved: {
      path: SAVED,
      file_name: "shot (2).png",
      size: 3,
      sha256: "c".repeat(64),
      media_type: "image/png",
    },
  });
  mockIPC((cmd, args) => {
    asked.push({ cmd, args });
    if (cmd === "hylla_attachment_place") {
      return {
        project: "/work/project",
        in_repo: true,
        folder: "/work/project/.hylla/attachments",
        chosen: false,
      };
    }
    if (cmd === "hylla_attachment_save") return saveAnswer();
    if (cmd === "desktop_platform") return "macos";
    if (cmd === "pty_open") return 41;
    if (cmd === "pty_cwd") return "/work/project/tools";
    return null;
  });
  mockWindows("main");
});

afterEach(() => {
  cleanup();
  clearMocks();
  vi.unstubAllGlobals();
});

async function compose(): Promise<HTMLTextAreaElement> {
  const { TerminalKeyBar } = await bar();
  render(<TerminalKeyBar leafId={77} cwd="/work/project/src" />);
  fireEvent.click(screen.getByRole("button", { name: "Compose" }));
  await screen.findByText("Saves to project/.hylla/attachments");
  return screen.getByRole("textbox", {
    name: "Compose",
  }) as HTMLTextAreaElement;
}

function pick(name: string): void {
  const input = screen.getByTestId("add-files-input") as HTMLInputElement;
  Object.defineProperty(input, "files", {
    value: [new File(["png"], name, { type: "image/png" })],
    configurable: true,
  });
  fireEvent.change(input);
}

describe("Compose: Add attachment", () => {
  it("saves the file on the desktop in the terminal's project and writes its desktop path where the cursor was", async () => {
    const box = await compose();
    expect(screen.getByRole("button", { name: "Add attachment" })).toBeTruthy();
    fireEvent.change(box, { target: { value: "look at  please" } });
    box.setSelectionRange(8, 8);
    pick("shot.png");
    await waitFor(() =>
      expect(box.value).toBe(
        "look at /work/project/.hylla/attachments/shot\\ \\(2\\).png  please",
      ),
    );
    const places = asked.filter((a) => a.cmd === "hylla_attachment_place");
    expect(places[0]?.args).toEqual({ dir: "/work/project/src" });
    const parts = asked.filter((a) => a.cmd === "hylla_attachment_save");
    expect(parts).toHaveLength(1);
    expect(parts[0].args).toBeInstanceOf(Uint8Array);
  });

  it("says why a file was refused, and the box keeps what was typed", async () => {
    const refusal = {
      error:
        'big.mov is 30.0 MB, over the 25.0 MB limit. To add it, raise "Largest attachment" in Settings.',
    };
    saveAnswer = () => {
      throw JSON.stringify(refusal);
    };
    const box = await compose();
    fireEvent.change(box, { target: { value: "draft" } });
    pick("big.mov");
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain(refusal.error);
    expect(box.value).toBe("draft");
  });
});

describe("Compose on a terminal whose folder the page was never told", () => {
  it("asks the desktop which folder the shell is in, and the file goes to that project", async () => {
    const session = await import("../lib/useTerminalSession");
    const leafId = 9101;
    const host = document.createElement("div");
    document.body.append(host);
    renderHook(() =>
      session.useTerminalSession({
        leafId,
        container: { current: host },
        visible: true,
      }),
    );
    await waitFor(() => expect(session.ptyIdForLeaf(leafId)).toBe(41));
    const { TerminalKeyBar } = await bar();
    render(<TerminalKeyBar leafId={leafId} />);
    fireEvent.click(screen.getByRole("button", { name: "Compose" }));
    await screen.findByText("Saves to project/.hylla/attachments");
    expect(asked.find((a) => a.cmd === "pty_cwd")?.args).toEqual({ id: 41 });
    expect(asked.find((a) => a.cmd === "hylla_attachment_place")?.args).toEqual(
      { dir: "/work/project/tools" },
    );
    session.disposeSession(leafId);
    host.remove();
  });
});

describe("withPathAt", () => {
  it("quotes the path as a dropped file's and spaces it from the words around it", async () => {
    const { withPathAt } = await bar();
    expect(withPathAt("", "/a b.png", 0)).toEqual({
      value: "/a\\ b.png ",
      caret: 10,
    });
    expect(withPathAt("see", "/a.png", 3)).toEqual({
      value: "see /a.png ",
      caret: 11,
    });
    expect(withPathAt("see  it", "/a.png", 4)).toEqual({
      value: "see /a.png  it",
      caret: 11,
    });
    expect(withPathAt("replace ME", "/a.png", 8, 10)).toEqual({
      value: "replace /a.png ",
      caret: 15,
    });
  });
});
