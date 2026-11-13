// @vitest-environment jsdom

/**
 * The settings SECTIONS, rendered for real and judged by axe in jsdom: the
 * names and roles of every switch, dropdown and field a person meets in
 * Settings. `frontend-unit` runs this on every push, so hosted CI sees a
 * nameless control here, not only the local gate's Playwright scans.
 *
 * Native commands answer through Tauri's own IPC mock with empty or absent
 * rows. What this may claim: how each section's MARKUP announces itself.
 * Agents is judged although this build hides its tab: it comes back with the
 * in-app chat, and its forms should arrive named.
 * Contrast, target size and focus rendering need a browser and are judged
 * by `tests/e2e/a11y-settings.spec.ts`.
 */

import { judge } from "@/a11y.test-support";
import {
  clearDesktop,
  type PairingDesktop,
} from "@/features/pairing/desktop.test-support";
import { ThemeProvider } from "@/modules/theme";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
} from "@testing-library/react";
import type * as React from "react";
import { afterEach, beforeAll, beforeEach, describe, expect, it } from "vitest";
import { settingsHost } from "./sections/settingsHost.test-support";

/** Both decisions, so both labels and every Remove button are judged. */
const TRUSTED = [
  {
    path: "/Users/me/code/hylla",
    kind: "repo",
    decision: "trusted",
    decided_at: "2026-09-21T12:00:00Z",
  },
  {
    path: "/Users/me/Downloads",
    kind: "dir",
    decision: "denied",
    decided_at: "2026-09-21T12:01:40Z",
  },
];
/** Both file decisions too, for the same reason. */
const TRUSTED_FILES = [
  {
    path: "/w/papers/paper.pdf",
    decision: "trusted",
    decided_at: 1_790_000_000,
  },
  { path: "/w/inbox/scan.pdf", decision: "denied", decided_at: 1_790_000_000 },
];

let desktop: PairingDesktop;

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
  ({ desktop } = settingsHost({
    hylla_trust_list: () => ({ items: TRUSTED, truncated: false }),
    hylla_file_trust_list: () => TRUSTED_FILES,
  }));
});

afterEach(async () => {
  cleanup();
  // Unmounting unlistens asynchronously; the mocks it calls must still exist.
  await clearDesktop();
});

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
    name: "Terminal",
    load: async () =>
      (await import("./sections/TerminalSection")).TerminalSection,
    min: 5,
  },
  {
    name: "Sidebar",
    load: async () =>
      (await import("./sections/SidebarSection")).SidebarSection,
    min: 4,
  },
  {
    name: "Board",
    load: async () => (await import("./sections/BoardSection")).BoardSection,
    min: 3,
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
    opens: ["Declare route", "Add a model"],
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
    load: async () =>
      (await import("./sections/TrustedFoldersSection")).TrustedFoldersSection,
    // A Remove button for each folder and each file.
    min: 4,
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
      expect(desktop.refused()).toEqual([]);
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
        expect(desktop.refused()).toEqual([]);
      });
    }
  }
});
