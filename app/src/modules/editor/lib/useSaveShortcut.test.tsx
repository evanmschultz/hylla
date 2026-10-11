// @vitest-environment jsdom

import { cleanup, render } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { MOD_PROP } from "@/lib/platform";
import {
  type SaveTarget,
  useSaveShortcut,
} from "@/modules/editor/lib/saveShortcut";
import { usePreferencesStore } from "@/modules/settings/preferences";

function Host({ editor, isMac }: { editor: SaveTarget; isMac: boolean }) {
  useSaveShortcut(() => editor, isMac);
  return (
    <div>
      <div data-testid="editor" />
      <div className="xterm">
        <textarea data-testid="terminal" />
      </div>
    </div>
  );
}

function mod(key: string, target: Element): KeyboardEvent {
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

const modS = (target: Element) => mod("s", target);

function editor() {
  return { save: vi.fn(async () => true) };
}

const defaults = usePreferencesStore.getState().shortcuts;
afterEach(() => {
  cleanup();
  usePreferencesStore.setState({ shortcuts: defaults });
});

describe("the save shortcut wiring", () => {
  it("follows a rebinding made in Settings", () => {
    usePreferencesStore.setState({
      shortcuts: {
        ...defaults,
        // A chord no other shortcut takes: the first match owns a key.
        "editor.save": [{ [MOD_PROP]: true, key: "h" }],
      },
    });
    const ed = editor();
    const view = render(<Host editor={ed} isMac={false} />);
    expect(modS(view.getByTestId("editor")).defaultPrevented).toBe(false);
    expect(ed.save).not.toHaveBeenCalled();
    mod("h", view.getByTestId("editor"));
    expect(ed.save).toHaveBeenCalledTimes(1);
  });

  it("Mod+S saves the active editor once and takes the key", () => {
    const ed = editor();
    const view = render(<Host editor={ed} isMac={false} />);
    const e = modS(view.getByTestId("editor"));
    expect(ed.save).toHaveBeenCalledTimes(1);
    expect(e.defaultPrevented).toBe(true);
  });

  it("off macOS a focused terminal keeps Ctrl+S", () => {
    const ed = editor();
    const view = render(<Host editor={ed} isMac={false} />);
    const e = modS(view.getByTestId("terminal"));
    expect(ed.save).not.toHaveBeenCalled();
    expect(e.defaultPrevented).toBe(false);
  });

  it("on macOS Cmd+S saves even from a terminal", () => {
    const ed = editor();
    const view = render(<Host editor={ed} isMac={true} />);
    modS(view.getByTestId("terminal"));
    expect(ed.save).toHaveBeenCalledTimes(1);
  });
});
