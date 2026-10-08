// @vitest-environment jsdom

import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { act } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
  type AnsweredIn,
  PairApproval,
  type PairApprovalClient,
  tauriPairApprovalClient,
} from "./PairApproval";
import type { PairRequest } from "./PairingPanel";
import type {
  PhoneLinkSettings,
  PhoneLinkSettingsClient,
  PhoneLinkSettingsView,
} from "./PhoneLinkSettings";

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

const FULL_APP = ["pty_open", "shell_run_command"];

/** The phone link row, saved as the backend saves it. */
function row(commands: string[]) {
  let saved: PhoneLinkSettings = {
    enabled: true,
    listen: "100.101.102.103:4960",
    commands,
    tuning: {},
  };
  const view = (): PhoneLinkSettingsView => ({
    settings: saved,
    unreadable: null,
    listening: true,
    stopped: false,
    problem: null,
    shipped: { ...saved, enabled: false, listen: null, commands: [] },
    fullAppCommands: FULL_APP,
    missingShipped: [],
    suggestedPort: 4960,
    alwaysAllowed: [],
  });
  return {
    settings: vi.fn(async () => view()),
    saveSettings: vi.fn(async (s: PhoneLinkSettings) => {
      saved = s;
      return view();
    }),
    addresses: vi.fn(async () => []),
    commands: () => saved.commands,
  };
}

async function mounted(
  fake: Fake,
  scope: PhoneLinkSettingsClient = row(["pty_open"]),
  openPairing: () => void = () => {},
): Promise<void> {
  render(
    <PairApproval client={fake} scope={scope} openPairing={openPairing} />,
  );
  await act(async () => {});
}

async function allow(fake: Fake): Promise<void> {
  await fake.change([ASKING]);
  await act(async () => {
    fireEvent.click(await screen.findByRole("button", { name: "Allow" }));
  });
}

describe("allowing a phone that may start nothing", () => {
  it("asks right then whether it may use the whole app, and Allow saves that", async () => {
    const fake = new Fake();
    const scope = row([]);
    await mounted(fake, scope);

    await allow(fake);

    const dialog = screen.getByRole("alertdialog");
    expect(dialog.textContent).toContain(
      "Let “Evan's iPhone” use the whole app?",
    );
    expect(document.activeElement?.textContent).toBe("Allow");
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Allow" }));
    });
    expect({
      decided: fake.decided,
      commands: scope.commands(),
      dialog: screen.queryByRole("alertdialog"),
    }).toEqual({ decided: [["7", true]], commands: FULL_APP, dialog: null });
  });

  it("Choose less opens the pairing settings and saves nothing", async () => {
    const fake = new Fake();
    const scope = row([]);
    const openPairing = vi.fn();
    await mounted(fake, scope, openPairing);
    await allow(fake);

    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Choose less" }));
    });

    expect({
      opened: openPairing.mock.calls.length,
      saves: scope.saveSettings.mock.calls.length,
      dialog: screen.queryByRole("alertdialog"),
    }).toEqual({ opened: 1, saves: 0, dialog: null });
  });

  it("a save that fails says why and keeps the question", async () => {
    const fake = new Fake();
    const scope = row([]);
    scope.saveSettings.mockRejectedValueOnce({
      errors: ["settings.db locked"],
    });
    await mounted(fake, scope);
    await allow(fake);

    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Allow" }));
    });

    expect(screen.getByRole("alert").textContent).toContain(
      "settings.db locked",
    );
    expect(screen.getByTestId("phone-scope-ask")).toBeTruthy();
  });

  it("a phone that may already start something is not asked", async () => {
    const fake = new Fake();
    const scope = row(["pty_open"]);
    await mounted(fake, scope);

    await allow(fake);

    expect(screen.queryByRole("alertdialog")).toBe(null);
    expect(scope.saveSettings).not.toHaveBeenCalled();
  });

  it("Deny never asks", async () => {
    const fake = new Fake();
    const scope = row([]);
    await mounted(fake, scope);
    await fake.change([ASKING]);

    await act(async () => {
      fireEvent.click(await screen.findByRole("button", { name: "Deny" }));
    });

    expect(screen.queryByRole("alertdialog")).toBe(null);
    expect(scope.settings).not.toHaveBeenCalled();
  });
});

// The dialog fades out, and it stays on screen while it does: whatever it
// shows then is read. jsdom computes no animation, so the dialog is given its
// enter and exit animations here, and jsdom never ending one holds the closing
// dialog where the test can read it.
describe("a closing dialog keeps saying what it said", () => {
  afterEach(() => {
    vi.restoreAllMocks();
  });
  function animated(): void {
    const real = window.getComputedStyle.bind(window);
    vi.spyOn(window, "getComputedStyle").mockImplementation((el, pseudo) => {
      const style = real(el, pseudo);
      if (el.getAttribute("role") !== "alertdialog") return style;
      // Read when asked, as a live computed style is.
      return new Proxy(style, {
        get: (target, key) =>
          key === "animationName"
            ? el.getAttribute("data-state") === "open"
              ? "enter"
              : "exit"
            : Reflect.get(target, key),
      });
    });
  }

  it("after the whole app is allowed", async () => {
    animated();
    const fake = new Fake();
    await mounted(fake, row([]));
    await allow(fake);

    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Allow" }));
    });

    const closing = document.querySelector(
      '[role="alertdialog"][data-state="closed"]',
    );
    expect(closing?.textContent).toContain(
      "Let “Evan's iPhone” use the whole app?",
    );
    expect(closing?.textContent).not.toContain("A device");
  });

  it("after Deny", async () => {
    animated();
    const fake = new Fake();
    await mounted(fake, row([]));
    await fake.change([ASKING]);

    await act(async () => {
      fireEvent.click(await screen.findByRole("button", { name: "Deny" }));
    });

    const closing = document.querySelector(
      '[role="alertdialog"][data-state="closed"]',
    );
    expect(closing?.textContent).toContain(
      "Allow “Evan's iPhone” to use this computer?",
    );
    expect(closing?.textContent).toContain("482 913");
  });
});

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
      screen.getByText("2 devices are waiting. Allow only yours."),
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

describe("the desktop's way to reach the owner", () => {
  afterEach(() => {
    clearMocks();
    vi.unstubAllGlobals();
  });

  it("posts the notice and bounces the dock only through the desktop, which holds a test build back", async () => {
    // Not yet asked: the plugin reads the answer from the desktop.
    vi.stubGlobal("Notification", { permission: "default" });
    const sent: { cmd: string; args: unknown }[] = [];
    mockWindows("main");
    mockIPC((cmd, args) => {
      sent.push({ cmd, args });
      if (cmd === "plugin:notification|is_permission_granted") return true;
      if (cmd === "hylla_system_notice") return null;
      if (cmd === "call_attention_to_window") return null;
      throw new Error(`the test's desktop has no ${cmd}`);
    });
    await tauriPairApprovalClient.alert(ASKING);
    expect(sent).toEqual([
      { cmd: "plugin:notification|is_permission_granted", args: {} },
      {
        cmd: "hylla_system_notice",
        args: {
          title: "A device wants to pair",
          body: "Code 482 913. Open Hylla to allow or deny.",
          target: null,
        },
      },
      { cmd: "call_attention_to_window", args: {} },
    ]);
  });
});
