// @vitest-environment jsdom

import { REMOTE_PAIR_REQUESTS_EVENT } from "@/lib/remote/PhoneWaiting";
import { emit } from "@tauri-apps/api/event";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { act } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  clearDesktop,
  type PairingDesktop,
  pairingDesktop,
  phoneLinkRow,
} from "./desktop.test-support";
import type { AnsweredIn } from "./PairApproval";
import { PairApproval } from "./PairApproval";
import type { PairRequest } from "./PairingPanel";
import type {
  PhoneLinkSettings,
  PhoneLinkSettingsView,
} from "./PhoneLinkSettings";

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

const FULL_APP = ["pty_open", "shell_run_command"];

/** `remote_link_settings_show`'s answer for a row that is on and listening. */
function view(saved: PhoneLinkSettings | null): PhoneLinkSettingsView {
  return {
    settings: saved,
    unreadable: null,
    listening: true,
    stopped: false,
    problem: null,
    shipped: {
      enabled: false,
      listen: null,
      commands: [],
      tuning: {},
    },
    fullAppCommands: FULL_APP,
    missingShipped: [],
    suggestedPort: 4960,
    alwaysAllowed: [],
  };
}

type Desk = PairingDesktop & {
  /** The phones waiting change, and the desktop says so. */
  change: (now: PairRequest[]) => Promise<void>;
  /** Where the desktop says a scan is answered. */
  where: (now: AnsweredIn) => void;
  /** `remote_pairing_decide` refuses with `why`, or answers again with `null`. */
  refuse: (why: string | null) => void;
  /** Every `(id, allow)` that landed, oldest first. */
  decided: () => [unknown, unknown][];
  /** The code in each system notice posted, oldest first. */
  alerted: () => unknown[];
  /** What a paired phone may start, as stored now. */
  commands: () => string[] | undefined;
};

/**
 * The desktop behind the main window's dialog: the phones waiting, where a
 * scan is answered, the system notice and dock bounce, and the phone link
 * row the scope question reads and saves. A decision takes the phone off the
 * list and tells every window, as the remote module does.
 */
function desktop(commands: string[] = ["pty_open"]): Desk {
  let requests: PairRequest[] = [];
  let where: AnsweredIn = { panel: false, focused: false };
  let refused: string | null = null;
  const decided: [unknown, unknown][] = [];
  const row = phoneLinkRow(
    {
      enabled: true,
      listen: "100.101.102.103:4960",
      commands,
      tuning: {},
    },
    view,
  );
  const d = pairingDesktop({
    remote_pair_requests: () => requests,
    remote_pair_answered_in: () => where,
    remote_pairing_decide: ({ id, allow }) => {
      if (refused !== null) throw refused;
      decided.push([id, allow]);
      requests = requests.filter((r) => r.id !== id);
      void emit(REMOTE_PAIR_REQUESTS_EVENT, requests);
      return { state: "off" };
    },
    "plugin:notification|is_permission_granted": () => true,
    hylla_system_notice: () => null,
    call_attention_to_window: () => null,
    ...row.answers,
    remote_link_addresses: () => [],
  });
  return {
    ...d,
    change: async (now) => {
      requests = now;
      await d.broadcast(REMOTE_PAIR_REQUESTS_EVENT, now);
      await settle();
    },
    where: (now) => {
      where = now;
    },
    refuse: (why) => {
      refused = why;
    },
    decided: () => decided,
    alerted: () =>
      d
        .calls("hylla_system_notice")
        .map(({ body }) => /^Code (.+)\. Open/.exec(String(body))?.[1]),
    commands: () => row.row()?.commands,
  };
}

/** Lets every answer the desktop gave reach the screen. */
async function settle(): Promise<void> {
  await act(async () => {
    await new Promise((r) => setTimeout(r, 0));
  });
}

/** Whether this window is in front, as the browser answers it. */
let front = true;

beforeEach(() => {
  front = true;
  vi.spyOn(document, "hasFocus").mockImplementation(() => front);
  // Not yet asked: the notification plugin reads the answer from the desktop.
  vi.stubGlobal("Notification", { permission: "default" });
});

afterEach(async () => {
  cleanup();
  await clearDesktop();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

async function mounted(openPairing: () => void = () => {}): Promise<void> {
  render(<PairApproval openPairing={openPairing} />);
  await settle();
}

async function allow(d: Desk): Promise<void> {
  await d.change([ASKING]);
  await act(async () => {
    fireEvent.click(await screen.findByRole("button", { name: "Allow" }));
  });
  await settle();
}

/** This window comes to the front, as a Settings window closing hands it back. */
async function toFront(): Promise<void> {
  await act(async () => {
    window.dispatchEvent(new Event("focus"));
  });
  await settle();
}

describe("allowing a phone that may start nothing", () => {
  it("asks right then whether it may use the whole app, and Allow saves that", async () => {
    const d = desktop([]);
    await mounted();

    await allow(d);

    const dialog = screen.getByRole("alertdialog");
    expect(dialog.textContent).toContain(
      "Let “Evan's iPhone” use the whole app?",
    );
    expect(document.activeElement?.textContent).toBe("Allow");
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Allow" }));
    });
    expect({
      decided: d.decided(),
      commands: d.commands(),
      dialog: screen.queryByRole("alertdialog"),
    }).toEqual({ decided: [["7", true]], commands: FULL_APP, dialog: null });
  });

  it("Choose less opens the pairing settings and saves nothing", async () => {
    const d = desktop([]);
    const openPairing = vi.fn();
    await mounted(openPairing);
    await allow(d);

    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Choose less" }));
    });

    expect({
      opened: openPairing.mock.calls.length,
      saves: d.calls("remote_link_settings_save").length,
      dialog: screen.queryByRole("alertdialog"),
    }).toEqual({ opened: 1, saves: 0, dialog: null });
  });

  it("a save that fails says why and keeps the question", async () => {
    const d = desktop([]);
    d.answer("remote_link_settings_save", () => {
      throw { errors: ["settings.db locked"] };
    });
    await mounted();
    await allow(d);

    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Allow" }));
    });

    expect(screen.getByRole("alert").textContent).toContain(
      "settings.db locked",
    );
    expect(screen.getByTestId("phone-scope-ask")).toBeTruthy();
  });

  it("a row that cannot be read says why and still asks", async () => {
    const d = desktop([]);
    d.answer("remote_link_settings_show", () => {
      throw "settings.db is locked";
    });
    await mounted();
    await allow(d);

    expect({
      asked: screen.queryByTestId("phone-scope-ask") !== null,
      alert: screen.getByRole("alert").textContent,
    }).toEqual({
      asked: true,
      alert: "Couldn't read what the device may start.\nsettings.db is locked",
    });
  });

  it("a phone that may already start something is not asked", async () => {
    const d = desktop(["pty_open"]);
    await mounted();

    await allow(d);

    expect(screen.queryByRole("alertdialog")).toBe(null);
    expect(d.calls("remote_link_settings_save")).toEqual([]);
  });

  it("Deny never asks", async () => {
    const d = desktop([]);
    await mounted();
    await d.change([ASKING]);

    await act(async () => {
      fireEvent.click(await screen.findByRole("button", { name: "Deny" }));
    });

    expect(screen.queryByRole("alertdialog")).toBe(null);
    expect(d.calls("remote_link_settings_show")).toEqual([]);
  });
});

// The dialog fades out, and it stays on screen while it does: whatever it
// shows then is read. jsdom computes no animation, so the dialog is given its
// enter and exit animations here, and jsdom never ending one holds the closing
// dialog where the test can read it.
describe("a closing dialog keeps saying what it said", () => {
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
    const d = desktop([]);
    await mounted();
    await allow(d);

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
    const d = desktop([]);
    await mounted();
    await d.change([ASKING]);

    await act(async () => {
      fireEvent.click(await screen.findByRole("button", { name: "Deny" }));
    });
    await settle();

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
    const d = desktop();
    await mounted();
    expect(screen.queryByRole("alertdialog")).toBe(null);

    await d.change([ASKING]);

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
    await settle();
    expect(d.decided()).toEqual([["7", true]]);
    expect(screen.queryByRole("alertdialog")).toBe(null);
  });

  it("a phone already waiting when the window opens is asked about too", async () => {
    const d = desktop();
    d.answer("remote_pair_requests", () => [ASKING]);
    await mounted();
    expect(await screen.findByRole("alertdialog")).toBeTruthy();
  });

  it("a malformed first read asks nothing, and the next change still asks", async () => {
    const d = desktop();
    d.answer("remote_pair_requests", () => [{ id: 7 }]);
    await mounted();

    expect(screen.queryByRole("alertdialog")).toBe(null);
    await d.change([ASKING]);
    expect(screen.getByTestId("pair-approval-code").textContent).toBe(
      "482 913",
    );
  });

  it("tells the owner outside the window only when it is not in front, once per phone", async () => {
    const d = desktop();
    await mounted();
    await d.change([ASKING]);
    front = false;
    await d.change([ASKING, RACER]);
    await d.change([ASKING, RACER]);
    expect({
      alerted: d.alerted(),
      bounced: d.calls("call_attention_to_window").length,
    }).toEqual({ alerted: ["071 556"], bounced: 1 });
    expect(
      screen.getByText("2 devices are waiting. Allow only yours."),
    ).toBeTruthy();
  });

  it("Deny answers no, and a failed answer is shown rather than lost", async () => {
    const d = desktop();
    await mounted();
    await d.change([ASKING]);
    d.refuse("That phone stopped waiting. Scan the code again.");
    await act(async () => {
      fireEvent.click(await screen.findByRole("button", { name: "Deny" }));
    });
    expect(screen.getByRole("alert").textContent).toContain(
      "That phone stopped waiting.",
    );
    d.refuse(null);
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Deny" }));
    });
    expect({
      decided: d.decided(),
      sent: d.calls("remote_pairing_decide"),
    }).toEqual({
      decided: [["7", false]],
      sent: [
        { id: "7", allow: false },
        { id: "7", allow: false },
      ],
    });
  });

  it("Escape puts the question away until another phone asks", async () => {
    const d = desktop();
    await mounted();
    await d.change([ASKING]);
    const dialog = await screen.findByRole("alertdialog");
    fireEvent.keyDown(dialog, { key: "Escape" });
    await act(async () => {});
    expect(screen.queryByRole("alertdialog")).toBe(null);
    await d.change([ASKING, RACER]);
    expect(await screen.findByRole("alertdialog")).toBeTruthy();
  });
});

describe("one question in one place", () => {
  it("stays quiet while the Settings window shows the code and asks there", async () => {
    const d = desktop();
    front = false;
    d.where({ panel: true, focused: true });
    await mounted();
    await d.change([ASKING]);
    expect({
      dialog: screen.queryByRole("alertdialog"),
      alerted: d.alerted(),
    }).toEqual({ dialog: null, alerted: [] });
  });

  it("with the panel up but the app behind another, calls the owner without a dialog", async () => {
    const d = desktop();
    front = false;
    d.where({ panel: true, focused: false });
    await mounted();
    await d.change([ASKING]);
    expect({
      dialog: screen.queryByRole("alertdialog"),
      alerted: d.alerted(),
    }).toEqual({ dialog: null, alerted: ["482 913"] });
  });

  it("asks here once Settings closes over a phone still waiting", async () => {
    const d = desktop();
    d.where({ panel: true, focused: true });
    await mounted();
    await d.change([ASKING]);
    const before = screen.queryByRole("alertdialog");
    d.where({ panel: false, focused: false });
    await toFront();
    expect({
      before,
      after: screen.getByTestId("pair-approval-code").textContent,
      alerted: d.alerted(),
    }).toEqual({ before: null, after: "482 913", alerted: [] });
  });

  it("asks here when it cannot learn where the panel is, and says why", async () => {
    const d = desktop();
    d.answer("remote_pair_answered_in", () => {
      throw "remote_pair_answered_in failed";
    });
    await mounted();
    await d.change([ASKING]);
    expect({
      code: screen.getByTestId("pair-approval-code").textContent,
      problem: screen.getByRole("alert").textContent,
    }).toEqual({ code: "482 913", problem: "remote_pair_answered_in failed" });
  });
});

describe("the desktop's way to reach the owner", () => {
  it("posts the notice and bounces the dock only through the desktop, which holds a test build back", async () => {
    // A fresh module graph: the notice helper keeps a granted answer for the
    // session, and this test is about the first ask.
    vi.resetModules();
    const fresh = await import("./PairApproval");
    const d = desktop();
    await fresh.tauriPairApprovalClient.alert(ASKING);
    expect(
      [
        "plugin:notification|is_permission_granted",
        "hylla_system_notice",
        "call_attention_to_window",
      ].map((cmd) => ({ cmd, args: d.calls(cmd) })),
    ).toEqual([
      { cmd: "plugin:notification|is_permission_granted", args: [{}] },
      {
        cmd: "hylla_system_notice",
        args: [
          {
            title: "A device wants to pair",
            body: "Code 482 913. Open Hylla to allow or deny.",
            target: null,
          },
        ],
      },
      { cmd: "call_attention_to_window", args: [{}] },
    ]);
  });
});
