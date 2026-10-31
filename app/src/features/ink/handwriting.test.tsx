// @vitest-environment jsdom

import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
  handwriting,
  INK_AVAILABLE,
  INK_WRITE,
  type InkTarget,
} from "./handwriting";
import { HandwritingButton } from "./HandwritingButton";

await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("main");
});

afterEach(() => {
  cleanup();
  clearMocks();
  vi.unstubAllEnvs();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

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
      [INK_WRITE, { keepInk: false }],
    ]);
    expect(target.files).toEqual([]);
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
    await handwriting.run(target, { keepInk: true });
    expect(ipc.calls.map((c) => c.args)).toEqual([{ keepInk: true }]);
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
});
