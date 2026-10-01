// @vitest-environment jsdom
import {
  cleanup,
  fireEvent,
  render,
  screen,
  within,
} from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { Tab } from "@/modules/tabs/lib/useTabs";
import { TerminalsList } from "./TerminalsList";

const invoke = vi.fn(async (_cmd: string) => null as unknown);
vi.mock("@tauri-apps/api/core", () => ({
  invoke: (cmd: string) => invoke(cmd),
  transformCallback: () => 0,
}));

afterEach(() => {
  cleanup();
  invoke.mockReset();
});

/** A phone tab mirroring desktop session `sessionId`, run by `shellPid`. */
const mirror = (id: number, sessionId: number, shellPid: number) =>
  ({
    id,
    kind: "terminal",
    spaceId: "s",
    title: `desktop ${sessionId}`,
    customTitle: `desktop ${sessionId}`,
    paneTree: { kind: "leaf", id: id * 10 },
    activeLeafId: id * 10,
    remote: { connection: {}, sessionId, shellPid },
  }) as unknown as Tab;

const terminal = (id: number, title: string) =>
  ({
    id,
    kind: "terminal",
    spaceId: "s",
    title,
    customTitle: title,
    paneTree: { kind: "leaf", id: id * 10 },
    activeLeafId: id * 10,
  }) as Tab;

describe("the phone's terminal list", () => {
  it("lists this phone's terminals by name and marks the open one", () => {
    const onPick = vi.fn();
    render(
      <TerminalsList
        terminals={[terminal(1, "shell"), terminal(2, "desktop 1")]}
        activeId={2}
        onPick={onPick}
        onNew={vi.fn()}
        desktop={null}
      />,
    );
    expect(screen.getByRole("heading", { name: "Terminals" })).toBeTruthy();
    const here = screen.getByRole("region", { name: "Open on this phone" });
    expect(
      [...here.querySelectorAll("button")].map((b) => b.textContent),
    ).toEqual(["shell", "desktop 1"]);
    expect(
      screen
        .getByRole("button", { name: "desktop 1" })
        .getAttribute("aria-current"),
    ).toBe("page");

    fireEvent.click(screen.getByRole("button", { name: "shell" }));
    expect(onPick).toHaveBeenCalledWith(1);
  });

  it("gives a computer terminal one row: here when open here, else there", async () => {
    invoke.mockImplementation(async (cmd: string) =>
      cmd === "remote_sessions"
        ? [
            { id: 1, cols: 80, rows: 24, shell_pid: 100 },
            { id: 2, cols: 80, rows: 24, shell_pid: 200 },
            { id: 3, cols: 80, rows: 24, shell_pid: 300 },
          ]
        : null,
    );
    const onAttach = vi.fn();
    const view = render(
      <TerminalsList
        terminals={[terminal(1, "shell"), mirror(2, 2, 200)]}
        activeId={2}
        onPick={vi.fn()}
        onNew={vi.fn()}
        desktop={{ device: "iPhone", onAttach }}
      />,
    );
    const there = screen.getByRole("region", { name: "On your computer" });
    await within(there).findByRole("button", { name: "desktop 1" });
    const names = (region: HTMLElement) =>
      [...region.querySelectorAll("li button")].map((b) => b.textContent);
    expect(names(there)).toEqual(["desktop 1", "desktop 3"]);
    expect(
      names(screen.getByRole("region", { name: "Open on this phone" })),
    ).toEqual(["shell", "desktop 2"]);
    // In the whole list, one row per shell.
    expect(screen.getAllByRole("button", { name: "desktop 2" })).toHaveLength(
      1,
    );

    fireEvent.click(within(there).getByRole("button", { name: "desktop 3" }));
    expect(onAttach.mock.calls[0][0]).toMatchObject({
      sessionId: 3,
      shellPid: 300,
    });

    // Once every one is open here, the computer's section says so in words.
    view.rerender(
      <TerminalsList
        terminals={[mirror(4, 1, 100), mirror(2, 2, 200), mirror(5, 3, 300)]}
        activeId={2}
        onPick={vi.fn()}
        onNew={vi.fn()}
        desktop={{ device: "iPhone", onAttach }}
      />,
    );
    expect(names(there)).toEqual([]);
    expect(
      within(there).getByText("All of them are open on this phone."),
    ).toBeTruthy();
  });

  it("lists a reused number under the computer when its shell is another", async () => {
    invoke.mockImplementation(async (cmd: string) =>
      cmd === "remote_sessions"
        ? [{ id: 2, cols: 80, rows: 24, shell_pid: 999 }]
        : null,
    );
    render(
      <TerminalsList
        terminals={[mirror(2, 2, 200)]}
        activeId={2}
        onPick={vi.fn()}
        onNew={vi.fn()}
        desktop={{ device: "iPhone", onAttach: vi.fn() }}
      />,
    );
    const there = screen.getByRole("region", { name: "On your computer" });
    expect(
      await within(there).findByRole("button", { name: "desktop 2" }),
    ).toBeTruthy();
  });

  it("says so when none is open, and offers a new one", () => {
    const onNew = vi.fn();
    render(
      <TerminalsList
        terminals={[]}
        activeId={0}
        onPick={() => {}}
        onNew={onNew}
        desktop={null}
      />,
    );
    expect(screen.getByText("None yet.")).toBeTruthy();
    const button = screen.getByRole("button", { name: "New terminal" });
    // The word on screen is inside the name a screen reader says.
    expect(button.textContent).toBe("New");
    fireEvent.click(button);
    expect(onNew).toHaveBeenCalledTimes(1);
  });
});
