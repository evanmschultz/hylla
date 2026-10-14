// @vitest-environment jsdom

import type { Tab } from "@/modules/tabs";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  within,
} from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import {
  DesktopIpc,
  installTerminalHost,
  knowsNoFont,
} from "./terminalBoundary.test-support";

// The desktop host is the boundary: its lookup has its own tests against Core
// Text (src-tauri/src/modules/fonts.rs). This one knows no font at all.
new DesktopIpc().install().answer = knowsNoFont;
installTerminalHost();

const { loadTerminalFace } = await import("./lib/terminalFace");
const { TerminalStack } = await import("./TerminalStack");
const { ThemeProvider } = await import("@/modules/theme");

afterEach(() => {
  cleanup();
});

describe("the terminal surface", () => {
  it("says there when its font cannot be drawn", async () => {
    const { container } = render(
      <TerminalStack
        tabs={[]}
        activeId={0}
        registerHandle={() => {}}
        onSearchReady={() => {}}
        onCwd={() => {}}
        onExit={() => {}}
        onFocusLeaf={() => {}}
        onSplitSized={() => {}}
      />,
    );
    await act(async () => {
      await loadTerminalFace('"Missing Mono", monospace', "normal", "700");
    });
    const alert = within(container as HTMLElement).getByTestId(
      "terminal-font-alert",
    );
    expect(alert).toBe(screen.getByRole("alert"));
    expect(alert.textContent).toMatch(/Terminal font not loaded/);
  });
});

/**
 * The surface is where the phone's keys reach the reader: the key bar under
 * the terminal, and from it the sheet of keys. On the desktop's layout it
 * draws none of them.
 */
describe("the terminal surface's keys", () => {
  const tabs = [
    {
      id: 1,
      kind: "terminal",
      title: "zsh",
      paneTree: { kind: "leaf", id: 9100 },
      activeLeafId: 9100,
    },
  ] as unknown as Tab[];
  // Inside the real theme, as the app renders a pane.
  const stack = (compact: boolean) => (
    <ThemeProvider>
      <TerminalStack
        tabs={tabs}
        activeId={1}
        registerHandle={() => {}}
        onSearchReady={() => {}}
        onCwd={() => {}}
        onExit={() => {}}
        onFocusLeaf={() => {}}
        onSplitSized={() => {}}
        compact={compact}
      />
    </ThemeProvider>
  );

  it("on a phone, opens the sheet whose group buttons lead with their word", async () => {
    const view = render(stack(true));
    const bar = within(view.container as HTMLElement).getByRole("toolbar", {
      name: "Terminal keys",
    });
    fireEvent.click(within(bar).getByRole("button", { name: "Keys" }));
    const groups = within(screen.getByRole("dialog", { name: "Keys" }))
      .getByRole("group", { name: "Key groups" })
      .querySelectorAll("button");
    expect(
      Array.from(groups).map((b) => [
        b.textContent,
        b.getAttribute("aria-label"),
      ]),
    ).toEqual([
      ["Key", "Key, hide Key keys"],
      ["Chars", "Chars, show Characters keys"],
      ["Move", "Move, show Move keys"],
      ["Fn", "Fn, show Function keys"],
      ["More", "More, show More keys"],
    ]);
  });

  it("on the desktop's layout, draws no key bar", () => {
    const view = render(stack(false));
    expect(
      within(view.container as HTMLElement).queryByRole("toolbar", {
        name: "Terminal keys",
      }),
    ).toBeNull();
  });
});
