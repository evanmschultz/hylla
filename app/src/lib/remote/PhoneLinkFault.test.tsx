// @vitest-environment jsdom

import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { act } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { PhoneLinkFault, type PhoneLinkFaultClient } from "./PhoneLinkFault";

afterEach(cleanup);

const FAULT =
  "Phone link is off: settings row `phone_link` cannot be read. Fix: save it again in Settings > Phone link.";

/** Answers `now` on mount; `push` stands in for the backend's event. */
function client(now: string | null) {
  let listener: ((fault: string | null) => void) | null = null;
  const c = {
    fault: vi.fn(async () => now),
    onFault: vi.fn(async (l: (fault: string | null) => void) => {
      listener = l;
      return () => {};
    }),
  } satisfies PhoneLinkFaultClient;
  const push = async (fault: string | null) => {
    await act(async () => listener?.(fault));
  };
  return { c, push };
}

describe("PhoneLinkFault", () => {
  it("shows the launch's fault read on mount, opens settings, and clears when it clears", async () => {
    const { c, push } = client(FAULT);
    const onOpenSettings = vi.fn();
    await act(async () => {
      render(<PhoneLinkFault client={c} onOpenSettings={onOpenSettings} />);
    });
    const announced = screen.getByRole("alert").textContent;
    const tone = screen
      .getByTestId("phone-link-fault")
      .getAttribute("data-tone");

    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Phone link error" }));
    });
    const detail = screen.getByRole("dialog").textContent;
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Open settings" }));
    });
    await push(null);

    expect({
      announced,
      tone,
      detail,
      opened: onOpenSettings.mock.calls.length,
      after: screen.queryByRole("alert"),
    }).toEqual({
      announced: FAULT,
      tone: "error",
      detail: `${FAULT}Open settings`,
      opened: 1,
      after: null,
    });
  });

  it("renders nothing while the link is fine, then a fault as it arrives", async () => {
    const { c, push } = client(null);
    await act(async () => {
      render(<PhoneLinkFault client={c} onOpenSettings={() => {}} />);
    });
    const before = screen.queryByRole("alert");
    await push(FAULT);

    expect({
      before,
      label: screen.getByRole("button", { name: "Phone link error" }) !== null,
    }).toEqual({ before: null, label: true });
  });
});
