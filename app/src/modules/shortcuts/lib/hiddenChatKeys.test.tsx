// @vitest-environment jsdom

import { cleanup, render } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const prefs = vi.hoisted(() => ({
  shortcuts: {} as Record<string, unknown>,
}));

vi.mock("@/modules/settings/preferences", () => ({
  usePreferencesStore: (
    selector: (s: { shortcuts: Record<string, unknown> }) => unknown,
  ) => selector({ shortcuts: prefs.shortcuts }),
}));

import { MOD_PROP } from "@/lib/platform";
import { AI_CHAT_ON_THIS_BUILD } from "@/modules/ai/lib/availability";
import {
  type ShortcutHandlers,
  useGlobalShortcuts,
} from "@/modules/shortcuts/lib/useGlobalShortcuts";
import { SHORTCUTS } from "@/modules/shortcuts/shortcuts";

function Host({ handlers }: { handlers: ShortcutHandlers }) {
  useGlobalShortcuts(handlers);
  return <div data-testid="surface" />;
}

function modKey(target: Element, key: string): KeyboardEvent {
  const e = new KeyboardEvent("keydown", {
    key,
    code: `Key${key.toUpperCase()}`,
    bubbles: true,
    cancelable: true,
    metaKey: MOD_PROP === "meta",
    ctrlKey: MOD_PROP === "ctrl",
  });
  target.dispatchEvent(e);
  return e;
}

beforeEach(() => {
  prefs.shortcuts = {};
});
afterEach(cleanup);

// The chat's shortcuts are hidden from Settings, so a user cannot see that
// Mod+J still belongs to "Ask AI about selection". A key they give to a listed
// shortcut must reach it, not die on a hidden one with no handler.
describe("a key the hidden AI chat shortcuts used to hold", () => {
  it("the shipped build has the chat off", () => {
    expect(AI_CHAT_ON_THIS_BUILD).toBe(false);
  });

  it("control: a rebind onto a free key reaches its shortcut", () => {
    prefs.shortcuts = {
      "agent.focusAttention": [{ [MOD_PROP]: true, key: "x" }],
    };
    const jump = vi.fn();
    const view = render(<Host handlers={{ "agent.focusAttention": jump }} />);
    modKey(view.getByTestId("surface"), "x");
    expect(jump).toHaveBeenCalledTimes(1);
  });

  it("a rebind onto Mod+J reaches its shortcut, not the hidden chat one", () => {
    prefs.shortcuts = {
      "agent.focusAttention": [{ [MOD_PROP]: true, key: "j" }],
    };
    const jump = vi.fn();
    const view = render(<Host handlers={{ "agent.focusAttention": jump }} />);
    modKey(view.getByTestId("surface"), "j");
    expect(jump).toHaveBeenCalledTimes(1);
  });

  // The dispatcher is the one gate for keys: App hands it every handler, the
  // chat's included, so this is what keeps Cmd+I, Cmd+J, Cmd+U and Alt+\ inert.
  // The ids are pinned, not read from AI_CHAT_SHORTCUTS: shrinking that set
  // must turn this red, not shrink what it checks.
  it("no hidden chat shortcut fires on its own key, even given a handler", () => {
    const ids = [
      "ai.toggle",
      "ai.toggleMini",
      "ai.askSelection",
      "editor.aiComplete",
      "terminal.toggleInput",
    ];
    const chat = SHORTCUTS.filter((s) => ids.includes(s.id));
    expect(chat.map((s) => s.id).sort()).toEqual([...ids].sort());
    const handlers: ShortcutHandlers = {};
    const fired: string[] = [];
    for (const s of chat) handlers[s.id] = () => fired.push(s.id);
    const view = render(<Host handlers={handlers} />);
    const surface = view.getByTestId("surface");

    const claimed: string[] = [];
    for (const s of chat) {
      for (const b of s.defaultBindings) {
        const e = new KeyboardEvent("keydown", {
          key: b.key,
          code: b.key === "\\" ? "Backslash" : `Key${b.key.toUpperCase()}`,
          bubbles: true,
          cancelable: true,
          ctrlKey: !!b.ctrl,
          shiftKey: !!b.shift,
          altKey: !!b.alt,
          metaKey: !!b.meta,
        });
        surface.dispatchEvent(e);
        if (e.defaultPrevented) claimed.push(s.id);
      }
    }
    expect({ fired, claimed }).toEqual({ fired: [], claimed: [] });
  });

  it("control: a listed shortcut's own key fires through the same path", () => {
    const palette = vi.fn();
    const view = render(<Host handlers={{ "commandPalette.open": palette }} />);
    const e = modKey(view.getByTestId("surface"), "p");
    expect(palette).toHaveBeenCalledTimes(1);
    expect(e.defaultPrevented).toBe(true);
  });
});
