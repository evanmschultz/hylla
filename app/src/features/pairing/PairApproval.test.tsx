// @vitest-environment jsdom

import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { act } from "react";
import { afterEach, describe, expect, it } from "vitest";
import {
  type AnsweredIn,
  type PairApprovalClient,
  PairApproval,
} from "./PairApproval";
import type { PairRequest } from "./PairingPanel";

afterEach(cleanup);

const ASKING: PairRequest = {
  id: "7",
  label: "Evan's iPhone",
  fingerprint: "4444:5555:6666:7777:8888:9999:aaaa:bbbb",
  code: "482 913",
};

const RACER: PairRequest = {
  id: "8",
  label: "Evan's iPhone",
  fingerprint: "cccc:dddd:eeee:ffff:0000:1111:2222:3333",
  code: "071 556",
};

/** The backend's list, its change event, and what reached the owner outside the window. */
class Fake implements PairApprovalClient {
  requests: PairRequest[] = [];
  listener: ((now: PairRequest[]) => void) | null = null;
  decided: [string, boolean][] = [];
  alerted: string[] = [];
  focus = true;
  refuse: string | null = null;
  /** Where the backend says a scan is answered. */
  where: AnsweredIn = { panel: false, focused: false };
  front: (() => void) | null = null;

  waiting = async () => this.requests;
  onChange = async (listener: (now: PairRequest[]) => void) => {
    this.listener = listener;
    return () => {
      this.listener = null;
    };
  };
  decide = async (id: string, allow: boolean) => {
    if (this.refuse !== null) throw new Error(this.refuse);
    this.decided.push([id, allow]);
    this.listener?.([]);
  };
  alert = async (request: PairRequest) => {
    this.alerted.push(request.code);
  };
  focused = () => this.focus;
  answeredIn = async () => this.where;
  onFocus = (listener: () => void) => {
    this.front = listener;
    return () => {
      this.front = null;
    };
  };

  async change(now: PairRequest[]): Promise<void> {
    this.requests = now;
    await act(async () => this.listener?.(now));
  }

  async toFront(): Promise<void> {
    await act(async () => this.front?.());
  }
}

async function mounted(fake: Fake): Promise<void> {
  render(<PairApproval client={fake} />);
  await act(async () => {});
}

describe("a phone asking to pair is asked about in front, at once", () => {
  it("shows the phone's code large with Allow and Deny, and Allow answers that phone", async () => {
    const fake = new Fake();
    await mounted(fake);
    expect(screen.queryByRole("alertdialog")).toBe(null);

    await fake.change([ASKING]);

    const dialog = await screen.findByRole("alertdialog");
    expect(dialog.textContent).toContain(
      "Allow “Evan's iPhone” to use this computer?",
    );
    expect(screen.getByTestId("pair-approval-code").textContent).toBe(
      "482 913",
    );
    // Deny, never Allow, takes Enter by default.
    expect(document.activeElement?.textContent).toBe("Deny");
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Allow" }));
    });
    expect(fake.decided).toEqual([["7", true]]);
    expect(screen.queryByRole("alertdialog")).toBe(null);
  });

  it("a phone already waiting when the window opens is asked about too", async () => {
    const fake = new Fake();
    fake.requests = [ASKING];
    await mounted(fake);
    expect(await screen.findByRole("alertdialog")).toBeTruthy();
  });

  it("tells the owner outside the window only when it is not in front, once per phone", async () => {
    const fake = new Fake();
    await mounted(fake);
    await fake.change([ASKING]);
    fake.focus = false;
    await fake.change([ASKING, RACER]);
    await fake.change([ASKING, RACER]);
    expect(fake.alerted).toEqual(["071 556"]);
    expect(
      screen.getByText("2 phones are waiting. Allow only yours."),
    ).toBeTruthy();
  });

  it("Deny answers no, and a failed answer is shown rather than lost", async () => {
    const fake = new Fake();
    await mounted(fake);
    await fake.change([ASKING]);
    fake.refuse = "That phone stopped waiting. Scan the code again.";
    await act(async () => {
      fireEvent.click(await screen.findByRole("button", { name: "Deny" }));
    });
    expect(screen.getByRole("alert").textContent).toContain(
      "That phone stopped waiting.",
    );
    fake.refuse = null;
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Deny" }));
    });
    expect(fake.decided).toEqual([["7", false]]);
  });

  it("Escape puts the question away until another phone asks", async () => {
    const fake = new Fake();
    await mounted(fake);
    await fake.change([ASKING]);
    const dialog = await screen.findByRole("alertdialog");
    fireEvent.keyDown(dialog, { key: "Escape" });
    await act(async () => {});
    expect(screen.queryByRole("alertdialog")).toBe(null);
    await fake.change([ASKING, RACER]);
    expect(await screen.findByRole("alertdialog")).toBeTruthy();
  });
});

describe("one question in one place", () => {
  it("stays quiet while the Settings window shows the code and asks there", async () => {
    const fake = new Fake();
    fake.focus = false;
    fake.where = { panel: true, focused: true };
    await mounted(fake);
    await fake.change([ASKING]);
    expect({
      dialog: screen.queryByRole("alertdialog"),
      alerted: fake.alerted,
    }).toEqual({ dialog: null, alerted: [] });
  });

  it("with the panel up but the app behind another, calls the owner without a dialog", async () => {
    const fake = new Fake();
    fake.focus = false;
    fake.where = { panel: true, focused: false };
    await mounted(fake);
    await fake.change([ASKING]);
    expect({
      dialog: screen.queryByRole("alertdialog"),
      alerted: fake.alerted,
    }).toEqual({ dialog: null, alerted: ["482 913"] });
  });

  it("asks here once Settings closes over a phone still waiting", async () => {
    const fake = new Fake();
    fake.where = { panel: true, focused: true };
    await mounted(fake);
    await fake.change([ASKING]);
    const before = screen.queryByRole("alertdialog");
    fake.where = { panel: false, focused: false };
    await fake.toFront();
    expect({
      before,
      after: screen.getByTestId("pair-approval-code").textContent,
      alerted: fake.alerted,
    }).toEqual({ before: null, after: "482 913", alerted: [] });
  });

  it("asks here when it cannot learn where the panel is, and says why", async () => {
    const fake = new Fake();
    fake.answeredIn = async () => {
      throw new Error("remote_pair_answered_in failed");
    };
    await mounted(fake);
    await fake.change([ASKING]);
    expect({
      code: screen.getByTestId("pair-approval-code").textContent,
      problem: screen.getByRole("alert").textContent,
    }).toEqual({ code: "482 913", problem: "remote_pair_answered_in failed" });
  });
});
