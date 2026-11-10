// @vitest-environment jsdom

import { judge } from "@/a11y.test-support";
import type { AppCloseBlocker } from "@/app/hooks/useAppCloseGuard";
import type { Tab } from "@/modules/tabs";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  within,
} from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { CloseDialogs } from "./CloseDialogs";

afterEach(cleanup);

const NOTES: Tab = {
  id: 7,
  kind: "editor",
  title: "notes.md",
  path: "/work/notes.md",
  dirty: true,
  preview: false,
  spaceId: "default",
};

function ask(onSaveClose: () => Promise<void>) {
  const told = { onCancelClose: vi.fn(), onConfirmClose: vi.fn() };
  render(
    <CloseDialogs
      tabs={[NOTES]}
      pendingCloseTab={NOTES.id}
      {...told}
      onSaveClose={onSaveClose}
      pendingTerminalCloseTab={null}
      onCancelTerminalClose={vi.fn()}
      onConfirmTerminalClose={vi.fn()}
      pendingDeleteTabs={null}
      onCancelDeleteClose={vi.fn()}
      onConfirmDeleteClose={vi.fn()}
      pendingAppClose={null}
      appCloseError={null}
      onCancelAppClose={vi.fn()}
      onConfirmAppClose={vi.fn()}
    />,
  );
  return { ...told, dialog: screen.getByRole("alertdialog") };
}

function askQuit(
  blocker: AppCloseBlocker,
  appCloseError: string | null = null,
) {
  const told = { onCancelAppClose: vi.fn(), onConfirmAppClose: vi.fn() };
  render(
    <CloseDialogs
      tabs={[]}
      pendingCloseTab={null}
      onCancelClose={vi.fn()}
      onConfirmClose={vi.fn()}
      onSaveClose={vi.fn(async () => {})}
      pendingTerminalCloseTab={null}
      onCancelTerminalClose={vi.fn()}
      onConfirmTerminalClose={vi.fn()}
      pendingDeleteTabs={null}
      onCancelDeleteClose={vi.fn()}
      onConfirmDeleteClose={vi.fn()}
      pendingAppClose={blocker}
      appCloseError={appCloseError}
      {...told}
    />,
  );
  const dialog = screen.getByRole("alertdialog");
  const description = document.getElementById(
    dialog.getAttribute("aria-describedby") ?? "",
  );
  return {
    ...told,
    dialog,
    lines: [...(description?.querySelectorAll("p") ?? [])].map(
      (p) => p.textContent,
    ),
  };
}

it("says close ends programs running in this terminal", async () => {
  render(
    <CloseDialogs
      tabs={[]}
      pendingCloseTab={null}
      onCancelClose={vi.fn()}
      onConfirmClose={vi.fn()}
      onSaveClose={vi.fn(async () => {})}
      pendingTerminalCloseTab={7}
      onCancelTerminalClose={vi.fn()}
      onConfirmTerminalClose={vi.fn()}
      pendingDeleteTabs={null}
      onCancelDeleteClose={vi.fn()}
      onConfirmDeleteClose={vi.fn()}
      pendingAppClose={null}
      appCloseError={null}
      onCancelAppClose={vi.fn()}
      onConfirmAppClose={vi.fn()}
    />,
  );
  const dialog = screen.getByRole("alertdialog");
  const description = document.getElementById(
    dialog.getAttribute("aria-describedby") ?? "",
  );
  expect(description?.textContent?.replace(/\s+/g, " ").trim()).toBe(
    "A program is running. Closing this tab ends programs running in this terminal.",
  );
  await judge(dialog);
});

const KEEP = [
  "Your terminals keep running in the background.",
  "They come back when you open Hylla again.",
];

describe("quitting Hylla", () => {
  it("shows no failure alert before a quit fails", () => {
    const { dialog } = askQuit({
      reason: "quit",
      dirtyEditors: 0,
      endingTerminals: 0,
    });
    expect(within(dialog).queryByRole("alert")).toBeNull();
    expect(dialog.textContent).not.toContain("Hylla did not quit.");
  });

  it("keeps a quit failure inside the question as an accessible alert", async () => {
    const { dialog, onCancelAppClose, onConfirmAppClose } = askQuit(
      { reason: "quit", dirtyEditors: 0, endingTerminals: 0 },
      "disk full",
    );
    const alert = within(dialog).getByRole("alert");
    expect(alert.textContent).toBe("Hylla did not quit. disk full");
    expect(alert.getAttribute("data-tone")).toBe("error");
    await judge(dialog);
    fireEvent.click(within(dialog).getByRole("button", { name: "Quit" }));
    expect(onConfirmAppClose).toHaveBeenCalledTimes(1);
    fireEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
    expect(onCancelAppClose).toHaveBeenCalled();
  });

  // DL-653 item 2: at a shutdown, restart or logout macOS ends everything,
  // the terminal service included, so "keep running" would be untrue there.
  it.each([
    ["shutdown", "Shutting down ends your terminals."],
    ["restart", "Restarting ends your terminals."],
    ["logout", "Logging out ends your terminals."],
  ] as const)("at a %s, says the terminals end", (reason, says) => {
    const { lines } = askQuit({
      reason,
      dirtyEditors: 1,
      endingTerminals: 0,
    });
    expect(lines).toEqual([
      says,
      "1 file has unsaved changes. Quitting drops them.",
    ]);
    expect(lines.join(" ")).not.toContain("keep running");
  });

  it("says the terminals keep running, and offers Cancel or Quit", () => {
    const { dialog, lines, onConfirmAppClose } = askQuit({
      reason: "quit",
      dirtyEditors: 0,
      endingTerminals: 0,
    });
    expect({
      title: within(dialog).getByRole("heading").textContent,
      lines,
      buttons: within(dialog)
        .getAllByRole("button")
        .map((b) => b.textContent),
    }).toEqual({
      title: "Quit Hylla?",
      lines: KEEP,
      buttons: ["Cancel", "Quit"],
    });
    fireEvent.click(within(dialog).getByRole("button", { name: "Quit" }));
    expect(onConfirmAppClose).toHaveBeenCalledTimes(1);
    // Saving can fail: Quit must not dismiss the controlled question itself.
    expect(screen.getByTestId("quit-ask")).toBe(dialog);
  });

  // F9: Cmd+Q and the menu open this question with no keystroke in the page,
  // so the browser draws no focus ring of its own. It lands on the safe
  // answer and shows the ring, so a keyboard reader sees where Enter goes;
  // Tab then reaches Quit. No control in it is nameless to a screen reader.
  it("lands on Cancel with its ring showing, Quit next, and every control named", async () => {
    const { dialog } = askQuit({
      reason: "quit",
      dirtyEditors: 0,
      endingTerminals: 0,
    });
    const cancel = within(dialog).getByRole("button", { name: "Cancel" });
    const quit = within(dialog).getByRole("button", { name: "Quit" });
    expect({
      focused: document.activeElement === cancel,
      ring: cancel.hasAttribute("data-focus-ring"),
      order: within(dialog)
        .getAllByRole("button")
        .map((b) => b.textContent),
      quitAfterCancel:
        cancel.compareDocumentPosition(quit) & Node.DOCUMENT_POSITION_FOLLOWING,
    }).toEqual({
      focused: true,
      ring: true,
      order: ["Cancel", "Quit"],
      quitAfterCancel: Node.DOCUMENT_POSITION_FOLLOWING,
    });
    await judge(dialog);
  });

  // F9: a role query skips hidden controls, so a nameless aria-hidden button
  // passes it. Every button in the tree, hidden or not, must carry a name,
  // and the back gesture's hidden copy must stay out of sight and Tab.
  it("holds no nameless button, hidden ones included", () => {
    const { dialog } = askQuit({
      reason: "quit",
      dirtyEditors: 0,
      endingTerminals: 0,
    });
    const buttons = [...dialog.querySelectorAll("button")];
    const nameless = buttons
      .filter(
        (b) =>
          (b.textContent ?? "").trim() === "" &&
          (b.getAttribute("aria-label") ?? "").trim() === "",
      )
      .map((b) => b.outerHTML);
    const back = buttons
      .filter((b) => b.dataset.slot === "close-on-back")
      .map((b) => ({
        hidden: b.hidden,
        tabIndex: b.tabIndex,
        ariaHidden: b.getAttribute("aria-hidden"),
      }));
    expect({ nameless, back }).toEqual({
      nameless: [],
      back: [{ hidden: true, tabIndex: -1, ariaHidden: "true" }],
    });
  });

  it("says what ends: terminals it cannot keep, and unsaved files", () => {
    expect(
      askQuit({ reason: "quit", dirtyEditors: 1, endingTerminals: 1 }).lines,
    ).toEqual([
      ...KEEP,
      "1 terminal cannot keep running, and ends.",
      "1 file has unsaved changes. Quitting drops them.",
    ]);
    cleanup();
    expect(
      askQuit({ reason: "quit", dirtyEditors: 3, endingTerminals: 2 }).lines,
    ).toEqual([
      ...KEEP,
      "2 terminals cannot keep running, and end.",
      "3 files have unsaved changes. Quitting drops them.",
    ]);
  });

  it("says so when it could not check the terminals", () => {
    expect(
      askQuit({
        reason: "quit",
        dirtyEditors: 0,
        endingTerminals: null,
        countError: "no daemon",
      }).lines,
    ).toEqual([
      ...KEEP,
      "Hylla could not check which terminals keep running: no daemon",
    ]);
  });
});

describe("closing a file with unsaved changes (DL-456 item 4)", () => {
  it("asks to save or revert, in short words", () => {
    const { dialog } = ask(vi.fn(async () => {}));
    expect(
      within(dialog).getByRole("heading", {
        name: "Save changes to “notes.md”?",
      }),
    ).toBeTruthy();
    expect(dialog.textContent).toContain("Revert drops them.");
    expect(
      within(dialog)
        .getAllByRole("button")
        .map((b) => b.textContent),
    ).toEqual(["Cancel", "Revert", "Save"]);
  });

  it("Save saves and stays asked until the save is done; Revert closes without saving", async () => {
    let finish: () => void = () => {};
    const onSaveClose = vi.fn(
      () =>
        new Promise<void>((resolve) => {
          finish = resolve;
        }),
    );
    const { dialog, onConfirmClose } = ask(onSaveClose);
    fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    expect(onSaveClose).toHaveBeenCalledTimes(1);
    const saving = within(dialog).getByRole("button", { name: "Saving…" });
    expect((saving as HTMLButtonElement).disabled).toBe(true);
    // Still asked: a save that fails must leave the question on screen.
    expect(screen.getByRole("alertdialog")).toBe(dialog);
    expect(onConfirmClose).not.toHaveBeenCalled();
    await act(async () => finish());
    expect(within(dialog).getByRole("button", { name: "Save" })).toBeTruthy();

    fireEvent.click(within(dialog).getByRole("button", { name: "Revert" }));
    expect(onConfirmClose).toHaveBeenCalledTimes(1);
    expect(onSaveClose).toHaveBeenCalledTimes(1);
  });
});
