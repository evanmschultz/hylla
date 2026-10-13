// @vitest-environment jsdom

import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import {
  cleanup,
  fireEvent,
  render,
  renderHook,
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

/** Imported once the IPC mock stands: the terminal modules listen at import. */
const bar = () => import("./TerminalKeyBar");
const session = () => import("../lib/useTerminalSession");

// The bar is the app's own, over the app's own terminal session and its real
// xterm; only the desktop's answers are stood in for, through Tauri's own IPC
// mock.

/** What the desktop is asked, in order. */
let asked: { cmd: string; args: unknown }[] = [];
/** What reached the shell, one entry per write. */
let writes: string[] = [];
/** What the desktop answers a part with; a thrown value is a refusal. */
let saveAnswer: () => unknown = () => null;
/** True: the desktop refuses to start a shell. */
let ptyOpenFails = false;
const decoder = new TextDecoder();
const hosts: HTMLElement[] = [];

const SAVED = "/work/project/.hylla/attachments/shot (2).png";
/** `SAVED` as a dropped file's path is typed: shell-quoted, then a space. */
const TYPED = "/work/project/.hylla/attachments/shot\\ \\(2\\).png ";

/**
 * The desktop's answers. Installed before the terminal modules first load,
 * since they listen at import, and again before each test.
 */
function standInDesktop(): void {
  mockIPC((cmd, args) => {
    asked.push({ cmd, args });
    if (cmd.startsWith("plugin:event|")) return null;
    if (cmd === "hylla_attachment_place") {
      return {
        project: "/work/project",
        in_repo: true,
        folder: "/work/project/.hylla/attachments",
        chosen: false,
        choose_in: "/work/project/.hylla/attachments",
      };
    }
    if (cmd === "hylla_attachment_save") return saveAnswer();
    if (cmd === "desktop_platform") return "macos";
    if (cmd === "pty_write") writes.push(decoder.decode(args as Uint8Array));
    if (cmd === "pty_open") {
      if (ptyOpenFails)
        throw new Error("No such file or directory (os error 2)");
      return 41;
    }
    if (cmd === "pty_cwd") return "/work/project/tools";
    return null;
  });
  mockWindows("main");
}

// The first load of xterm and the session modules takes seconds on a busy
// machine: paid here, under a hook's own allowance, rather than inside the
// first test's.
beforeAll(async () => {
  standInDesktop();
  await bar();
  await session();
  clearMocks();
}, 60_000);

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
  writes = [];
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
  standInDesktop();
});

afterEach(async () => {
  cleanup();
  ptyOpenFails = false;
  const mod = await session();
  for (const s of mod.terminalDebugStats().sessions)
    mod.disposeSession(s.leafId);
  clearMocks();
  vi.unstubAllGlobals();
  for (const host of hosts.splice(0)) host.remove();
});

let nextLeaf = 7000;

/** A live local session, its pty attached, so writes reach `pty_write`. */
async function liveLeaf(): Promise<number> {
  const mod = await session();
  const leafId = nextLeaf++;
  const host = document.createElement("div");
  document.body.append(host);
  hosts.push(host);
  renderHook(() =>
    mod.useTerminalSession({
      leafId,
      container: { current: host },
      visible: true,
    }),
  );
  await waitFor(() =>
    expect(
      mod.terminalDebugStats().sessions.find((s) => s.leafId === leafId)?.pty,
    ).toBe(true),
  );
  writes = [];
  return leafId;
}

/** A session whose shell the desktop refused to start, after its one retry. */
async function failedLeaf(): Promise<number> {
  const mod = await session();
  ptyOpenFails = true;
  const leafId = nextLeaf++;
  const host = document.createElement("div");
  document.body.append(host);
  hosts.push(host);
  renderHook(() =>
    mod.useTerminalSession({
      leafId,
      container: { current: host },
      visible: true,
    }),
  );
  await waitFor(
    () =>
      expect(
        mod.terminalDebugStats().sessions.find((s) => s.leafId === leafId)
          ?.shellExited,
      ).toBe(true),
    { timeout: 5_000 },
  );
  return leafId;
}

/** The bar for `leafId`, once it knows where a file goes. */
async function barFor(
  leafId: number,
  cwd: string | null = "/work/project/src",
) {
  const { TerminalKeyBar } = await bar();
  render(<TerminalKeyBar leafId={leafId} cwd={cwd} />);
  await screen.findByText("Saves to project/.hylla/attachments");
}

function pick(name: string): void {
  const input = screen.getByTestId("add-files-input") as HTMLInputElement;
  Object.defineProperty(input, "files", {
    value: [new File(["png"], name, { type: "image/png" })],
    configurable: true,
  });
  fireEvent.change(input);
}

describe("the keyboard bar's +", () => {
  it("sits at the far left of the bar, the one way to add a file there", async () => {
    const leafId = await liveLeaf();
    await barFor(leafId);
    const keys = screen.getByRole("toolbar", { name: "Terminal keys" });
    const [first, second] = within(keys).getAllByRole("button");
    expect(first.getAttribute("aria-label")).toBe("Add file");
    expect(first.textContent).toBe("");
    expect(second.getAttribute("data-testid")).toBe("terminal-keys-open");
    // Compose holds no second one: the bar's is beside it.
    fireEvent.click(screen.getByRole("button", { name: "Compose" }));
    expect(screen.getAllByRole("button", { name: "Add file" })).toHaveLength(1);
    expect(screen.getAllByTestId("add-files-input")).toHaveLength(1);
  });

  it("saves the file on the desktop and types its path into the terminal as one bracketed paste", async () => {
    const leafId = await liveLeaf();
    await barFor(leafId);
    // The shell turns bracketed paste on, as zsh and bash do at a prompt.
    const { getSlotForLeaf } = await import("../lib/rendererPool");
    const term = getSlotForLeaf(leafId)?.term;
    await new Promise<void>((done) => term?.write("\x1b[?2004h", done));
    expect(term?.modes.bracketedPasteMode).toBe(true);
    pick("shot.png");
    await waitFor(() => expect(writes).toEqual([`\x1b[200~${TYPED}\x1b[201~`]));
    const places = asked.filter((a) => a.cmd === "hylla_attachment_place");
    expect(places[0]?.args).toEqual({ dir: "/work/project/src" });
    const parts = asked.filter((a) => a.cmd === "hylla_attachment_save");
    expect(parts).toHaveLength(1);
    expect(parts[0].args).toBeInstanceOf(Uint8Array);
    // Typed, not run: no Return follows the path.
    expect(writes.join("")).not.toContain("\r");
  });

  it("with Compose open, writes the desktop path where the cursor was, and nothing reaches the terminal", async () => {
    const leafId = await liveLeaf();
    await barFor(leafId);
    fireEvent.click(screen.getByRole("button", { name: "Compose" }));
    const box = screen.getByRole("textbox", {
      name: "Compose",
    }) as HTMLTextAreaElement;
    fireEvent.change(box, { target: { value: "look at  please" } });
    box.setSelectionRange(8, 8);
    pick("shot.png");
    await waitFor(() => expect(box.value).toBe(`look at ${TYPED} please`));
    expect(writes).toEqual([]);
  });

  it("says why a file was refused, and the box keeps what was typed", async () => {
    const refusal = {
      error:
        'big.mov is 30.0 MB, over the 25.0 MB limit. To add it, raise "Largest attachment" in Settings.',
    };
    saveAnswer = () => {
      throw JSON.stringify(refusal);
    };
    const leafId = await liveLeaf();
    await barFor(leafId);
    fireEvent.click(screen.getByRole("button", { name: "Compose" }));
    const box = screen.getByRole("textbox", {
      name: "Compose",
    }) as HTMLTextAreaElement;
    fireEvent.change(box, { target: { value: "draft" } });
    pick("big.mov");
    const alert = await screen.findByRole("alert");
    expect(alert.getAttribute("data-tone")).toBe("error");
    expect(alert.textContent).toContain("File not added");
    expect(alert.textContent).toContain(refusal.error);
    expect(box.value).toBe("draft");
    expect(writes).toEqual([]);
  });

  it("a file saved for a terminal whose shell is gone says it was saved and not typed", async () => {
    const leafId = await failedLeaf();
    await barFor(leafId);
    pick("shot.png");
    const alert = await screen.findByRole("alert");
    expect(alert.getAttribute("data-tone")).toBe("error");
    expect(alert.textContent).toContain("Not inserted");
    expect(alert.textContent).toContain("Saved. No shell to type it into.");
    // Where it was saved, behind "More": the one fold arrow (DL-546 item 1).
    const where = within(alert).getByText(`Saved to ${SAVED}`);
    expect(where.closest("[hidden]")).not.toBeNull();
    fireEvent.click(within(alert).getByRole("button", { name: "Show more" }));
    expect(where.closest("[hidden]")).toBeNull();
    expect(alert.textContent).not.toContain("File not added");
    // It is drawn over the terminal, so the person can put it away.
    fireEvent.click(within(alert).getByRole("button", { name: "Dismiss" }));
    expect(screen.queryByRole("alert")).toBeNull();
  });
});

describe("a terminal whose folder the page was never told", () => {
  it("asks the desktop which folder the shell is in, and the file goes to that project", async () => {
    const leafId = await liveLeaf();
    await barFor(leafId, null);
    expect(asked.find((a) => a.cmd === "pty_cwd")?.args).toEqual({ id: 41 });
    expect(asked.find((a) => a.cmd === "hylla_attachment_place")?.args).toEqual(
      { dir: "/work/project/tools" },
    );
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
