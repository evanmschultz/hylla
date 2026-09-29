// @vitest-environment jsdom

/**
 * The settings SECTIONS, rendered for real and judged by axe in jsdom: the
 * names and roles of every switch, dropdown and field a person meets in
 * Settings. `frontend-unit` runs this on every push, so hosted CI sees a
 * nameless control here, not only the §2.1 gate's Playwright scans.
 *
 * Native commands answer through Tauri's own IPC mock with empty or absent
 * rows. What this may claim: how each section's MARKUP announces itself.
 * Contrast, target size and focus rendering need a browser and are judged
 * by `tests/e2e/a11y-settings.spec.ts`.
 */

import { act, cleanup, render } from "@testing-library/react";
import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import type * as React from "react";
import {
  afterEach,
  beforeAll,
  beforeEach,
  describe,
  expect,
  it,
  vi,
} from "vitest";
import { judge } from "@/a11y.test-support";
import { ThemeProvider } from "@/modules/theme";

vi.mock("@/lib/appStore", () => ({
  appStore: () => ({
    async get() {
      return undefined;
    },
    async set() {},
    async save() {},
    async entries() {
      return [];
    },
  }),
}));

/** Every native read answers empty; anything else resolves with nothing. */
function answer(cmd: string): unknown {
  if (cmd === "plugin:autostart|is_enabled") return false;
  if (cmd === "plugin:app|name") return "Hylla";
  if (cmd === "plugin:app|version") return "0.0.0";
  if (cmd === "plugin:os|arch") return "aarch64";
  if (cmd === "plugin:os|platform") return "macos";
  if (cmd.includes("_list")) return [];
  return null;
}

beforeAll(() => {
  // jsdom lacks these; Radix Select and Slider call them.
  Element.prototype.scrollIntoView = () => {};
  Element.prototype.hasPointerCapture = () => false;
  globalThis.ResizeObserver ??= class {
    observe() {}
    unobserve() {}
    disconnect() {}
  } as unknown as typeof ResizeObserver;
});

beforeEach(() => {
  mockWindows("settings");
  mockIPC((cmd) => answer(cmd), { shouldMockEvents: true });
});

afterEach(async () => {
  cleanup();
  // Unmounting unlistens asynchronously; the mocks it calls must still exist.
  await new Promise((r) => setTimeout(r, 0));
  clearMocks();
});

/** Each section, and the fewest controls it draws once its reads settle. */
const SECTIONS: readonly [
  string,
  () => Promise<React.ComponentType>,
  number,
][] = [
  [
    "General",
    async () => (await import("./sections/GeneralSection")).GeneralSection,
    10,
  ],
  [
    "Editor",
    async () => (await import("./sections/EditorSection")).EditorSection,
    5,
  ],
  [
    "Themes",
    async () => (await import("./sections/ThemesSection")).ThemesSection,
    5,
  ],
  [
    "Shortcuts",
    async () => (await import("./sections/ShortcutsSection")).ShortcutsSection,
    5,
  ],
  [
    "Models",
    async () => (await import("./sections/ModelsSection")).ModelsSection,
    3,
  ],
  [
    "About",
    async () => (await import("./sections/AboutSection")).AboutSection,
    1,
  ],
];

const CONTROLS =
  'button, input, select, textarea, [role="switch"], [role="combobox"], [role="slider"]';

describe("settings sections, rendered for real", () => {
  for (const [name, load, min] of SECTIONS) {
    it(`${name}: every control has a name and a valid role`, async () => {
      const Section = await load();
      const { container } = render(
        <ThemeProvider>
          <Section />
        </ThemeProvider>,
      );
      // The section's own reads settle before it is judged.
      await act(async () => {
        await new Promise((r) => setTimeout(r, 0));
      });
      // A section that drew only its loading line judged nothing.
      expect(
        container.querySelectorAll(CONTROLS).length,
        `${name} drew no controls`,
      ).toBeGreaterThanOrEqual(min);
      await judge(container);
    });
  }
});
