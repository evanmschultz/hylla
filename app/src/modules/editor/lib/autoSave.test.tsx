// @vitest-environment jsdom

import { act, cleanup, fireEvent, render } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  autoSaveFires,
  createSingleFlightSave,
  onWindowFocusLoss,
  useFocusAutoSave,
} from "@/modules/editor/lib/autoSave";
import type { AutoSaveMode } from "@/modules/settings/autoSaveMode";
import { usePreferencesStore } from "@/modules/settings/preferences";

/** The auto save setting, as Settings writes it to the app's own store. */
const prefs = {
  set mode(mode: AutoSaveMode) {
    usePreferencesStore.setState({ editorAutoSaveMode: mode });
  },
};

type Deferred = { promise: Promise<boolean>; resolve: (v: boolean) => void };
function deferred(): Deferred {
  let resolve!: (v: boolean) => void;
  const promise = new Promise<boolean>((r) => {
    resolve = r;
  });
  return { promise, resolve };
}

let hasFocus = true;
beforeEach(() => {
  prefs.mode = "off";
  hasFocus = true;
  vi.spyOn(document, "hasFocus").mockImplementation(() => hasFocus);
});
afterEach(() => {
  cleanup();
  vi.useRealTimers();
  vi.restoreAllMocks();
});

describe("which trigger fires in which mode", () => {
  const cases: [AutoSaveMode, boolean, boolean][] = [
    ["off", false, false],
    ["afterDelay", false, false],
    ["onFocusChange", true, true],
    ["onWindowChange", false, true],
  ];
  for (const [mode, focus, win] of cases) {
    it(mode, () => {
      expect(autoSaveFires(mode, "focusChange")).toBe(focus);
      expect(autoSaveFires(mode, "windowChange")).toBe(win);
    });
  }
});

describe("single-flight save", () => {
  it("does nothing for a clean file", () => {
    const save = vi.fn(async () => true);
    expect(
      createSingleFlightSave({ needsSave: () => false, save })(),
    ).toBeNull();
    expect(save).not.toHaveBeenCalled();
  });

  it("triggers during a running save coalesce into exactly one more save", async () => {
    const first = deferred();
    let dirty = true;
    const save = vi
      .fn<() => Promise<boolean>>()
      .mockImplementationOnce(() => first.promise)
      .mockImplementation(async () => {
        dirty = false;
        return true;
      });
    const run = createSingleFlightSave({ needsSave: () => dirty, save });
    const a = run();
    for (let i = 0; i < 4; i += 1) run();
    expect(save).toHaveBeenCalledTimes(1);
    first.resolve(true);
    await a;
    expect(save).toHaveBeenCalledTimes(2);
    expect(run()).toBeNull();
    expect(save).toHaveBeenCalledTimes(2);
  });

  it("skips the follow-up when the running save left the file clean", async () => {
    const first = deferred();
    let dirty = true;
    const save = vi.fn(() => {
      dirty = false;
      return first.promise;
    });
    const run = createSingleFlightSave({ needsSave: () => dirty, save });
    const a = run();
    run();
    first.resolve(true);
    await a;
    expect(save).toHaveBeenCalledTimes(1);
  });

  it("a trigger during a save that throws still gets its follow-up", async () => {
    const onError = vi.fn();
    const save = vi
      .fn<() => Promise<boolean>>()
      .mockImplementationOnce(async () => {
        await Promise.resolve();
        throw new Error("formatter crashed");
      })
      .mockImplementation(async () => true);
    const run = createSingleFlightSave(
      { needsSave: () => true, save },
      onError,
    );
    const a = run();
    run();
    await expect(a).resolves.toBe(true);
    expect(save).toHaveBeenCalledTimes(2);
    expect(onError).toHaveBeenCalledWith(new Error("formatter crashed"));
  });
});

describe("window focus loss", () => {
  it("fires when the app loses focus", () => {
    vi.useFakeTimers();
    const cb = vi.fn();
    const off = onWindowFocusLoss(cb);
    hasFocus = false;
    window.dispatchEvent(new Event("blur"));
    vi.runAllTimers();
    expect(cb).toHaveBeenCalledTimes(1);
    off();
  });

  it("ignores focus moving into an iframe inside the app", () => {
    vi.useFakeTimers();
    const cb = vi.fn();
    const off = onWindowFocusLoss(cb);
    hasFocus = true;
    window.dispatchEvent(new Event("blur"));
    vi.runAllTimers();
    expect(cb).not.toHaveBeenCalled();
    off();
  });
});

function Editor({
  dirty,
  save,
  active = true,
}: {
  dirty: () => boolean;
  save: () => Promise<boolean>;
  active?: boolean;
}) {
  const { containerRef } = useFocusAutoSave({ needsSave: dirty, save }, active);
  return (
    <div>
      <div data-testid="editor" ref={containerRef}>
        <input data-testid="code" />
        <input data-testid="search" />
      </div>
      <input data-testid="terminal" />
    </div>
  );
}

function mount(opts: { dirty?: boolean; active?: boolean } = {}) {
  const save = vi.fn(async () => true);
  const dirty = { value: opts.dirty ?? true };
  const view = render(
    <Editor
      dirty={() => dirty.value}
      save={save}
      active={opts.active ?? true}
    />,
  );
  return { save, dirty, view };
}

describe("focus auto save in an editor", () => {
  it("saves when focus leaves the editor in onFocusChange", async () => {
    prefs.mode = "onFocusChange";
    const { save, view } = mount();
    const code = view.getByTestId("code");
    code.focus();
    view.getByTestId("search").focus();
    expect(save).not.toHaveBeenCalled();
    await act(async () => view.getByTestId("terminal").focus());
    expect(save).toHaveBeenCalledTimes(1);
  });

  it("saves nothing on focus change in the other modes", () => {
    for (const mode of ["off", "afterDelay", "onWindowChange"] as const) {
      prefs.mode = mode;
      const { save, view } = mount();
      view.getByTestId("code").focus();
      view.getByTestId("terminal").focus();
      expect(save).not.toHaveBeenCalled();
      cleanup();
    }
  });

  it("a clean file saves nothing, however focus bounces", () => {
    prefs.mode = "onFocusChange";
    const { save, view } = mount({ dirty: false });
    for (let i = 0; i < 5; i += 1) {
      view.getByTestId("code").focus();
      view.getByTestId("terminal").focus();
    }
    expect(save).not.toHaveBeenCalled();
  });

  it("leaving the tab counts as leaving the editor", async () => {
    prefs.mode = "onFocusChange";
    const save = vi.fn(async () => true);
    const view = render(<Editor dirty={() => true} save={save} active />);
    expect(save).not.toHaveBeenCalled();
    await act(async () =>
      view.rerender(<Editor dirty={() => true} save={save} active={false} />),
    );
    expect(save).toHaveBeenCalledTimes(1);
  });

  it("saves when the app loses focus, in both window and focus modes", async () => {
    for (const mode of ["onWindowChange", "onFocusChange"] as const) {
      vi.useFakeTimers();
      prefs.mode = mode;
      const { save } = mount();
      hasFocus = false;
      await act(async () => {
        window.dispatchEvent(new Event("blur"));
        vi.runAllTimers();
      });
      expect(save).toHaveBeenCalledTimes(1);
      cleanup();
      vi.useRealTimers();
    }
  });

  it("the window leaving saves nothing when off", async () => {
    vi.useFakeTimers();
    prefs.mode = "off";
    const { save } = mount();
    hasFocus = false;
    await act(async () => {
      window.dispatchEvent(new Event("blur"));
      vi.runAllTimers();
    });
    expect(save).not.toHaveBeenCalled();
  });

  it("a blur inside the editor keeps a dirty file unsaved", () => {
    prefs.mode = "onFocusChange";
    const { save, view } = mount();
    fireEvent.focusOut(view.getByTestId("code"), {
      relatedTarget: view.getByTestId("search"),
    });
    expect(save).not.toHaveBeenCalled();
    fireEvent.focusOut(view.getByTestId("code"), { relatedTarget: null });
    expect(save).toHaveBeenCalledTimes(1);
  });
});
