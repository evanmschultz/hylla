// @vitest-environment jsdom

import { MOD_PROP } from "@/lib/platform";
import { usePreferencesStore } from "@/modules/settings/preferences";
import {
  type ShortcutHandlers,
  useGlobalShortcuts,
} from "@/modules/shortcuts/lib/useGlobalShortcuts";
import { type KeyBinding, SHORTCUTS } from "@/modules/shortcuts/shortcuts";
import { cleanup, render } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

/** The person's own bindings, held in the real preference store. */
const prefs = {
  set shortcuts(bindings: Record<string, unknown>) {
    usePreferencesStore.setState({ shortcuts: bindings as never });
  },
};

function Host({ handlers }: { handlers: ShortcutHandlers }) {
  useGlobalShortcuts(handlers);
  return <div data-testid="surface" />;
}

function press(target: Element, b: KeyBinding): KeyboardEvent {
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
  target.dispatchEvent(e);
  return e;
}

/** Every shortcut wired to a handler that records its id. */
function hostAll(fired: string[]) {
  const handlers: ShortcutHandlers = {};
  for (const s of SHORTCUTS) handlers[s.id] = () => fired.push(s.id);
  return render(<Host handlers={handlers} />);
}

// Pinned, not derived: these are the keys the in-app chat once held.
const CHAT_IDS = [
  "ai.toggle",
  "ai.toggleMini",
  "ai.askSelection",
  "editor.aiComplete",
  "terminal.toggleInput",
];
const CHAT_CHORDS: KeyBinding[] = [
  { [MOD_PROP]: true, key: "i" },
  { [MOD_PROP]: true, shift: true, key: "i" },
  { [MOD_PROP]: true, key: "j" },
  { [MOD_PROP]: true, key: "u" },
  { alt: true, key: "\\" },
];

beforeEach(() => {
  prefs.shortcuts = {};
});
afterEach(cleanup);

describe("the keys the in-app chat used to hold", () => {
  it("no shortcut has a chat id", () => {
    const ids: string[] = SHORTCUTS.map((s) => s.id);
    expect(ids.filter((id) => CHAT_IDS.includes(id))).toEqual([]);
  });

  it("no shortcut claims Mod+I, Mod+Shift+I, Mod+J, Mod+U or Alt+\\", () => {
    const fired: string[] = [];
    const view = hostAll(fired);
    const surface = view.getByTestId("surface");
    const claimed: string[] = [];
    for (const b of CHAT_CHORDS) {
      if (press(surface, b).defaultPrevented) claimed.push(JSON.stringify(b));
    }
    expect({ fired, claimed }).toEqual({ fired: [], claimed: [] });
  });

  it("a binding stored for a removed id claims nothing", () => {
    prefs.shortcuts = { "ai.toggle": [{ [MOD_PROP]: true, key: "x" }] };
    const fired: string[] = [];
    const view = hostAll(fired);
    const e = press(view.getByTestId("surface"), {
      [MOD_PROP]: true,
      key: "x",
    });
    expect({ fired, prevented: e.defaultPrevented }).toEqual({
      fired: [],
      prevented: false,
    });
  });

  it("a rebind onto Mod+J reaches its shortcut", () => {
    prefs.shortcuts = {
      "agent.focusAttention": [{ [MOD_PROP]: true, key: "j" }],
    };
    const jump = vi.fn();
    const view = render(<Host handlers={{ "agent.focusAttention": jump }} />);
    press(view.getByTestId("surface"), { [MOD_PROP]: true, key: "j" });
    expect(jump).toHaveBeenCalledTimes(1);
  });

  it("control: a listed shortcut's own key fires through the same path", () => {
    const fired: string[] = [];
    const view = hostAll(fired);
    const e = press(view.getByTestId("surface"), {
      [MOD_PROP]: true,
      key: "p",
    });
    expect(fired).toEqual(["commandPalette.open"]);
    expect(e.defaultPrevented).toBe(true);
  });
});
