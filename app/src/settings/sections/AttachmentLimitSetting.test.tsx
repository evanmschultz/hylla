// @vitest-environment jsdom

import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  within,
} from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { AttachmentLimitSetting } from "./AttachmentLimitSetting";

const MB = 1024 * 1024;

beforeAll(() => {
  Element.prototype.scrollIntoView = () => {};
  Element.prototype.hasPointerCapture = () => false;
});

afterEach(cleanup);

function clientWith(start: number | null) {
  const stored = { current: start };
  return {
    stored,
    attachmentLimitsGet: vi.fn(async () => stored.current),
    attachmentLimitsSet: vi.fn(async (maxBytes: number) => {
      stored.current = maxBytes;
      return maxBytes;
    }),
  };
}

async function mount(client: ReturnType<typeof clientWith>) {
  await act(async () => {
    render(<AttachmentLimitSetting client={client} />);
  });
}

function open() {
  fireEvent.keyDown(
    screen.getByRole("combobox", { name: "Largest attachment" }),
    { key: "ArrowDown" },
  );
  return within(screen.getByRole("listbox")).getAllByRole("option");
}

describe("largest attachment", () => {
  it("shows the stored limit and stores the size picked", async () => {
    const client = clientWith(25 * MB);
    await mount(client);
    expect(
      screen.getByRole("combobox", { name: "Largest attachment" }).textContent,
    ).toBe("25 MB");
    const options = open();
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
    expect(client.attachmentLimitsSet).toHaveBeenCalledWith(100 * MB);
    expect(client.stored.current).toBe(100 * MB);
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("keeps a size set elsewhere in the list", async () => {
    await mount(clientWith(3 * MB));
    expect(open().map((o) => o.textContent)).toContain("3 MB");
  });

  it("says plainly when no limit is set", async () => {
    await mount(clientWith(null));
    const alert = screen.getByRole("alert");
    expect(alert.getAttribute("data-tone")).toBe("error");
    expect(alert.textContent).toBe(
      "No limit is set, so no file can be attached. Pick one.",
    );
  });

  it("a refused save is said, never dropped", async () => {
    const client = clientWith(25 * MB);
    client.attachmentLimitsSet.mockRejectedValueOnce(
      new Error("The largest attachment must be more than 0 bytes."),
    );
    await mount(client);
    const options = open();
    await act(async () => {
      fireEvent.click(options[0]);
    });
    expect(screen.getByRole("alert").textContent).toBe(
      "Not saved. The largest attachment must be more than 0 bytes.",
    );
    expect(client.stored.current).toBe(25 * MB);
  });
});
