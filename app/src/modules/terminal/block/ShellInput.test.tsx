// @vitest-environment jsdom

import { act, cleanup, render } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { DesktopIpc } from "../terminalBoundary.test-support";

// The desktop's shell history, across IPC: none yet.
const ipc = new DesktopIpc().install();
ipc.answer = (cmd) => {
  if (cmd === "history_commands" || cmd === "history_list") return [];
  if (cmd === "history_suggest") return null;
  throw new Error(`unexpected ${cmd}`);
};

const { AI_CHAT_ON_THIS_BUILD } = await import("@/modules/ai/lib/availability");
const { default: ShellInput } = await import("./ShellInput");
const { usePreferencesStore } = await import("@/modules/settings/preferences");

afterEach(() => {
  cleanup();
});

describe("the block terminal's prompt", () => {
  it("never offers a switch to the AI chat", () => {
    expect(AI_CHAT_ON_THIS_BUILD).toBe(false);
    const { container } = render(
      <ShellInput
        leafId={1}
        mode="prompt"
        focused
        themeKey="t"
        onSubmit={() => {}}
        onInterrupt={() => {}}
        getCwd={() => null}
      />,
    );
    // Control: the editor was built, so the placeholder below is the real one.
    const shown = container.querySelectorAll(".cm-placeholder");
    expect(shown).toHaveLength(1);
    expect(shown[0]?.textContent).toBe("Run a command  -  ↑ history");
    expect(shown[0]?.textContent).not.toMatch(/\bAI\b/);
  });

  it("the input line is drawn at the terminal's weight, not always 400", () => {
    usePreferencesStore.setState({
      terminalFontOverride: false,
      codeFontWeight: "300",
      terminalFontWeight: "600",
    });
    const { container } = render(
      <ShellInput
        leafId={2}
        mode="prompt"
        focused
        themeKey="t"
        onSubmit={() => {}}
        onInterrupt={() => {}}
        getCwd={() => null}
      />,
    );
    const content = container.querySelector(".cm-content");
    const mark = container.querySelector("span.select-none");
    if (!(content instanceof HTMLElement) || !(mark instanceof HTMLElement)) {
      throw new Error("the input line did not render");
    }
    expect(getComputedStyle(content).fontWeight).toBe("300");
    expect(mark.style.fontWeight).toBe("300");
    // The terminal's own weight, once its switch is on.
    act(() => usePreferencesStore.setState({ terminalFontOverride: true }));
    expect(getComputedStyle(content).fontWeight).toBe("600");
    expect(mark.style.fontWeight).toBe("600");
  });
});
