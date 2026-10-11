// @vitest-environment jsdom

import { type Answer, desktop } from "@/features/kanban/desktop.test-support";
import type { ShippedDifference } from "@/lib/hylla";
import { clearMocks } from "@tauri-apps/api/mocks";
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { changedFields, ShippedDefaultsNotice } from "./ShippedDefaultsNotice";

afterEach(() => {
  cleanup();
  clearMocks();
});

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

/**
 * Hylla's own client on a desktop that holds `rows` and drops one on reset,
 * as `hylla_shipped_differences` and `hylla_shipped_reset` do.
 */
function fake(rows: ShippedDifference[], more: Record<string, Answer> = {}) {
  let stored = rows;
  const d = desktop({
    hylla_shipped_differences: () => stored,
    hylla_shipped_reset: ({ id }) => {
      stored = stored.filter((r) => r.id !== id);
      return null;
    },
    ...more,
  });
  return {
    client: d.client,
    differences: () => d.calls("hylla_shipped_differences").length,
    resets: () => d.calls("hylla_shipped_reset"),
  };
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
    const { client, differences } = fake([]);
    const { container } = render(<ShippedDefaultsNotice client={client} />);
    await waitFor(() => expect(differences()).toBeGreaterThan(0));
    expect(container.innerHTML).toBe("");
  });

  it("says how many differ, shows both sides on request, and resets after one confirm", async () => {
    const { client, resets } = fake([RUST]);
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
    expect(resets()).toEqual([]);
    fireEvent.click(screen.getByRole("button", { name: "Replace" }));
    await waitFor(() => expect(resets()).toEqual([{ id: "lsp_servers/rust" }]));
    await waitFor(() =>
      expect(
        screen.queryByText("1 setting differs from the new defaults"),
      ).toBeNull(),
    );
  });

  it("keeps the edit when the user backs out", async () => {
    const { client, resets } = fake([RUST]);
    render(<ShippedDefaultsNotice client={client} />);
    fireEvent.click(
      await screen.findByRole("button", { name: /^Show 1 setting differs/ }),
    );
    fireEvent.click(screen.getByRole("button", { name: "Use new default" }));
    // The pressed button is gone; focus lands on the safe answer, not the page.
    const keep = screen.getByRole("button", { name: "Keep mine" });
    expect(document.activeElement).toBe(keep);
    fireEvent.click(keep);
    expect(resets()).toEqual([]);
    expect(document.activeElement).toBe(
      screen.getByRole("button", { name: "Use new default" }),
    );
  });

  it("shows a failed check and a failed reset as alerts", async () => {
    const broken = fake([], {
      hylla_shipped_differences: () => {
        throw "settings.db is locked";
      },
    });
    render(<ShippedDefaultsNotice client={broken.client} />);
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain("settings.db is locked");
    expect(alert.getAttribute("data-tone")).toBe("error");
    cleanup();

    const refusing = fake([RUST], {
      hylla_shipped_reset: () => {
        throw "`lsp_servers/rust` has no shipped default to reset to";
      },
    });
    render(<ShippedDefaultsNotice client={refusing.client} />);
    fireEvent.click(
      await screen.findByRole("button", { name: /^Show 1 setting differs/ }),
    );
    fireEvent.click(screen.getByRole("button", { name: "Use new default" }));
    fireEvent.click(screen.getByRole("button", { name: "Replace" }));
    const failed = await screen.findByRole("alert");
    expect(failed.textContent).toContain("Could not reset rust");
  });
});
