// @vitest-environment jsdom

import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { useLspRuntimeStore } from "../lib/runtimeStore";
import { LspStatusPill } from "./LspStatusPill";

/** Reads the one size that keeps 44 pt on the glass at every page zoom. */
const touchSized = (el: Element) =>
  (el.getAttribute("class") ?? "")
    .split(/\s+/)
    .some((c) => /^(?:min-)?(?:h|size)-\(--touch-target\)$/.test(c));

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
  useLspRuntimeStore.setState({ detected: {} });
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

  it("keeps the desktop's size where a pointer uses it", async () => {
    vi.stubEnv("MODE", "development");
    serverFound(true);
    const { offer, dismiss } = await pill(/enable typescript lsp/i);
    expect([touchSized(offer), touchSized(dismiss)]).toEqual([false, false]);
  });
});
