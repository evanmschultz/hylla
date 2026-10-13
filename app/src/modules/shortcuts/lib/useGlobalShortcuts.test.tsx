// @vitest-environment jsdom

import { cleanup, render } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { MOD_PROP } from "@/lib/platform";
import { usePreferencesStore } from "@/modules/settings/preferences";

/** The person's own bindings, held in the real preference store. */
const prefs = {
  set shortcuts(bindings: Record<string, unknown>) {
    usePreferencesStore.setState({ shortcuts: bindings as never });
  },
};
import { SHORTCUTS, type ShortcutId } from "@/modules/shortcuts/shortcuts";
import {
  type ShortcutHandlers,
  useGlobalShortcuts,
} from "@/modules/shortcuts/lib/useGlobalShortcuts";

function Host({
  handlers,
  isDisabled,
}: {
  handlers: ShortcutHandlers;
  isDisabled?: (id: ShortcutId, e: KeyboardEvent) => boolean;
}) {
  useGlobalShortcuts(handlers, { isDisabled });
  return <div data-testid="editor" />;
}

function modS(target: Element): KeyboardEvent {
  const e = new KeyboardEvent("keydown", {
    key: "s",
    code: "KeyS",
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

describe("editor.save in the shortcut registry", () => {
  it("is registered, bound to Mod+S, and in the Editor group", () => {
    const s = SHORTCUTS.find((x) => x.id === "editor.save");
    expect(s?.group).toBe("Editor");
    expect(s?.defaultBindings).toEqual([{ [MOD_PROP]: true, key: "s" }]);
  });

  it("Mod+S runs the handler once and the focused surface never sees it", () => {
    const save = vi.fn();
    const view = render(<Host handlers={{ "editor.save": save }} />);
    const editor = view.getByTestId("editor");
    const editorOwnKeymap = vi.fn();
    editor.addEventListener("keydown", editorOwnKeymap);
    const e = modS(editor);
    expect(save).toHaveBeenCalledTimes(1);
    expect(editorOwnKeymap).not.toHaveBeenCalled();
    expect(e.defaultPrevented).toBe(true);
  });

  it("a handler with nothing to save still consumes the key", () => {
    const view = render(<Host handlers={{ "editor.save": () => {} }} />);
    expect(modS(view.getByTestId("editor")).defaultPrevented).toBe(true);
  });

  it("a rebind moves save off Mod+S", () => {
    prefs.shortcuts = {
      "editor.save": [{ [MOD_PROP]: true, alt: true, key: "s" }],
    };
    const save = vi.fn();
    const view = render(<Host handlers={{ "editor.save": save }} />);
    const e = modS(view.getByTestId("editor"));
    expect(save).not.toHaveBeenCalled();
    expect(e.defaultPrevented).toBe(false);
  });

  it("a disabled save leaves the key alone", () => {
    const save = vi.fn();
    const view = render(
      <Host
        handlers={{ "editor.save": save }}
        isDisabled={(id) => id === "editor.save"}
      />,
    );
    const e = modS(view.getByTestId("editor"));
    expect(save).not.toHaveBeenCalled();
    expect(e.defaultPrevented).toBe(false);
  });
});
