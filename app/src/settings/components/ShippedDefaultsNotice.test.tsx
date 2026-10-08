// @vitest-environment jsdom

import type { HyllaClient, ShippedDifference } from "@/lib/hylla";
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { changedFields, ShippedDefaultsNotice } from "./ShippedDefaultsNotice";

afterEach(cleanup);

const RUST: ShippedDifference = {
  id: "lsp_servers/rust",
  set: "lsp_servers",
  key: "rust",
  yours: {
    candidates: [{ command: "rust-analyzer", ready_signals: [] }],
    root_markers: ["Cargo.toml", "Cargo.lock"],
  },
  shipped: {
    candidates: [
      {
        command: "rust-analyzer",
        ready_signals: [{ method: "experimental/serverStatus" }],
      },
    ],
    root_markers: ["Cargo.toml", "rust-project.json"],
  },
};

function fake(rows: ShippedDifference[]) {
  let stored = rows;
  const shippedReset = vi.fn(async (id: string) => {
    stored = stored.filter((r) => r.id !== id);
  });
  const client = {
    shippedDifferences: vi.fn(async () => stored),
    shippedReset,
  } as unknown as HyllaClient;
  return { client, shippedReset };
}

describe("changedFields", () => {
  it("lists only the fields that differ, sorted", () => {
    expect(
      changedFields({ a: 1, b: [1], c: "x" }, { a: 1, b: [2], d: true }).map(
        (c) => c.field,
      ),
    ).toEqual(["b", "c", "d"]);
  });

  it("marks a field one side lacks as not set", () => {
    const [c] = changedFields({}, { d: true });
    expect(c).toEqual({ field: "d", yours: "not set", shipped: "true" });
  });
});

describe("ShippedDefaultsNotice", () => {
  it("renders nothing when every setting matches", async () => {
    const { client } = fake([]);
    const { container } = render(<ShippedDefaultsNotice client={client} />);
    await waitFor(() => expect(client.shippedDifferences).toHaveBeenCalled());
    expect(container.innerHTML).toBe("");
  });

  it("says how many differ, shows both sides on request, and resets after one confirm", async () => {
    const { client, shippedReset } = fake([RUST]);
    render(<ShippedDefaultsNotice client={client} />);

    const line = await screen.findByText(
      "1 setting differs from the new defaults",
    );
    const shown = () =>
      screen
        .queryAllByText("Your edit")
        .filter((el) => el.closest("[hidden]") === null);
    expect(shown()).toHaveLength(0);

    const review = screen.getByRole("button", {
      name: "Show 1 setting differs from the new defaults",
    });
    expect(review.getAttribute("aria-expanded")).toBe("false");
    // The line's own words open it, not only its arrow (DL-564).
    fireEvent.click(line);
    expect(review.getAttribute("aria-expanded")).toBe("true");
    expect(shown()).toHaveLength(2);
    expect(screen.getByText("root_markers")).toBeTruthy();
    expect(screen.getByText("Language server", { exact: false })).toBeTruthy();
    // The state is aria-expanded, so a second press closes it.
    fireEvent.click(review);
    expect(review.getAttribute("aria-expanded")).toBe("false");
    expect(shown()).toHaveLength(0);
    fireEvent.click(line);

    fireEvent.click(screen.getByRole("button", { name: "Use new default" }));
    expect(shippedReset).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: "Replace" }));
    await waitFor(() =>
      expect(shippedReset).toHaveBeenCalledWith("lsp_servers/rust"),
    );
    await waitFor(() =>
      expect(
        screen.queryByText("1 setting differs from the new defaults"),
      ).toBeNull(),
    );
  });

  it("keeps the edit when the user backs out", async () => {
    const { client, shippedReset } = fake([RUST]);
    render(<ShippedDefaultsNotice client={client} />);
    fireEvent.click(
      await screen.findByRole("button", { name: /^Show 1 setting differs/ }),
    );
    fireEvent.click(screen.getByRole("button", { name: "Use new default" }));
    // The pressed button is gone; focus lands on the safe answer, not the page.
    const keep = screen.getByRole("button", { name: "Keep mine" });
    expect(document.activeElement).toBe(keep);
    fireEvent.click(keep);
    expect(shippedReset).not.toHaveBeenCalled();
    expect(document.activeElement).toBe(
      screen.getByRole("button", { name: "Use new default" }),
    );
  });

  it("shows a failed check and a failed reset as alerts", async () => {
    const broken = {
      shippedDifferences: vi.fn(async () => {
        throw new Error("settings.db is locked");
      }),
    } as unknown as HyllaClient;
    render(<ShippedDefaultsNotice client={broken} />);
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain("settings.db is locked");
    expect(alert.getAttribute("data-tone")).toBe("error");
    cleanup();

    const refusing = {
      shippedDifferences: vi.fn(async () => [RUST]),
      shippedReset: vi.fn(async () => {
        throw new Error(
          "`lsp_servers/rust` has no shipped default to reset to",
        );
      }),
    } as unknown as HyllaClient;
    render(<ShippedDefaultsNotice client={refusing} />);
    fireEvent.click(
      await screen.findByRole("button", { name: /^Show 1 setting differs/ }),
    );
    fireEvent.click(screen.getByRole("button", { name: "Use new default" }));
    fireEvent.click(screen.getByRole("button", { name: "Replace" }));
    const failed = await screen.findByRole("alert");
    expect(failed.textContent).toContain("Could not reset rust");
  });
});
