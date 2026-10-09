// @vitest-environment jsdom
import { act, cleanup, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const FALLBACK = '"JetBrains Mono", SFMono-Regular, Menlo, monospace';

/** WebKit as measured: only an installed face loads as `local()`. */
let installed: string[] = [];
let release: () => void = () => {};

beforeEach(() => {
  vi.resetModules();
  installed = ["Hack Nerd Font"];
  // Detection waits on this gate, so a test can look before it settles.
  const gate = new Promise<void>((r) => {
    release = r;
  });
  vi.stubGlobal(
    "FontFace",
    class {
      private readonly src: string;
      constructor(_f: string, src: string) {
        this.src = src;
      }
      async load() {
        await gate;
        const name = /local\("(.+)"\)/.exec(this.src)?.[1] ?? "";
        if (!installed.includes(name)) throw new Error(`no ${name}`);
        return this;
      }
    },
  );
  const root = document.documentElement.style;
  for (const v of [
    "--code-font-family",
    "--code-font-weight",
    "--code-font-weight-bold",
    "--terminal-font-family",
    "--terminal-font-weight",
    "--terminal-font-weight-bold",
  ]) {
    root.removeProperty(v);
  }
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

const root = (name: string) =>
  document.documentElement.style.getPropertyValue(name);

async function load() {
  const { usePreferencesStore } = await import("./preferences");
  const { useApplyFonts } = await import("./useApplyFonts");
  return { usePreferencesStore, useApplyFonts };
}

describe("the font variables each window writes", () => {
  it("a blank Code font is written only once detection has settled, as the installed face", async () => {
    const { usePreferencesStore, useApplyFonts } = await load();
    usePreferencesStore.setState({ codeFontFamily: "" });
    renderHook(() => useApplyFonts());
    expect(root("--code-font-family")).toBe("");
    await act(async () => {
      release();
      await new Promise((r) => setTimeout(r, 0));
    });
    expect(root("--code-font-family")).toBe(`"Hack Nerd Font", ${FALLBACK}`);
  });

  it("the General code weight reaches every code surface", async () => {
    const { usePreferencesStore, useApplyFonts } = await load();
    release();
    usePreferencesStore.setState({ codeFontWeight: "300" });
    renderHook(() => useApplyFonts());
    expect(root("--code-font-weight")).toBe("300");
    act(() => usePreferencesStore.setState({ codeFontWeight: "bold" }));
    expect(root("--code-font-weight")).toBe("bold");
  });

  it("bold code is the chosen weight + 300 until a bold weight is set", async () => {
    const { usePreferencesStore, useApplyFonts } = await load();
    release();
    usePreferencesStore.setState({
      codeFontWeight: "300",
      codeFontBoldWeight: "auto",
    });
    renderHook(() => useApplyFonts());
    expect(root("--code-font-weight-bold")).toBe("600");
    act(() => usePreferencesStore.setState({ codeFontBoldWeight: "500" }));
    expect(root("--code-font-weight-bold")).toBe("500");
  });

  it("the terminal's chrome and input line take the terminal's weights, after its switch", async () => {
    const { usePreferencesStore, useApplyFonts } = await load();
    release();
    usePreferencesStore.setState({
      codeFontWeight: "300",
      codeFontBoldWeight: "auto",
      terminalFontOverride: false,
      terminalFontWeight: "500",
      terminalFontBoldWeight: "900",
    });
    renderHook(() => useApplyFonts());
    expect(root("--terminal-font-weight")).toBe("300");
    expect(root("--terminal-font-weight-bold")).toBe("600");
    act(() => usePreferencesStore.setState({ terminalFontOverride: true }));
    expect(root("--terminal-font-weight")).toBe("500");
    expect(root("--terminal-font-weight-bold")).toBe("900");
  });

  it("the terminal's chrome takes the terminal's face: its own while the switch is on, else the Code font", async () => {
    const { usePreferencesStore, useApplyFonts } = await load();
    release();
    usePreferencesStore.setState({
      codeFontFamily: "Fira Code",
      terminalFontOverride: true,
      terminalFontFamily: "IosevkaTerm Nerd Font Mono",
    });
    renderHook(() => useApplyFonts());
    expect(root("--terminal-font-family")).toBe(
      `"IosevkaTerm Nerd Font Mono", ${FALLBACK}`,
    );
    act(() => usePreferencesStore.setState({ terminalFontOverride: false }));
    expect(root("--terminal-font-family")).toBe(`"Fira Code", ${FALLBACK}`);
  });
});
