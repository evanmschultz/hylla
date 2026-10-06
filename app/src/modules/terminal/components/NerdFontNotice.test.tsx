// @vitest-environment jsdom

import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { NERD_NOTICE_KEY, NerdFontNotice } from "./NerdFontNotice";

beforeEach(() => {
  // Node's flag-gated `localStorage` global shadows jsdom's with undefined.
  const items = new Map<string, string>();
  vi.stubGlobal("localStorage", {
    getItem: (k: string) => items.get(k) ?? null,
    setItem: (k: string, v: string) => void items.set(k, v),
    removeItem: (k: string) => void items.delete(k),
    clear: () => items.clear(),
  });
});

afterEach(() => {
  cleanup();
  vi.unstubAllEnvs();
  vi.unstubAllGlobals();
});

/** A FontFace whose `local()` load succeeds only for `installed`. */
function fontFaces(installed: string[]) {
  vi.stubGlobal(
    "FontFace",
    class {
      constructor(
        _family: string,
        private readonly src: string,
      ) {}
      load() {
        return installed.some((f) => this.src.includes(f))
          ? Promise.resolve(this)
          : Promise.reject(new DOMException("absent", "NetworkError"));
      }
    },
  );
}

describe("NerdFontNotice", () => {
  it("nerd_font_notice_shows_on_a_phone_without_the_font", async () => {
    vi.stubEnv("MODE", "mobile");
    fontFaces([]);
    render(<NerdFontNotice />);
    const note = await screen.findByRole("status", { name: "Prompt icons" });
    expect(note.textContent).toMatch(/Nerd Font/);
    fireEvent.click(screen.getByRole("button", { name: "Dismiss" }));
    expect(screen.queryByRole("status", { name: "Prompt icons" })).toBeNull();
    expect(localStorage.getItem(NERD_NOTICE_KEY)).toBe("dismissed");
  });

  // Phone only, so its one button is sized for a finger: 44 pt at any zoom.
  it("nerd_font_notice_dismiss_is_finger_size", async () => {
    vi.stubEnv("MODE", "mobile");
    fontFaces([]);
    render(<NerdFontNotice />);
    await screen.findByRole("status", { name: "Prompt icons" });
    const dismiss = screen.getByRole("button", { name: "Dismiss" });
    expect(dismiss.className.split(/\s+/)).toContain("h-(--touch-target)");
  });

  it("nerd_font_notice_stays_hidden_when_a_nerd_font_loads", async () => {
    vi.stubEnv("MODE", "mobile");
    fontFaces(["MesloLGS NF"]);
    render(<NerdFontNotice />);
    await new Promise((r) => setTimeout(r, 0));
    expect(screen.queryByRole("status", { name: "Prompt icons" })).toBeNull();
  });

  it("nerd_font_notice_never_shows_on_the_desktop_build", async () => {
    fontFaces([]);
    render(<NerdFontNotice />);
    await new Promise((r) => setTimeout(r, 0));
    expect(screen.queryByRole("status", { name: "Prompt icons" })).toBeNull();
  });

  it("nerd_font_notice_stays_dismissed", async () => {
    vi.stubEnv("MODE", "mobile");
    fontFaces([]);
    localStorage.setItem(NERD_NOTICE_KEY, "dismissed");
    render(<NerdFontNotice />);
    await new Promise((r) => setTimeout(r, 0));
    expect(screen.queryByRole("status", { name: "Prompt icons" })).toBeNull();
  });
});
