// @vitest-environment jsdom

import { desktop } from "@/features/kanban/desktop.test-support";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  within,
} from "@testing-library/react";
import { clearMocks } from "@tauri-apps/api/mocks";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { AttachmentLimitSetting } from "./AttachmentLimitSetting";

// The row and Hylla's own client run for real; only the desktop answers,
// through Tauri's own IPC mock, as its `hylla_attachment_limits_*` commands
// do. Installed before any module loads: some ask the desktop as they import.
await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("main");
  mocks.mockIPC(() => null);
});

const MB = 1024 * 1024;

beforeAll(() => {
  Element.prototype.scrollIntoView = () => {};
  Element.prototype.hasPointerCapture = () => false;
});

afterEach(() => {
  cleanup();
  clearMocks();
});

/**
 * The desktop holding `start` as its attachment limit. Its set command
 * stores what it is sent, or throws `refuse`'s words, storing nothing.
 */
function desk(start: number | null, refuse: string | null = null) {
  const stored = { current: start };
  const d = desktop({
    hylla_attachment_limits_get: () =>
      stored.current === null ? null : { max_bytes: stored.current },
    hylla_attachment_limits_set: ({ limits }) => {
      if (refuse !== null) throw refuse;
      stored.current = (limits as { max_bytes: number }).max_bytes;
      return { max_bytes: stored.current };
    },
  });
  return { client: d.client, stored };
}

async function mount(d: ReturnType<typeof desk>) {
  await act(async () => {
    render(<AttachmentLimitSetting client={d.client} />);
  });
}

async function open() {
  fireEvent.keyDown(
    screen.getByRole("combobox", { name: "Largest attachment" }),
    { key: "ArrowDown" },
  );
  return within(await screen.findByRole("listbox")).getAllByRole("option");
}

describe("largest attachment", () => {
  it("shows the stored limit and stores the size picked", async () => {
    const d = desk(25 * MB);
    await mount(d);
    expect(
      screen.getByRole("combobox", { name: "Largest attachment" }).textContent,
    ).toBe("25 MB");
    const options = await open();
    expect(options.map((o) => o.textContent)).toEqual([
      "1 MB",
      "5 MB",
      "25 MB",
      "100 MB",
      "500 MB",
    ]);
    await act(async () => {
      fireEvent.click(options[3]);
    });
    expect(d.stored.current).toBe(100 * MB);
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("keeps a size set elsewhere in the list", async () => {
    await mount(desk(3 * MB));
    expect((await open()).map((o) => o.textContent)).toContain("3 MB");
  });

  it("says plainly when no limit is set", async () => {
    await mount(desk(null));
    const alert = screen.getByRole("alert");
    expect(alert.getAttribute("data-tone")).toBe("error");
    expect(alert.textContent).toBe(
      "No limit is set, so no file can be attached. Pick one.",
    );
  });

  it("a refused save is said, never dropped", async () => {
    const d = desk(
      25 * MB,
      "The largest attachment must be more than 0 bytes.",
    );
    await mount(d);
    const options = await open();
    await act(async () => {
      fireEvent.click(options[0]);
    });
    expect(screen.getByRole("alert").textContent).toBe(
      "Not saved. The largest attachment must be more than 0 bytes.",
    );
    expect(d.stored.current).toBe(25 * MB);
  });
});
