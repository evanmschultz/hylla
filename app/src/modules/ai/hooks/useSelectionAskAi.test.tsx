// @vitest-environment jsdom
import { act, cleanup, renderHook } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { useSelectionAskAi } from "./useSelectionAskAi";

afterEach(() => {
  cleanup();
  document.body.innerHTML = "";
  vi.useRealTimers();
});

function selectInEditor(hook: typeof useSelectionAskAi) {
  vi.useFakeTimers();
  const editor = document.createElement("div");
  editor.className = "cm-editor";
  document.body.appendChild(editor);

  const capture = vi.fn(() => "selected words");
  let renders = 0;
  const { result } = renderHook(() => {
    renders += 1;
    return hook({
      captureActiveSelection: capture,
      askFromSelection: () => {},
    });
  });
  const rendersBefore = renders;

  act(() => {
    editor.dispatchEvent(
      new MouseEvent("mousedown", { bubbles: true, clientX: 5, clientY: 5 }),
    );
    editor.dispatchEvent(
      new MouseEvent("mouseup", { bubbles: true, clientX: 5, clientY: 5 }),
    );
    vi.runAllTimers();
  });
  return {
    capture,
    popup: result.current.askPopup,
    extra: renders - rendersBefore,
  };
}

describe("selecting text with the chat hidden", () => {
  it("never reads the selection or re-renders for a popup that cannot show", () => {
    const { capture, popup, extra } = selectInEditor(useSelectionAskAi);
    expect(capture).not.toHaveBeenCalled();
    expect(popup).toBeNull();
    expect(extra).toBe(0);
  });

  // Control: the same drive DOES reach the popup when the chat is on, so the
  // silence above is the gate, not a selection the test failed to make.
  it("the same selection opens the popup on a build with the chat on", async () => {
    // Declared as a build declares it, then loaded fresh so the switch is read.
    vi.stubEnv("VITE_HYLLA_AI_CHAT", "on");
    vi.resetModules();
    const { useSelectionAskAi: onBuild } = await import("./useSelectionAskAi");
    vi.unstubAllEnvs();
    const { capture, popup } = selectInEditor(onBuild);
    expect(capture).toHaveBeenCalledTimes(1);
    expect(popup).toEqual({ x: 5, y: 5 });
  });
});
