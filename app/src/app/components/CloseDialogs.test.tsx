// @vitest-environment jsdom

import { judge } from "@/a11y.test-support";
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
    />,
  );
  return { ...told, dialog: screen.getByRole("alertdialog") };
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

describe("closing a file with unsaved changes", () => {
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
