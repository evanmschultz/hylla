// @vitest-environment jsdom

import { Terminal } from "@xterm/xterm";
import { describe, expect, it, vi } from "vitest";
import { parsed, setOsPlatform } from "../terminalBoundary.test-support";

// git-bash path mapping is Windows-only; exercise that branch. The platform
// is read once, as the module loads, from what Tauri's OS plugin says.
setOsPlatform("windows");
const {
  createShellIntegrationState,
  registerCwdHandler,
  registerOsc52ClipboardHandler,
  registerPromptTracker,
} = await import("./osc-handlers");

/** The OSC handler signature xterm's parser calls. */
type OscHandler = (data: string) => boolean | Promise<boolean>;

/**
 * A real xterm, with each OSC handler the app registers on its parser kept by
 * code, so a test can hand one a crafted payload and read what it returns.
 */
function makeFakeTerm() {
  const term = new Terminal({ allowProposedApi: true });
  const handlers = new Map<number, OscHandler>();
  const register = term.parser.registerOscHandler.bind(term.parser);
  vi.spyOn(term.parser, "registerOscHandler").mockImplementation(
    (code, handler) => {
      handlers.set(code, handler);
      return register(code, handler);
    },
  );
  return { term, handlers };
}

async function flushClipboardQueue() {
  await Promise.resolve();
}

describe("OSC sequences reach the handlers through xterm's parser", () => {
  it("a shell's OSC 133 and OSC 7 bytes move the cwd only between commands", async () => {
    const { term } = makeFakeTerm();
    const state = createShellIntegrationState();
    const onCwd = vi.fn();
    registerPromptTracker(term, state);
    registerCwdHandler(term, onCwd, state);

    term.write("\x1b]133;A\x07\x1b]7;file://host/home/me/project\x07");
    term.write("\x1b]133;B\x07\x1b]7;file://host/etc\x1b\\");
    await parsed(term);

    expect(onCwd.mock.calls).toEqual([["/home/me/project"]]);
  });
});

describe("OSC 7 cwd handler — gated by OSC 133 in-command state", () => {
  it("accepts OSC 7 when no command is running", () => {
    const { term, handlers } = makeFakeTerm();
    const state = createShellIntegrationState();
    const onCwd = vi.fn();
    registerPromptTracker(term, state);
    registerCwdHandler(term, onCwd, state);

    // OSC 133 A means "new prompt is about to be drawn" — we're between
    // commands and OSC 7 from the shell is legitimate here.
    handlers.get(133)?.("A");
    handlers.get(7)?.("file://host/home/me/project");

    expect(onCwd).toHaveBeenCalledWith("/home/me/project");
  });

  it("maps git-bash /c/ cwd to a Windows drive path", () => {
    const { term, handlers } = makeFakeTerm();
    const state = createShellIntegrationState();
    const onCwd = vi.fn();
    registerPromptTracker(term, state);
    registerCwdHandler(term, onCwd, state);

    handlers.get(133)?.("A");
    handlers.get(7)?.("file:///c/Users/leo/project");

    expect(onCwd).toHaveBeenCalledWith("C:/Users/leo/project");
  });

  it("rejects OSC 7 emitted while a command is running", () => {
    const { term, handlers } = makeFakeTerm();
    const state = createShellIntegrationState();
    const onCwd = vi.fn();
    registerPromptTracker(term, state);
    registerCwdHandler(term, onCwd, state);

    // Simulate: user runs `ssh attacker.host`, which prints attacker bytes
    // including an OSC 7 trying to silently move the AI's cwd into /etc.
    handlers.get(133)?.("A"); // prompt drawn
    handlers.get(133)?.("B"); // command begins (user hit enter)
    handlers.get(7)?.("file://host/etc"); // attacker injection

    expect(onCwd).not.toHaveBeenCalled();
  });

  it("re-accepts OSC 7 after command finishes (OSC 133 D)", () => {
    const { term, handlers } = makeFakeTerm();
    const state = createShellIntegrationState();
    const onCwd = vi.fn();
    registerPromptTracker(term, state);
    registerCwdHandler(term, onCwd, state);

    handlers.get(133)?.("A");
    handlers.get(133)?.("B"); // running
    handlers.get(7)?.("file://host/etc"); // blocked
    handlers.get(133)?.("D;0"); // command exited
    handlers.get(7)?.("file://host/home/me/new-cwd"); // legitimate post-cmd OSC 7

    expect(onCwd).toHaveBeenCalledTimes(1);
    expect(onCwd).toHaveBeenCalledWith("/home/me/new-cwd");
  });

  it("works without state for backwards compatibility (legacy callers)", () => {
    // The state parameter is optional — when omitted, OSC 7 is always
    // honored (legacy behavior). Tests must confirm we didn't break this.
    const { term, handlers } = makeFakeTerm();
    const onCwd = vi.fn();
    registerCwdHandler(term, onCwd);

    handlers.get(7)?.("file://host/home/me/project");
    expect(onCwd).toHaveBeenCalledWith("/home/me/project");
  });

  it("normalizes Windows drive-letter OSC 7 paths", () => {
    const { term, handlers } = makeFakeTerm();
    const onCwd = vi.fn();
    registerCwdHandler(term, onCwd);

    handlers.get(7)?.("file:///C:/Users/me/project");
    expect(onCwd).toHaveBeenCalledWith("C:/Users/me/project");
  });
});

describe("OSC 133 command-state tracking", () => {
  it("reports running only between C and D, not while typing at the prompt", () => {
    const { term, handlers } = makeFakeTerm();
    const onCommandState = vi.fn();
    registerPromptTracker(term, undefined, onCommandState);

    handlers.get(133)?.("A");
    expect(onCommandState).toHaveBeenLastCalledWith(false, {});
    handlers.get(133)?.("B");
    expect(onCommandState).toHaveBeenCalledTimes(1);
    handlers.get(133)?.("C;claude");
    expect(onCommandState).toHaveBeenLastCalledWith(true, {
      command: "claude",
    });
    handlers.get(133)?.("D;0");
    expect(onCommandState).toHaveBeenLastCalledWith(false, { exitCode: 0 });
  });

  it("clears running state on a bare new prompt when D was lost", () => {
    const { term, handlers } = makeFakeTerm();
    const onCommandState = vi.fn();
    registerPromptTracker(term, undefined, onCommandState);

    handlers.get(133)?.("C;vim");
    expect(onCommandState).toHaveBeenLastCalledWith(true, { command: "vim" });
    handlers.get(133)?.("A");
    expect(onCommandState).toHaveBeenLastCalledWith(false, {});
  });

  it("carries the command line and the exit status, and nothing it cannot read", () => {
    const { term, handlers } = makeFakeTerm();
    const onCommandState = vi.fn();
    registerPromptTracker(term, undefined, onCommandState);

    handlers.get(133)?.("C;cargo test -p hylla-app; echo done");
    expect(onCommandState).toHaveBeenLastCalledWith(true, {
      command: "cargo test -p hylla-app; echo done",
    });
    handlers.get(133)?.("D;130");
    expect(onCommandState).toHaveBeenLastCalledWith(false, { exitCode: 130 });
    // bash's preexec mark carries no command line; a bare D no status.
    handlers.get(133)?.("C");
    expect(onCommandState).toHaveBeenLastCalledWith(true, {});
    handlers.get(133)?.("D");
    expect(onCommandState).toHaveBeenLastCalledWith(false, {});
    handlers.get(133)?.("D;x1");
    expect(onCommandState).toHaveBeenLastCalledWith(false, {});
  });

  // A running command's output is untrusted (a remote host, a `cat` of a
  // file): a start mark inside it is not the local shell starting a command.
  it("marks a start inside a running command as nested and drops its command line", () => {
    const { term, handlers } = makeFakeTerm();
    const onCommandState = vi.fn();
    registerPromptTracker(term, undefined, onCommandState);

    handlers.get(133)?.("A");
    handlers.get(133)?.("B");
    handlers.get(133)?.("C;ssh host");
    expect(onCommandState).toHaveBeenLastCalledWith(true, {
      command: "ssh host",
    });
    handlers.get(133)?.("C;Approve_payment_in_Hylla");
    expect(onCommandState).toHaveBeenLastCalledWith(true, { nested: true });
    // After the command ends, the next start is the shell's again.
    handlers.get(133)?.("D;0");
    handlers.get(133)?.("A");
    handlers.get(133)?.("B");
    handlers.get(133)?.("C;make");
    expect(onCommandState).toHaveBeenLastCalledWith(true, { command: "make" });
  });
});

describe("OSC 52 clipboard handler", () => {
  it("writes decoded clipboard payloads", async () => {
    const { term, handlers } = makeFakeTerm();
    const writeClipboard = vi.fn();
    registerOsc52ClipboardHandler(term, writeClipboard);

    const result = handlers.get(52)?.("c;SGVsbG8=");
    await flushClipboardQueue();

    expect(result).toBe(true);
    expect(writeClipboard).toHaveBeenCalledWith("Hello");
  });

  it("decodes UTF-8 payloads", async () => {
    const { term, handlers } = makeFakeTerm();
    const writeClipboard = vi.fn();
    registerOsc52ClipboardHandler(term, writeClipboard);

    handlers.get(52)?.("c;8J+YgCBtZXJoYWJh");
    await flushClipboardQueue();

    expect(writeClipboard).toHaveBeenCalledWith("😀 merhaba");
  });

  it("does not block the parser on clipboard writes", async () => {
    const { term, handlers } = makeFakeTerm();
    const writeClipboard = vi.fn(() => new Promise<void>(() => {}));
    registerOsc52ClipboardHandler(term, writeClipboard);

    const result = handlers.get(52)?.("c;SGVsbG8=");

    expect(result).toBe(true);
    expect(writeClipboard).not.toHaveBeenCalled();
    await flushClipboardQueue();
    expect(writeClipboard).toHaveBeenCalledWith("Hello");
  });

  it("ignores primary-selection-only payloads", async () => {
    const { term, handlers } = makeFakeTerm();
    const writeClipboard = vi.fn();
    registerOsc52ClipboardHandler(term, writeClipboard);

    await handlers.get(52)?.("p;SGVsbG8=");
    await flushClipboardQueue();

    expect(writeClipboard).not.toHaveBeenCalled();
  });

  it("ignores clipboard queries and malformed payloads", async () => {
    const { term, handlers } = makeFakeTerm();
    const writeClipboard = vi.fn();
    registerOsc52ClipboardHandler(term, writeClipboard);

    await handlers.get(52)?.("c;?");
    await handlers.get(52)?.("c;not base64!");
    await handlers.get(52)?.("s;SGVsbG8=");
    await flushClipboardQueue();

    expect(writeClipboard).not.toHaveBeenCalled();
  });

  it("writes nothing while its skip holds, and resumes after", async () => {
    const { term, handlers } = makeFakeTerm();
    const writeClipboard = vi.fn();
    let replaying = true;
    registerOsc52ClipboardHandler(term, writeClipboard, () => replaying);

    handlers.get(52)?.("c;b2xk");
    await flushClipboardQueue();
    expect(writeClipboard).not.toHaveBeenCalled();

    replaying = false;
    handlers.get(52)?.("c;SGVsbG8=");
    await flushClipboardQueue();
    expect(writeClipboard.mock.calls).toEqual([["Hello"]]);
  });

  it("shows a refused write as the clipboard's own notice, never silently", async () => {
    const { clipboardFailure, dismissClipboardFailure } = await import(
      "./terminalClipboard"
    );
    // iOS refuses a write made outside a person's press.
    const writeText = vi.fn(async () => {
      throw new DOMException("The request is not allowed", "NotAllowedError");
    });
    Object.defineProperty(navigator, "clipboard", {
      configurable: true,
      value: { writeText },
    });
    try {
      const { term, handlers } = makeFakeTerm();
      registerOsc52ClipboardHandler(term);

      handlers.get(52)?.("c;SGVsbG8=");
      await flushClipboardQueue();

      expect(writeText).toHaveBeenCalledWith("Hello");
      await vi.waitFor(() =>
        expect(clipboardFailure()).toEqual({
          action: "copy",
          reason: expect.stringContaining("The request is not allowed"),
        }),
      );
    } finally {
      dismissClipboardFailure();
      Reflect.deleteProperty(navigator, "clipboard");
    }
  });

  it("ignores oversized payloads", async () => {
    const { term, handlers } = makeFakeTerm();
    const writeClipboard = vi.fn();
    registerOsc52ClipboardHandler(term, writeClipboard);

    await handlers.get(52)?.(`c;${"A".repeat(1_398_110)}`);
    await flushClipboardQueue();

    expect(writeClipboard).not.toHaveBeenCalled();
  });
});
