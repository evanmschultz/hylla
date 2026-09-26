// @vitest-environment jsdom

import { cleanup, render } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

vi.mock("@/modules/settings/preferences", () => ({
  usePreferencesStore: (selector: (s: { shortcuts: object }) => unknown) =>
    selector({ shortcuts: {} }),
}));

import { MOD_PROP } from "@/lib/platform";
import {
  type SaveTarget,
  useSaveShortcut,
} from "@/modules/editor/lib/saveShortcut";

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

function editor() {
  return { save: vi.fn(async () => true) };
}

afterEach(cleanup);

describe("the save shortcut wiring", () => {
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
