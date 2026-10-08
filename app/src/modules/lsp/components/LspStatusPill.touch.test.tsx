// @vitest-environment jsdom

import { usePreferencesStore } from "@/modules/settings/preferences";
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { useLspRuntimeStore } from "../lib/runtimeStore";
import { LspStatusPill } from "./LspStatusPill";

/** Reads the one size that keeps 44 pt on the glass at every page zoom. */
const touchSized = (el: Element) =>
  (el.getAttribute("class") ?? "")
    .split(/\s+/)
    .some((c) => /^(?:min-)?(?:h|size)-\(--touch-target\)$/.test(c));

/** The rem a Tailwind text class asks for, on the element or above it. */
function drawnRem(el: Element | null): number | null {
  for (let at = el; at !== null; at = at.parentElement) {
    for (const c of (at.getAttribute("class") ?? "").split(/\s+/)) {
      const m = /^text-\[([\d.]+)rem\]$/.exec(c);
      if (m) return Number(m[1]);
    }
  }
  return null;
}

/** The desktop answers whether the server is on its PATH. */
function serverFound(found: boolean): void {
  mockIPC((cmd) => {
    if (cmd === "lsp_detect") return found ? "/usr/local/bin/tsc" : null;
    throw new Error(`unexpected IPC command: ${cmd}`);
  });
}

afterEach(() => {
  cleanup();
  clearMocks();
  vi.unstubAllEnvs();
  useLspRuntimeStore.setState({ detected: {}, unserved: {} });
  usePreferencesStore.setState({ lspActivation: {} });
});

/** The pill's two controls: what it offers, and putting the offer away. */
async function pill(offer: RegExp) {
  render(<LspStatusPill filePath="/w/a.ts" />);
  return {
    offer: await screen.findByRole("button", { name: offer }),
    dismiss: screen.getByRole("button", { name: /dismiss/i }),
  };
}

describe("the language server's offer", () => {
  it("is a finger's size on the phone, its Dismiss too", async () => {
    vi.stubEnv("MODE", "mobile");
    serverFound(true);
    const { offer, dismiss } = await pill(/enable typescript lsp/i);
    expect({ offer: touchSized(offer), dismiss: touchSized(dismiss) }).toEqual({
      offer: true,
      dismiss: true,
    });
  });

  it("is a finger's size on the phone when it asks for an install", async () => {
    vi.stubEnv("MODE", "mobile");
    serverFound(false);
    const { offer, dismiss } = await pill(/install typescript lsp/i);
    expect({ offer: touchSized(offer), dismiss: touchSized(dismiss) }).toEqual({
      offer: true,
      dismiss: true,
    });
  });

  it("reads at body size on the phone, and the status bar's on the desktop", async () => {
    vi.stubEnv("MODE", "mobile");
    serverFound(true);
    const phone = drawnRem((await pill(/enable typescript lsp/i)).offer);
    cleanup();
    vi.stubEnv("MODE", "development");
    const desk = drawnRem((await pill(/enable typescript lsp/i)).offer);
    expect({ phone, desk }).toEqual({ phone: 0.8125, desk: 0.65625 });
  });

  // A file with its server turned on and none running drew no pill at all, so
  // a person saw nothing wrong and had nothing to press.
  it("when turned on yet not serving this file, says why and offers Restart", async () => {
    vi.stubEnv("MODE", "development");
    serverFound(true);
    usePreferencesStore.setState({ lspActivation: { typescript: "enabled" } });
    const why =
      "Hylla can't start the TypeScript language server for this file because its project folder isn't open: /w. Open a terminal in that folder, then press Restart.";
    const details = "cwd is outside the authorized workspace: /w";
    useLspRuntimeStore.getState().setUnserved("/w/a.ts", why, details);
    render(<LspStatusPill filePath="/w/a.ts" />);
    fireEvent.click(
      await screen.findByRole("button", { name: /typescript lsp/i }),
    );
    const said = await screen.findByText(why);
    expect(said.parentElement?.textContent).toMatch(
      /^No TypeScript language server for this file/,
    );
    expect(screen.getByRole("button", { name: /restart/i })).toBeTruthy();
    // The desktop's own words wait, folded, under Details.
    const fold = screen.getByText("Details").closest("details");
    expect({
      open: fold?.open,
      raw: fold?.textContent?.includes(details),
    }).toEqual({ open: false, raw: true });
  });

  it("shows no Details fold when there is nothing more to say", async () => {
    vi.stubEnv("MODE", "development");
    serverFound(true);
    usePreferencesStore.setState({ lspActivation: { typescript: "enabled" } });
    useLspRuntimeStore
      .getState()
      .setUnserved("/w/a.ts", "Hylla found no tsc on your PATH.");
    render(<LspStatusPill filePath="/w/a.ts" />);
    fireEvent.click(
      await screen.findByRole("button", { name: /typescript lsp/i }),
    );
    await screen.findByText("Hylla found no tsc on your PATH.");
    expect(screen.queryByText("Details")).toBeNull();
  });

  it("keeps the desktop's size where a pointer uses it", async () => {
    vi.stubEnv("MODE", "development");
    serverFound(true);
    const { offer, dismiss } = await pill(/enable typescript lsp/i);
    expect([touchSized(offer), touchSized(dismiss)]).toEqual([false, false]);
  });
});
