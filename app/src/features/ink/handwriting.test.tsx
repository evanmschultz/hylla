// @vitest-environment jsdom

import { createHash } from "node:crypto";
import { createHyllaClient } from "@/lib/hylla";
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { HandwritingButton } from "./HandwritingButton";
import {
  handwriting,
  INK_AVAILABLE,
  INK_DISCARD,
  INK_READ,
  INK_WRITE,
  InkRefused,
  type InkTarget,
  readKeepInk,
  readKeptInk,
} from "./handwriting";
import { LeftInkAlerts } from "./InkSays";
import { leaveInk, useLeftInk } from "./leftInk";

await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("main");
});

afterEach(() => {
  vi.useRealTimers();
  cleanup();
  clearMocks();
  useLeftInk.setState({ left: [] });
  Reflect.deleteProperty(navigator, "clipboard");
  vi.unstubAllEnvs();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

/** A refusal in the code and words the plugin's Swift rejects with. */
const NO_RECOGNITION = {
  code: "noRecognition",
  message: "Vision cannot read handwriting here: no text model.",
};

/** The device the page says it runs on, as `navigator` tells it. */
function onDevice(platform: string, maxTouchPoints = 5): void {
  // jsdom's navigator has no `maxTouchPoints`; the rest of it stays as jsdom has it.
  vi.stubGlobal(
    "navigator",
    Object.create(window.navigator, {
      platform: { value: platform },
      maxTouchPoints: { value: maxTouchPoints },
    }),
  );
}

function phoneBuild(): void {
  vi.stubEnv("MODE", "mobile");
}

/** What the plugin heard, and what it answers each command with. */
function plugin(answers: {
  available?: boolean;
  write?: (args: Record<string, unknown>) => unknown;
}): { calls: { cmd: string; args: Record<string, unknown> }[] } {
  const calls: { cmd: string; args: Record<string, unknown> }[] = [];
  mockIPC((cmd, args) => {
    const a = (args ?? {}) as Record<string, unknown>;
    calls.push({ cmd, args: a });
    if (cmd === INK_AVAILABLE) return answers.available ?? true;
    if (cmd === INK_WRITE && answers.write) return answers.write(a);
    throw new Error(`no answer for ${cmd}`);
  });
  return { calls };
}

/** A host that records what the ability does to it; it has no Send at all. */
function host(): InkTarget & { inserted: string[]; files: string[] } {
  const inserted: string[] = [];
  const files: string[] = [];
  return {
    inserted,
    files,
    insert: (text) => inserted.push(text),
    addFile: (path) => files.push(path),
  };
}

describe("the handwriting ability", () => {
  it("is named so any host can find it", () => {
    expect(handwriting.id).toBe("handwriting");
  });

  it("is not available on the desktop, and never asks the phone", async () => {
    onDevice("iPad");
    const ipc = plugin({ available: true });
    expect(await handwriting.available()).toBe(false);
    expect(ipc.calls).toEqual([]);
  });

  it("is not available on an iPhone, and never asks the plugin", async () => {
    phoneBuild();
    onDevice("iPhone");
    const ipc = plugin({ available: true });
    expect(await handwriting.available()).toBe(false);
    expect(ipc.calls).toEqual([]);
  });

  it("on an iPad it is what the plugin says", async () => {
    phoneBuild();
    for (const [platform, touches] of [
      ["iPad", 5],
      ["MacIntel", 5],
    ] as const) {
      onDevice(platform, touches);
      plugin({ available: true });
      expect(await handwriting.available(), platform).toBe(true);
      plugin({ available: false });
      expect(await handwriting.available(), platform).toBe(false);
    }
  });

  it("inserts the converted text and does nothing else to the host", async () => {
    phoneBuild();
    onDevice("iPad");
    plugin({ write: () => ({ text: "buy milk" }) });
    const target = host();
    const outcome = await handwriting.run(target);
    expect(outcome).toEqual({ kind: "inserted", text: "buy milk" });
    expect(target.inserted).toEqual(["buy milk"]);
    expect(target.files).toEqual([]);
  });

  it("asks for no kept ink by default and adds no file", async () => {
    phoneBuild();
    onDevice("iPad");
    const ipc = plugin({ write: () => ({ text: "hello" }) });
    const target = host();
    await handwriting.run(target);
    expect(ipc.calls.map((c) => [c.cmd, c.args])).toEqual([
      [INK_WRITE, { keepInk: false, takesFiles: false }],
    ]);
    expect(target.files).toEqual([]);
  });

  // The pad offers no keep to such a host, so a start of "on" would be a promise
  // of a picture that nothing could take.
  it("never asks to keep ink for a host that takes no files", async () => {
    phoneBuild();
    onDevice("iPad");
    const ipc = plugin({ write: () => ({ text: "hello" }) });
    await handwriting.run(host(), { keepInk: true, takesFiles: false });
    expect(ipc.calls.map((c) => c.args)).toEqual([
      { keepInk: false, takesFiles: false },
    ]);
  });

  it("with keep-ink on adds exactly the one kept picture", async () => {
    phoneBuild();
    onDevice("iPad");
    const ipc = plugin({
      write: (a) =>
        a.keepInk === true
          ? { text: "hello", inkPath: "/data/ink/ink-1.png" }
          : { text: "hello" },
    });
    const target = host();
    await handwriting.run(target, { keepInk: true, takesFiles: true });
    expect(ipc.calls.map((c) => c.args)).toEqual([
      { keepInk: true, takesFiles: true },
    ]);
    expect(target.inserted).toEqual(["hello"]);
    expect(target.files).toEqual(["/data/ink/ink-1.png"]);
  });

  it("refuses an answer it cannot read, inserting nothing", async () => {
    phoneBuild();
    onDevice("iPad");
    plugin({ write: () => ({ words: "hello" }) });
    const target = host();
    await expect(handwriting.run(target)).rejects.toMatchObject({
      name: "InkRefused",
      code: "badAnswer",
    });
    expect(target.inserted).toEqual([]);
    expect(target.files).toEqual([]);
  });

  it("a cancelled pad changes nothing and is not an error", async () => {
    phoneBuild();
    onDevice("iPad");
    plugin({
      write: () => {
        throw { code: "cancelled", message: "The ink pad was closed." };
      },
    });
    const target = host();
    expect(await handwriting.run(target)).toEqual({ kind: "cancelled" });
    expect(target.inserted).toEqual([]);
  });

  it("a native failure while asking keeps its code and words", async () => {
    phoneBuild();
    onDevice("iPad");
    mockIPC(() => {
      throw NO_RECOGNITION;
    });
    await expect(handwriting.available()).rejects.toMatchObject({
      name: "InkRefused",
      ...NO_RECOGNITION,
    });
  });

  it("off an iPad it refuses by name without asking the plugin", async () => {
    onDevice("iPhone");
    const ipc = plugin({ write: () => ({ text: "x" }) });
    await expect(handwriting.run(host())).rejects.toMatchObject({
      name: "InkRefused",
      code: "notHere",
    });
    expect(ipc.calls).toEqual([]);
  });
});

describe("what the shell keeps of a box that has gone", () => {
  /** jsdom has no clipboard; this stand-in is the only one a test touches. */
  function clipboard(writeText: (text: string) => Promise<void>): void {
    Object.defineProperty(navigator, "clipboard", {
      configurable: true,
      value: { writeText },
    });
  }

  const wordsBox = () =>
    screen.getByRole("textbox", {
      name: "Your handwriting",
    }) as HTMLTextAreaElement;

  it("draws nothing while nothing is left", () => {
    render(<LeftInkAlerts />);
    expect(screen.queryByTestId("ink-left")).toBeNull();
  });

  it("shows the words, read-only, and Copy hands them to the clipboard", async () => {
    const writeText = vi.fn(async (_: string) => {});
    clipboard(writeText);
    render(<LeftInkAlerts />);
    act(() => leaveInk({ words: "on paper" }));
    expect(wordsBox().value).toBe("on paper");
    expect(wordsBox().readOnly).toBe(true);
    fireEvent.click(screen.getByRole("button", { name: "Copy" }));
    expect(await screen.findByText("Copied.")).toBeTruthy();
    expect(writeText.mock.calls).toEqual([["on paper"]]);
    // Only the person's own Close ends the one copy there is.
    expect(wordsBox().value).toBe("on paper");
  });

  it("says when the clipboard refuses, and the words stay to select", async () => {
    clipboard(async () => {
      throw new Error("clipboard denied");
    });
    render(<LeftInkAlerts />);
    act(() => leaveInk({ words: "on paper" }));
    fireEvent.click(screen.getByRole("button", { name: "Copy" }));
    expect(await screen.findByText(/clipboard denied/)).toBeTruthy();
    expect(screen.queryByText("Copied.")).toBeNull();
    expect(wordsBox().value).toBe("on paper");
  });

  it("says what it was told, with no words to copy", () => {
    render(<LeftInkAlerts />);
    act(() => leaveInk({ says: "The picture stays on this iPad." }));
    const left = screen.getByTestId("ink-left");
    expect(left.textContent).toContain("Your handwriting needs a look");
    expect(left.textContent).toContain("The picture stays on this iPad.");
    expect(within(left).queryByRole("textbox")).toBeNull();
    expect(within(left).queryByRole("button", { name: "Copy" })).toBeNull();
  });

  it("Close ends only its own alert, and the last one ends the block", () => {
    render(<LeftInkAlerts />);
    act(() => {
      leaveInk({ words: "first words" });
      leaveInk({ words: "second words" });
    });
    fireEvent.click(screen.getAllByRole("button", { name: "Close" })[0]);
    expect(wordsBox().value).toBe("second words");
    fireEvent.click(screen.getByRole("button", { name: "Close" }));
    expect(screen.queryByTestId("ink-left")).toBeNull();
    expect(useLeftInk.getState().left).toEqual([]);
  });

  it("Close on the second alert leaves the first", () => {
    render(<LeftInkAlerts />);
    act(() => {
      leaveInk({ words: "first words" });
      leaveInk({ words: "second words" });
    });
    fireEvent.click(screen.getAllByRole("button", { name: "Close" })[1]);
    expect(wordsBox().value).toBe("first words");
  });

  // Two alerts sharing an id would end together, and take the only copy of the
  // words the person had not closed.
  it("an alert added after a Close is ended by its own Close alone", () => {
    render(<LeftInkAlerts />);
    act(() => {
      leaveInk({ words: "first words" });
      leaveInk({ words: "second words" });
    });
    fireEvent.click(screen.getAllByRole("button", { name: "Close" })[0]);
    act(() => leaveInk({ words: "third words" }));
    expect(screen.getAllByRole("button", { name: "Close" })).toHaveLength(2);
    fireEvent.click(screen.getAllByRole("button", { name: "Close" })[0]);
    expect(wordsBox().value).toBe("third words");
  });

  // Only the person's own Close ends the one copy there is: no time does, and
  // no copying does, as a toast's would.
  it("the words stay over time, copied or not", async () => {
    vi.useFakeTimers();
    const writeText = vi.fn(async (_: string) => {});
    clipboard(writeText);
    const day = 24 * 60 * 60 * 1000;
    render(<LeftInkAlerts />);
    act(() => leaveInk({ words: "on paper" }));
    await act(() => vi.advanceTimersByTimeAsync(day));
    expect(wordsBox().value).toBe("on paper");
    fireEvent.click(screen.getByRole("button", { name: "Copy" }));
    await act(() => vi.advanceTimersByTimeAsync(day));
    expect(writeText.mock.calls).toEqual([["on paper"]]);
    expect(wordsBox().value).toBe("on paper");
    expect(useLeftInk.getState().left).toHaveLength(1);
  });

  // iOS WebKit can hold a finger's click back.
  it("Close acts on a finger's lift, with no click", () => {
    render(<LeftInkAlerts />);
    act(() => leaveInk({ words: "on paper" }));
    const close = screen.getByRole("button", { name: "Close" });
    const finger = { pointerType: "touch", isPrimary: true, pointerId: 7 };
    fireEvent.pointerDown(close, finger);
    fireEvent.pointerUp(close, finger);
    expect(screen.queryByTestId("ink-left")).toBeNull();
  });

  // The same held click beside Close, on the only copy of the words: a Copy
  // that waits for it does nothing, while the person believes it copied.
  it("Copy acts on a finger's lift with no click, and once if the click follows", async () => {
    const writeText = vi.fn(async (_: string) => {});
    clipboard(writeText);
    render(<LeftInkAlerts />);
    act(() => leaveInk({ words: "on paper" }));
    const copy = screen.getByRole("button", { name: "Copy" });
    const finger = { pointerType: "touch", isPrimary: true, pointerId: 7 };
    fireEvent.pointerDown(copy, finger);
    fireEvent.pointerUp(copy, finger);
    expect(writeText.mock.calls).toEqual([["on paper"]]);
    expect(await screen.findByText("Copied.")).toBeTruthy();
    fireEvent.click(copy);
    expect(writeText).toHaveBeenCalledTimes(1);
  });
});

describe("the handwriting button", () => {
  it("shows an availability failure as an alert without inserting text", async () => {
    phoneBuild();
    onDevice("iPad");
    mockIPC((cmd) => {
      if (cmd === INK_AVAILABLE) {
        throw new Error("The handwriting service is unavailable.");
      }
      throw new Error(`unexpected command ${cmd}`);
    });
    const target = host();
    render(<HandwritingButton target={target} />);
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain(
      "The handwriting service is unavailable.",
    );
    expect(target.inserted).toEqual([]);
    expect(target.files).toEqual([]);
    expect(screen.queryByRole("button", { name: /write by hand/i })).toBeNull();
  });

  it("shows the plugin's typed availability failure in its own words", async () => {
    phoneBuild();
    onDevice("iPad");
    mockIPC(() => {
      throw NO_RECOGNITION;
    });
    render(<HandwritingButton target={host()} />);
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain(NO_RECOGNITION.message);
    expect(alert.textContent).not.toContain("[object Object]");
  });

  it("is not shown where the ability is not available", async () => {
    phoneBuild();
    onDevice("iPhone");
    plugin({ available: true });
    render(<HandwritingButton target={host()} />);
    // Give a wrongly made availability check every chance to resolve.
    await new Promise((r) => setTimeout(r, 0));
    expect(screen.queryByRole("button", { name: /write by hand/i })).toBeNull();
  });

  it("inserts what was written and never sends", async () => {
    phoneBuild();
    onDevice("iPad");
    plugin({ write: () => ({ text: "on paper" }) });
    const target = host();
    const onSubmit = vi.fn();
    render(
      <form onSubmit={onSubmit}>
        <HandwritingButton target={target} />
      </form>,
    );
    fireEvent.click(
      await screen.findByRole("button", { name: /write by hand/i }),
    );
    await waitFor(() => expect(target.inserted).toEqual(["on paper"]));
    expect(onSubmit).not.toHaveBeenCalled();
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("shows the plugin's refusal as an alert, inserting nothing", async () => {
    phoneBuild();
    onDevice("iPad");
    plugin({
      write: () => {
        throw {
          code: "unsupportedLanguages",
          message: "Handwriting cannot be read in Klingon.",
        };
      },
    });
    const target = host();
    render(<HandwritingButton target={target} />);
    fireEvent.click(
      await screen.findByRole("button", { name: /write by hand/i }),
    );
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain(
      "Handwriting cannot be read in Klingon.",
    );
    expect(target.inserted).toEqual([]);
  });

  // The control's own alert goes with the box, so nothing else would say it.
  it("says a refusal that comes after the box has gone in the shell", async () => {
    phoneBuild();
    onDevice("iPad");
    let refuse: (why: unknown) => void = () => {};
    const ipc = plugin({
      write: () =>
        new Promise((_, no) => {
          refuse = no;
        }),
    });
    const target = host();
    const view = render(<HandwritingButton target={target} />);
    render(<LeftInkAlerts />);
    fireEvent.click(
      await screen.findByRole("button", { name: /write by hand/i }),
    );
    await waitFor(() =>
      expect(ipc.calls.map((c) => c.cmd)).toContain(INK_WRITE),
    );
    view.unmount();
    await act(async () => {
      refuse({
        code: "unsupportedLanguages",
        message: "Handwriting cannot be read in Klingon.",
      });
    });
    const left = await screen.findByTestId("ink-left");
    expect(left.textContent).toContain(
      "Handwriting cannot be read in Klingon.",
    );
    expect(target.inserted).toEqual([]);
  });

  // The setting says only where a keep switch starts, so a host with no switch
  // to start must not be stopped by a setting that is missing.
  it("reads no setting for a host that takes no files, and opens the pad", async () => {
    phoneBuild();
    onDevice("iPad");
    const ipc = plugin({ write: () => ({ text: "on paper" }) });
    const readKeepInk = vi.fn(async () => {
      throw new Error("settings declare no `input.handwriting`");
    });
    const target = host();
    render(
      <HandwritingButton
        target={target}
        takesFiles={false}
        readKeepInk={readKeepInk}
      />,
    );
    fireEvent.click(
      await screen.findByRole("button", { name: /write by hand/i }),
    );
    await waitFor(() => expect(target.inserted).toEqual(["on paper"]));
    expect(readKeepInk).not.toHaveBeenCalled();
    expect(
      ipc.calls.filter((c) => c.cmd === INK_WRITE).map((c) => c.args),
    ).toEqual([{ keepInk: false, takesFiles: false }]);
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("starts the switch at the setting for a host that takes files", async () => {
    phoneBuild();
    onDevice("iPad");
    const ipc = plugin({ write: () => ({ text: "on paper" }) });
    const target = host();
    render(
      <HandwritingButton
        target={target}
        takesFiles
        readKeepInk={async () => true}
      />,
    );
    fireEvent.click(
      await screen.findByRole("button", { name: /write by hand/i }),
    );
    await waitFor(() => expect(target.inserted).toEqual(["on paper"]));
    expect(
      ipc.calls.filter((c) => c.cmd === INK_WRITE).map((c) => c.args),
    ).toEqual([{ keepInk: true, takesFiles: true }]);
  });

  // A pad opened now could only write to nowhere, and take the screen to do it.
  it("opens no pad for a box gone before the setting read returns", async () => {
    phoneBuild();
    onDevice("iPad");
    const ipc = plugin({ write: () => ({ text: "on paper" }) });
    let answer: (keep: boolean) => void = () => {};
    const target = host();
    const view = render(
      <HandwritingButton
        target={target}
        takesFiles
        readKeepInk={() =>
          new Promise((resolve) => {
            answer = resolve;
          })
        }
      />,
    );
    render(<LeftInkAlerts />);
    fireEvent.click(
      await screen.findByRole("button", { name: /write by hand/i }),
    );
    view.unmount();
    await act(async () => {
      answer(false);
      await new Promise((resolve) => setTimeout(resolve, 0));
    });
    expect(ipc.calls.map((c) => c.cmd)).not.toContain(INK_WRITE);
    expect(target.inserted).toEqual([]);
    expect(screen.queryByTestId("ink-left")).toBeNull();
  });

  // The person pressed the pen and no pad came: with the control gone, nothing
  // else would say why.
  it("says a refused setting read that comes after the box has gone in the shell", async () => {
    phoneBuild();
    onDevice("iPad");
    const ipc = plugin({ write: () => ({ text: "on paper" }) });
    let refuse: (why: unknown) => void = () => {};
    const target = host();
    const view = render(
      <HandwritingButton
        target={target}
        takesFiles
        readKeepInk={() =>
          new Promise<boolean>((_, no) => {
            refuse = no;
          })
        }
      />,
    );
    render(<LeftInkAlerts />);
    fireEvent.click(
      await screen.findByRole("button", { name: /write by hand/i }),
    );
    view.unmount();
    await act(async () => {
      refuse(new Error("settings declare no `input.handwriting`"));
    });
    const left = await screen.findByTestId("ink-left");
    expect(left.textContent).toContain(
      "Handwriting did not open: settings declare no `input.handwriting`",
    );
    expect(useLeftInk.getState().left).toHaveLength(1);
    expect(ipc.calls.map((c) => c.cmd)).not.toContain(INK_WRITE);
    expect(target.inserted).toEqual([]);
  });

  // The setting read is the app's own client, as the Composer hands it in:
  // what the desktop answers is refused there, and the person must hear why.
  describe("with the setting read by Hylla's own client", () => {
    /** The plugin and the desktop's setting answer, and what each was asked. */
    function desktopAnswering(
      setting: unknown,
    ): { cmd: string; args: unknown }[] {
      const asked: { cmd: string; args: unknown }[] = [];
      mockIPC((cmd, args) => {
        asked.push({ cmd, args });
        if (cmd === INK_AVAILABLE) return true;
        if (cmd === "hylla_handwriting_settings") return setting;
        if (cmd === INK_WRITE) return { text: "on paper" };
        throw new Error(`unexpected command ${cmd}`);
      });
      return asked;
    }

    /** The button as the Composer mounts it for a box that takes files. */
    function renderAsComposer(target: InkTarget): void {
      const client = createHyllaClient({ transport: { kind: "tauri" } });
      render(
        <HandwritingButton
          target={target}
          takesFiles
          // The reader the Composer hands in, so a change there is seen here.
          readKeepInk={() => readKeepInk(client)}
        />,
      );
    }

    it.each([
      [{ keep_ink: "false" }],
      [{}],
      [null],
    ])("a malformed answer %j opens no pad and says why", async (setting) => {
      phoneBuild();
      onDevice("iPad");
      const asked = desktopAnswering(setting);
      const target = host();
      renderAsComposer(target);
      fireEvent.click(
        await screen.findByRole("button", { name: /write by hand/i }),
      );
      const alert = await screen.findByRole("alert");
      expect(alert.textContent).toContain("Handwriting did not open");
      expect(alert.textContent).toContain(
        `input.handwriting came back as ${JSON.stringify(setting)}, not {keep_ink: true or false}`,
      );
      // No default stands in for the setting: the pad never opens.
      expect(asked.map((c) => c.cmd)).not.toContain(INK_WRITE);
      expect(target.inserted).toEqual([]);
      // Still there to press again, once the setting is put right.
      expect(
        screen.getByRole("button", { name: /write by hand/i }),
      ).toBeTruthy();
    });

    // The control: the same route with a declared setting opens the pad. The
    // setting is on, against the switch's default off, so a reader that drops
    // what it read is seen.
    it("a declared answer opens the pad with the switch where it says", async () => {
      phoneBuild();
      onDevice("iPad");
      const asked = desktopAnswering({ keep_ink: true });
      const target = host();
      renderAsComposer(target);
      fireEvent.click(
        await screen.findByRole("button", { name: /write by hand/i }),
      );
      await waitFor(() => expect(target.inserted).toEqual(["on paper"]));
      expect(asked.map((c) => c.cmd)).toEqual([
        INK_AVAILABLE,
        "hylla_handwriting_settings",
        INK_WRITE,
      ]);
      expect(
        asked.filter((c) => c.cmd === INK_WRITE).map((c) => c.args),
      ).toEqual([{ keepInk: true, takesFiles: true }]);
      expect(screen.queryByRole("alert")).toBeNull();
    });
  });
});

describe("reading a kept picture", () => {
  const PATH = "/data/ink/kept-1.png";
  const BYTES = Uint8Array.from([0x89, 0x50, 0x4e, 0x47, 1, 2, 3]);

  /** The plugin serving `BYTES` at `PATH`, and what it was asked. */
  function keptOnTheIpad(): { cmd: string; args: unknown }[] {
    const asked: { cmd: string; args: unknown }[] = [];
    mockIPC((cmd, args) => {
      asked.push({ cmd, args });
      if (cmd === INK_READ) return BYTES.slice().buffer;
      throw new Error(`unexpected command ${cmd}`);
    });
    return asked;
  }

  it("hashes the bytes it read, as the desktop's save must answer", async () => {
    const asked = keptOnTheIpad();
    const kept = await readKeptInk(PATH);
    expect(kept.sha256).toBe(createHash("sha256").update(BYTES).digest("hex"));
    expect(kept.blob.size).toBe(BYTES.byteLength);
    expect(kept.blob.type).toBe("image/png");
    expect(asked).toEqual([{ cmd: INK_READ, args: { path: PATH } }]);
  });

  // The hash is what later lets the iPad's copy go. Without one the picture
  // must not go on as if it could be checked.
  it("refuses, in words, a webview that cannot hash the bytes", async () => {
    const asked = keptOnTheIpad();
    const real = globalThis.crypto;
    vi.stubGlobal("crypto", {
      getRandomValues: real.getRandomValues.bind(real),
    });
    const read = readKeptInk(PATH);
    await expect(read).rejects.toBeInstanceOf(InkRefused);
    await expect(read).rejects.toMatchObject({
      code: "noHash",
      message:
        "Hylla could not check the picture: this webview has no crypto.subtle, so these bytes cannot be checked",
    });
    // Read once, and the iPad's copy is never let go on a picture not checked.
    expect(asked).toEqual([{ cmd: INK_READ, args: { path: PATH } }]);
    expect(asked.map((a) => a.cmd)).not.toContain(INK_DISCARD);
  });
});
