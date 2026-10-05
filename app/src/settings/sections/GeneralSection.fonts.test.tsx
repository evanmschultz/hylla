// @vitest-environment jsdom

import { act, cleanup, render, screen } from "@testing-library/react";
import {
  afterEach,
  beforeAll,
  beforeEach,
  describe,
  expect,
  it,
  vi,
} from "vitest";

/** Every settings write, as the desktop host receives it. */
const ipc = vi.hoisted(() => ({
  calls: [] as { cmd: string; args: Record<string, unknown> }[],
}));
vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(async (cmd: string, args: Record<string, unknown>) => {
    ipc.calls.push({ cmd, args });
    return [];
  }),
}));
vi.mock("@tauri-apps/api/event", () => ({
  emit: vi.fn(async () => {}),
  listen: vi.fn(async () => () => {}),
}));
vi.mock("@tauri-apps/plugin-autostart", () => ({
  enable: vi.fn(async () => {}),
  disable: vi.fn(async () => {}),
  isEnabled: vi.fn(async () => false),
}));
vi.mock("@/modules/theme", () => ({
  useTheme: () => ({ mode: "system", setMode: () => {} }),
}));
vi.mock("./UpdatesSettings", () => ({ UpdatesSettings: () => null }));
vi.mock("./ReplayRingSetting", () => ({ ReplayRingSetting: () => null }));
vi.mock("@/mobile/UnlockWithSetting", () => ({
  UnlockWithSetting: () => null,
}));

import { usePreferencesStore } from "@/modules/settings/preferences";
import { GeneralSection } from "./GeneralSection";

beforeAll(() => {
  globalThis.ResizeObserver ??= class {
    observe() {}
    unobserve() {}
    disconnect() {}
  };
});

beforeEach(() => {
  ipc.calls = [];
  usePreferencesStore.setState({
    terminalFontOverride: true,
    terminalFontNotice: false,
    codeFontWeight: "normal",
  });
});

afterEach(() => {
  cleanup();
});

const noticeWrites = () =>
  ipc.calls.filter(
    (c) =>
      c.cmd === "hylla_app_store_set" && c.args.key === "terminalFontNotice",
  );

describe("the note that the font update turned the terminal's own font on", () => {
  it("says what happened and how to undo it, and is cleared so it shows once", async () => {
    usePreferencesStore.setState({ terminalFontNotice: true });
    await act(async () => {
      render(<GeneralSection />);
    });
    const note = screen.getByRole("status", { name: /font update/i });
    expect(note.textContent).toMatch(/Own font for the terminal/);
    expect(note.textContent).toMatch(/turn it off/i);
    expect(noticeWrites()).toEqual([
      {
        cmd: "hylla_app_store_set",
        args: { store: "settings", key: "terminalFontNotice", value: false },
      },
    ]);
  });

  it("is not shown once said", async () => {
    await act(async () => {
      render(<GeneralSection />);
    });
    expect(screen.queryByRole("status", { name: /font update/i })).toBeNull();
    expect(noticeWrites()).toEqual([]);
  });
});

describe("the General code weight", () => {
  it("is offered under Fonts, Thin to Bold, showing the saved weight", async () => {
    usePreferencesStore.setState({ codeFontWeight: "300" });
    await act(async () => {
      render(<GeneralSection />);
    });
    const select = screen.getByRole("combobox", { name: "Code font weight" });
    expect(select.textContent).toMatch(/Light/);
  });
});
