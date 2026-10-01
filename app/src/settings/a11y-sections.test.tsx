// @vitest-environment jsdom

/**
 * The settings SECTIONS, rendered for real and judged by axe in jsdom: the
 * names and roles of every switch, dropdown and field a person meets in
 * Settings. `frontend-unit` runs this on every push, so hosted CI sees a
 * nameless control here, not only the §2.1 gate's Playwright scans.
 *
 * Native commands answer through Tauri's own IPC mock with empty or absent
 * rows. What this may claim: how each section's MARKUP announces itself.
 * Agents is judged although this build hides its tab: it comes back with the
 * in-app chat, and its forms should arrive named.
 * Contrast, target size and focus rendering need a browser and are judged
 * by `tests/e2e/a11y-settings.spec.ts`.
 */

import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
} from "@testing-library/react";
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
import type { TrustedPath } from "@/lib/hylla";
import { ThemeProvider } from "@/modules/theme";
import shippedNotices from "../../../crates/hylla-settings/seed/notices.json";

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

/**
 * Every native read answers empty or with its shipped defaults; anything else
 * resolves with nothing.
 */
function answer(cmd: string): unknown {
  // No Notices row yet: the desktop answers with the seed it ships.
  if (cmd === "hylla_notices_get") {
    return { notices: null, shipped: shippedNotices };
  }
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

const TRUSTED: TrustedPath[] = [
  {
    path: "/Users/me/code/hylla",
    kind: "repo",
    decision: "trusted",
    decided_at: 1_790_000_000,
  },
  {
    path: "/Users/me/Downloads",
    kind: "dir",
    decision: "denied",
    decided_at: 1_790_000_100,
  },
];

type Section = {
  name: string;
  load: () => Promise<React.ComponentType>;
  /** The fewest controls it draws once its reads settle. */
  min: number;
  /** Buttons that open a form, each pressed in turn and the form judged. */
  opens?: readonly string[];
};

const SECTIONS: readonly Section[] = [
  {
    name: "General",
    load: async () =>
      (await import("./sections/GeneralSection")).GeneralSection,
    min: 20,
  },
  {
    name: "Editor",
    load: async () => (await import("./sections/EditorSection")).EditorSection,
    min: 5,
    opens: ["Add custom server"],
  },
  {
    name: "Themes",
    load: async () => (await import("./sections/ThemesSection")).ThemesSection,
    min: 5,
  },
  {
    name: "Shortcuts",
    load: async () =>
      (await import("./sections/ShortcutsSection")).ShortcutsSection,
    min: 5,
  },
  {
    name: "Models",
    load: async () => (await import("./sections/ModelsSection")).ModelsSection,
    min: 2,
    opens: ["Declare route", "Add algo"],
  },
  {
    name: "Agents",
    load: async () => (await import("./sections/AgentsSection")).AgentsSection,
    min: 1,
    opens: ["New agent", "New snippet"],
  },
  {
    name: "Harnesses",
    load: async () =>
      (await import("./sections/HarnessSection")).HarnessSection,
    min: 1,
    opens: ["New profile"],
  },
  {
    name: "Prompts",
    load: async () =>
      (await import("./sections/PromptTemplatesSection"))
        .PromptTemplatesSection,
    min: 1,
    opens: ["New template"],
  },
  {
    name: "Trusted folders",
    load: async () => {
      const { TrustedFoldersSection } = await import(
        "./sections/TrustedFoldersSection"
      );
      // Both decisions, so both labels and every Remove button are judged.
      const client = {
        trustList: async () => ({ items: TRUSTED, truncated: false }),
        trustRevoke: async () => true,
        // Both file decisions too, for the same reason.
        fileTrustList: async () => [
          {
            path: "/w/papers/paper.pdf",
            decision: "trusted" as const,
            decided_at: 1_790_000_000,
          },
          {
            path: "/w/inbox/scan.pdf",
            decision: "denied" as const,
            decided_at: 1_790_000_000,
          },
        ],
        fileTrustRevoke: async () => true,
      };
      return () => <TrustedFoldersSection client={client} />;
    },
    min: 2,
  },
  {
    name: "About",
    load: async () => (await import("./sections/AboutSection")).AboutSection,
    min: 1,
  },
];

const CONTROLS =
  'button, input, select, textarea, [role="switch"], [role="combobox"], [role="slider"]';

/** Lets the section's own reads settle. */
async function settle(): Promise<void> {
  await act(async () => {
    await new Promise((r) => setTimeout(r, 0));
  });
}

async function renderSection(load: Section["load"]): Promise<void> {
  const Section = await load();
  // Inside a <main>, as the settings window draws every section.
  render(
    <ThemeProvider>
      <main>
        <Section />
      </main>
    </ThemeProvider>,
  );
  await settle();
}

/** Judged from the body: a dialog portals out of the section. */
const controls = () => document.body.querySelectorAll(CONTROLS).length;

// Axe walks every node, and About alone lists every licence: well past the
// 5s default on a loaded machine, with no hang to hide.
describe("settings sections, rendered for real", { timeout: 60_000 }, () => {
  for (const { name, load, min, opens = [] } of SECTIONS) {
    it(`${name}: every control has a name and a valid role`, async () => {
      await renderSection(load);
      // A section that drew only its loading line judged nothing.
      expect(
        controls(),
        `${name} drew fewer controls than it has`,
      ).toBeGreaterThanOrEqual(min);
      await judge(document.body);
    });

    for (const label of opens) {
      it(`${name}, ${label} open: every field has a name and a valid role`, async () => {
        await renderSection(load);
        const before = controls();
        // An empty list may offer the same button again; the first opens it.
        fireEvent.click(screen.getAllByRole("button", { name: label })[0]);
        await settle();
        expect(controls(), `${label} opened no form`).toBeGreaterThan(before);
        // A modal hides the page behind it from assistive tech, so the dialog
        // is the whole surface a reader meets.
        await judge(screen.queryByRole("dialog") ?? document.body);
      });
    }
  }
});
