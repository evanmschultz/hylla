// @vitest-environment jsdom
import { act, cleanup, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const FALLBACK = 'ui-monospace, "SF Mono", SFMono-Regular, Menlo, monospace';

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
  it("the interface uses the system chain unless the user names a face", async () => {
    const { usePreferencesStore, useApplyFonts } = await load();
    release();
    usePreferencesStore.setState({ uiFontFamily: "" });
    renderHook(() => useApplyFonts());
    expect(root("--ui-font-family")).toBe(
      "system-ui, -apple-system, sans-serif",
    );
    act(() => usePreferencesStore.setState({ uiFontFamily: "Lexend" }));
    expect(root("--ui-font-family")).toBe(
      '"Lexend", system-ui, -apple-system, sans-serif',
    );
  });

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

  it("bold code is the chosen weight plus the bold step, 400 as shipped", async () => {
    const { usePreferencesStore, useApplyFonts } = await load();
    release();
    renderHook(() => useApplyFonts());
    expect(root("--code-font-weight-bold")).toBe("400");
    act(() => usePreferencesStore.setState({ boldStep: 200 }));
    expect(root("--code-font-weight-bold")).toBe("500");
  });

  it("the terminal's chrome and input line take the terminal's weights, after its switch", async () => {
    const { usePreferencesStore, useApplyFonts } = await load();
    release();
    usePreferencesStore.setState({
      codeFontWeight: "300",
      boldStep: 300,
      terminalFontOverride: false,
      terminalFontWeight: "500",
    });
    renderHook(() => useApplyFonts());
    expect(root("--terminal-font-weight")).toBe("300");
    expect(root("--terminal-font-weight-bold")).toBe("600");
    act(() => usePreferencesStore.setState({ terminalFontOverride: true }));
    expect(root("--terminal-font-weight")).toBe("500");
    expect(root("--terminal-font-weight-bold")).toBe("800");
  });

  // DL-598: every role in whole px from the base, and two weights.
  it("writes each text role from the base, and moves them all with it", async () => {
    const { usePreferencesStore, useApplyFonts } = await load();
    release();
    usePreferencesStore.setState({ fontSize: 11 });
    renderHook(() => useApplyFonts());
    const roles = () =>
      ["small", "body", "label", "section", "panel", "page"].map((r) =>
        root(`--fs-${r}`),
      );
    expect(roles()).toEqual(["10px", "11px", "11px", "13px", "14px", "17px"]);
    act(() => usePreferencesStore.setState({ fontSize: 16 }));
    expect(roles()).toEqual(["14px", "16px", "16px", "18px", "21px", "24px"]);
  });

  it("the interface's two weights are the chosen weight and its bold", async () => {
    const { usePreferencesStore, useApplyFonts } = await load();
    release();
    usePreferencesStore.setState({ codeFontWeight: "300", boldStep: 100 });
    renderHook(() => useApplyFonts());
    expect([root("--weight-normal"), root("--weight-bold")]).toEqual([
      "300",
      "400",
    ]);
    act(() =>
      usePreferencesStore.setState({ codeFontWeight: "normal", boldStep: 300 }),
    );
    expect([root("--weight-normal"), root("--weight-bold")]).toEqual([
      "400",
      "700",
    ]);
  });

  it("a surface with its own size gets its own roles; clearing it returns it to General", async () => {
    const { usePreferencesStore, useApplyFonts } = await load();
    release();
    usePreferencesStore.setState({ fontSize: 11, surfaceFontSizes: {} });
    renderHook(() => useApplyFonts());
    const sheet = () =>
      document.getElementById("hylla-surface-fonts")?.textContent ?? "";
    expect(sheet()).toContain('[data-font-surface="board"]{--fs-small:10px;');
    act(() =>
      usePreferencesStore.setState({ surfaceFontSizes: { board: 16 } }),
    );
    expect(sheet()).toContain('[data-font-surface="board"]{--fs-small:14px;');
    // General no longer moves it.
    act(() => usePreferencesStore.setState({ fontSize: 20 }));
    expect(sheet()).toContain('[data-font-surface="board"]{--fs-small:14px;');
    act(() => usePreferencesStore.setState({ surfaceFontSizes: {} }));
    expect(sheet()).toContain('[data-font-surface="board"]{--fs-small:18px;');
    // One sheet per window, however often it is written.
    expect(document.querySelectorAll("#hylla-surface-fonts")).toHaveLength(1);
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
