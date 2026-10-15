// @vitest-environment jsdom

import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { act } from "react";
import { afterEach, describe, expect, it } from "vitest";
import {
  clearDesktop,
  NETWORK_CHECK_SHIPPED,
  pairingDesktop,
} from "./desktop.test-support";
import { NetworkCheckSetting, type NetworkCheckView } from "./NetworkCheck";

afterEach(async () => {
  cleanup();
  await clearDesktop();
});

/** The row as the desktop keeps it: each save is what the next read answers. */
function row(start: NetworkCheckView) {
  let view = start;
  return pairingDesktop({
    remote_link_network_check_show: () => view,
    remote_link_network_check_save: ({ everyMs }) => {
      view = { ...view, everyMs: everyMs as number, problem: null };
      return view;
    },
  });
}

const field = () =>
  screen.getByLabelText(
    /check for a network change every/i,
  ) as HTMLInputElement;

async function mounted(): Promise<void> {
  render(<NetworkCheckSetting />);
  await act(async () => {});
}

async function saveAs(text: string): Promise<void> {
  fireEvent.change(field(), { target: { value: text } });
  await act(async () => {
    fireEvent.click(screen.getByRole("button", { name: "Save network check" }));
  });
}

describe("the network check in Settings › Pairing", () => {
  it("shows the saved value and saves a new one", async () => {
    const desktop = row({ ...NETWORK_CHECK_SHIPPED, everyMs: 2500 });
    await mounted();
    const shown = field().value;
    await saveAs("750");
    expect({
      shown,
      sent: desktop.calls("remote_link_network_check_save"),
      after: field().value,
      saved: screen.getByRole("status").textContent,
      alerts: screen.queryAllByRole("alert").length,
    }).toEqual({
      shown: "2500",
      sent: [{ everyMs: 750 }],
      after: "750",
      saved: "Saved.",
      alerts: 0,
    });
  });

  // The ruling: a missing or unreadable row is shown loudly, never filled in
  // quietly. Saving is the repair.
  it("a missing row is said in red, and saving the offered value repairs it", async () => {
    row({
      everyMs: null,
      shippedMs: 1000,
      problem:
        "The network check is missing, so a network change is seen late.\nsettings `phone_link_network_check` has no row. Save a value to add it.",
    });
    await mounted();
    const loud = screen.getByTestId("network-check-problem");
    const said = {
      role: loud.getAttribute("role"),
      tone: loud.getAttribute("data-tone"),
      text: loud.textContent,
      offered: field().value,
      unsaved: screen.queryByText("Not saved yet.") !== null,
    };
    await saveAs(field().value);
    expect({
      said,
      gone: screen.queryByTestId("network-check-problem"),
    }).toEqual({
      said: {
        role: "alert",
        tone: "error",
        text: "The network check is missing, so a network change is seen late.",
        offered: "1000",
        unsaved: true,
      },
      gone: null,
    });
  });

  it("an unreadable row names why under Details", async () => {
    row({
      everyMs: null,
      shippedMs: 1000,
      problem:
        "The network check can't be read, so a network change is seen late.\nsettings `phone_link_network_check`: every_ms: invalid value: integer `0`",
    });
    await mounted();
    expect({
      headline: screen.getByTestId("network-check-problem").textContent,
      details: screen.getByTestId("problem-details").textContent,
    }).toEqual({
      headline:
        "The network check can't be read, so a network change is seen late.",
      details: expect.stringContaining("integer `0`"),
    });
  });

  // The ruling: under 250 ms costs CPU (about 30% of a core at 1 ms), so the
  // panel says so in plain words; the value is never clamped.
  it("says under 250 ms costs CPU, and still saves the value as typed", async () => {
    const desktop = row(NETWORK_CHECK_SHIPPED);
    await mounted();
    const atShipped = screen.queryByTestId("network-check-cost");
    fireEvent.change(field(), { target: { value: "250" } });
    const atBound = screen.queryByTestId("network-check-cost");
    await saveAs("1");
    const warning = screen.getByTestId("network-check-cost");
    expect({
      atShipped,
      atBound,
      text: warning.textContent,
      tone: warning.getAttribute("data-tone"),
      described: field()
        .getAttribute("aria-describedby")
        ?.split(" ")
        .includes(warning.id),
      sent: desktop.calls("remote_link_network_check_save"),
      after: field().value,
    }).toEqual({
      atShipped: null,
      atBound: null,
      text: "Under 250 ms uses more CPU. At 1 ms it used about 30% of one core.",
      tone: null,
      described: true,
      sent: [{ everyMs: 1 }],
      after: "1",
    });
  });

  it("refuses 0 and words before anything is sent", async () => {
    const desktop = row(NETWORK_CHECK_SHIPPED);
    await mounted();
    await saveAs("0");
    const zero = screen.getByRole("alert").textContent;
    await saveAs("1s");
    expect({
      zero,
      words: screen.getByRole("alert").textContent,
      invalid: field().getAttribute("aria-invalid"),
      sent: desktop.calls("remote_link_network_check_save"),
    }).toEqual({
      zero: "Check every: use a whole number of milliseconds, 1 or more.",
      words: "Check every: use a whole number of milliseconds, 1 or more.",
      invalid: "true",
      sent: [],
    });
  });
});
