// @vitest-environment jsdom
import { act, cleanup, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

// A native file drop arrives in window points; at 200% page zoom the point is
// twice the CSS px the drop zones are laid out in.
const prefs = vi.hoisted(() => ({
  editorTheme: "auto",
  backgroundKind: "none",
  backgroundImageId: null,
  backgroundOpacity: 0.5,
  backgroundBlur: 0,
}));
const native = vi.hoisted(() => ({
  drop: null as
    | ((e: {
        payload: {
          type: string;
          position: { x: number; y: number };
          paths: string[];
        };
      }) => void)
    | null,
}));
const invoked = vi.hoisted(() => ({ cmds: [] as string[] }));

vi.mock("@/lib/platform", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/lib/platform")>()),
  IS_WINDOWS: false,
}));
vi.mock("@/modules/settings/preferences", () => ({
  usePreferencesStore: (select: (s: typeof prefs) => unknown) => select(prefs),
}));
vi.mock("@/modules/settings/store", () => ({
  EDITOR_THEME_AUTO: "auto",
  EDITOR_THEME_LABELS: {},
  EDITOR_THEME_MODE: {},
  EDITOR_THEMES: [],
  setThemeId: vi.fn(),
  setBackgroundBlur: vi.fn(),
  setBackgroundImageId: vi.fn(),
  setBackgroundKind: vi.fn(),
  setBackgroundOpacity: vi.fn(),
  setEditorTheme: vi.fn(),
}));
vi.mock("@/modules/theme", () => ({
  useTheme: () => ({
    themeId: "terax-default",
    resolvedMode: "dark",
    customThemes: [],
    customThemeConflicts: [],
    setThemeId: vi.fn(async (id: string) => id),
    refreshThemeAuthority: vi.fn(async () => "terax-default"),
  }),
}));
vi.mock("@/modules/theme/bgImageStore", () => ({
  deleteBgImage: vi.fn(),
  importBgImageFromFile: vi.fn(),
}));
vi.mock("@/modules/workspace", () => ({ currentWorkspaceEnv: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({
  convertFileSrc: vi.fn(),
  invoke: vi.fn(async (cmd: string) => {
    invoked.cmds.push(cmd);
    throw new Error("stop after the target is chosen");
  }),
}));
vi.mock("@tauri-apps/api/webview", () => ({
  getCurrentWebview: () => ({
    onDragDropEvent: async (handler: typeof native.drop) => {
      native.drop = handler;
      return () => {};
    },
  }),
}));
vi.mock("@tauri-apps/api/window", () => ({ getCurrentWindow: vi.fn() }));

import { ThemesSection } from "./ThemesSection";

beforeEach(() => {
  invoked.cmds = [];
  native.drop = null;
  document.documentElement.style.setProperty("--app-zoom", "2");
});
afterEach(() => {
  cleanup();
  document.documentElement.style.removeProperty("--app-zoom");
  vi.restoreAllMocks();
});

async function dropAt(x: number, y: number) {
  await vi.waitFor(() => expect(native.drop).not.toBeNull());
  await act(async () => {
    native.drop?.({
      payload: {
        type: "drop",
        position: { x, y },
        paths: ["/tmp/mine.hylla-theme"],
      },
    });
    await new Promise((r) => setTimeout(r, 0));
  });
}

describe("a file dropped on Themes at 200%", () => {
  beforeEach(() => {
    render(<ThemesSection />);
    const zone = screen.getByRole("button", {
      name: "Drop a .hylla-theme here or choose a file",
    });
    // Laid out at CSS px 100..200 on both axes.
    vi.spyOn(zone, "getBoundingClientRect").mockReturnValue({
      left: 100,
      right: 200,
      top: 100,
      bottom: 200,
      x: 100,
      y: 100,
      width: 100,
      height: 100,
      toJSON: () => ({}),
    });
  });

  it("lands on the zone under the cursor", async () => {
    // Window point (300, 300) is CSS px (150, 150): inside the zone.
    await dropAt(300, 300);
    expect(invoked.cmds).toContain("fs_stat");
  });

  it("does not land on a zone the cursor is not over", async () => {
    // Window point (150, 150) is CSS px (75, 75): outside it, though the raw
    // point is inside.
    await dropAt(150, 150);
    expect(invoked.cmds).not.toContain("fs_stat");
  });
});
