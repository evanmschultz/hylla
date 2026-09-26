// @vitest-environment jsdom

import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { act } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
  type AddressChoice,
  type PhoneLinkSettings,
  type PhoneLinkSettingsClient,
  PhoneLinkSettingsForm,
  type PhoneLinkSettingsView,
} from "./PhoneLinkSettings";

afterEach(cleanup);

const SHIPPED: PhoneLinkSettings = {
  enabled: false,
  listen: null,
  commands: [],
  tuning: { origins: ["tauri://localhost"] },
};

/** Listening whenever the row asks for it, unless `problem` says otherwise. */
function view(
  settings: PhoneLinkSettings | null,
  unreadable: string | null = null,
  problem: string | null = null,
  suggestedPort = 4960,
): PhoneLinkSettingsView {
  return {
    settings,
    unreadable,
    listening: (settings?.enabled ?? false) && problem === null,
    stopped: false,
    problem,
    shipped: SHIPPED,
    fullAppCommands: ["pty_open", "shell_run_command"],
    suggestedPort,
    alwaysAllowed: ["remote_sessions"],
  };
}

/** `RemoteError::Bind` for an address this computer lacks. */
const CANT_LISTEN =
  "Can't listen on 100.99.1.1:4960. This computer doesn't have that address. Pick one below.";

/** One entry per line the summary shows. */
function summaryLines(): string[] {
  return Array.from(
    screen.getByTestId("phone-link-commands-summary").querySelectorAll("span"),
    (line) => line.textContent ?? "",
  );
}

const FOUND: AddressChoice[] = [
  { kind: "tailscale", ip: "100.101.102.103" },
  { kind: "lan", ip: "192.168.1.20" },
];

/** The backend's own refusal text (`InvalidPhoneLink::ListenRequired`). */
const LISTEN_REQUIRED = "listen: set an address before turning the link on";

/**
 * Keeps the saved row, refuses on-without-address as the backend does, and
 * answers every read from what was saved: a reopened panel reads the row.
 */
function accepting(
  start: PhoneLinkSettings | null,
  found: AddressChoice[] = [],
) {
  let row = start;
  return {
    settings: vi.fn(async () => view(row)),
    saveSettings: vi.fn(async (s: PhoneLinkSettings) => {
      if (s.enabled && s.listen === null) throw { errors: [LISTEN_REQUIRED] };
      row = s;
      return view(s);
    }),
    addresses: vi.fn(async () => found),
  } satisfies PhoneLinkSettingsClient;
}

async function mount(client: PhoneLinkSettingsClient, onSaved?: () => void) {
  await act(async () => {
    render(<PhoneLinkSettingsForm client={client} onSaved={onSaved} />);
  });
}

async function flip() {
  await act(async () => {
    fireEvent.click(screen.getByRole("switch", { name: "Pairing" }));
  });
}

function switchState() {
  return {
    checked: screen.getByRole("switch").getAttribute("aria-checked"),
    says: screen.getByTestId("pairing-switch-state").textContent,
  };
}

describe("PhoneLinkSettingsForm: turning Pairing on", () => {
  it("off, pick the Tailscale address, switch on: shows ON, and a reopen still shows ON", async () => {
    const client = accepting(null, FOUND);
    await mount(client);
    const off = switchState();

    await act(async () => {
      fireEvent.click(
        screen.getByRole("button", {
          name: "Use Tailscale address 100.101.102.103:4960",
        }),
      );
    });
    const picked = (screen.getByLabelText("Address") as HTMLInputElement).value;
    await flip();
    const on = switchState();
    cleanup();
    await mount(client);

    expect({
      off,
      picked,
      on,
      sent: client.saveSettings.mock.calls.map(([s]) => [s.enabled, s.listen]),
      reopened: switchState(),
      alerts: screen.queryAllByRole("alert").length,
    }).toEqual({
      off: { checked: "false", says: "Off. Pick an address below first." },
      picked: "100.101.102.103:4960",
      on: { checked: "true", says: "On. Pair your phone below." },
      sent: [[true, "100.101.102.103:4960"]],
      reopened: { checked: "true", says: "On. Pair your phone below." },
      alerts: 0,
    });
  });

  it("on with no address: says so under the switch, focuses the field, sends nothing", async () => {
    const client = accepting(null, FOUND);
    await mount(client);

    await flip();
    const alert = screen.getByRole("alert");
    const section = screen.getByTestId("phone-link-settings");

    expect({
      alert: Array.from(alert.children, (l) => l.textContent),
      tone: alert.getAttribute("data-tone"),
      // Right under the switch, never below the fold at the bottom.
      beforeAddress: Boolean(
        alert.compareDocumentPosition(screen.getByLabelText("Address")) &
          Node.DOCUMENT_POSITION_FOLLOWING,
      ),
      focused: document.activeElement === screen.getByLabelText("Address"),
      invalid: screen.getByLabelText("Address").getAttribute("aria-invalid"),
      state: switchState(),
      enabled: !screen.getByRole("switch").hasAttribute("disabled"),
      sent: client.saveSettings.mock.calls.length,
      inSection: section.contains(alert),
    }).toEqual({
      alert: ["Pick an address first.", "Choose one below, or type ip:port."],
      tone: "error",
      beforeAddress: true,
      focused: true,
      invalid: "true",
      state: { checked: "false", says: "Off. Pick an address below first." },
      enabled: true,
      sent: 0,
      inSection: true,
    });
  });

  it("keeps a typed port when an address is picked", async () => {
    await mount(accepting({ ...SHIPPED, listen: "10.0.0.9:5050" }, FOUND));

    await act(async () => {
      fireEvent.click(
        screen.getByRole("button", {
          name: "Use Home network address 192.168.1.20:5050",
        }),
      );
    });

    expect((screen.getByLabelText("Address") as HTMLInputElement).value).toBe(
      "192.168.1.20:5050",
    );
  });

  it("with nothing found, says to type the address and offers no buttons", async () => {
    await mount(accepting(null, []));

    expect({
      group: screen.queryByRole("group", { name: "This computer's addresses" }),
      says: screen.getByText(/No Tailscale or home network found/).textContent,
    }).toEqual({
      group: null,
      says: "No Tailscale or home network found. Type this computer's address and a port.",
    });
  });

  it("says it is turning on while the save is in flight, and keeps the form steady", async () => {
    let finish: (v: PhoneLinkSettingsView) => void = () => {};
    const client = {
      ...accepting({ ...SHIPPED, listen: "100.64.0.1:4960" }),
      saveSettings: vi.fn(
        () =>
          new Promise<PhoneLinkSettingsView>((resolve) => {
            finish = resolve;
          }),
      ),
    } satisfies PhoneLinkSettingsClient;
    await mount(client);

    await flip();
    const during = {
      says: screen.getByTestId("pairing-switch-state").textContent,
      busy: screen.getByRole("switch").getAttribute("aria-busy"),
      address: screen.getByLabelText("Address").hasAttribute("disabled"),
    };
    await act(async () => {
      finish(view({ ...SHIPPED, enabled: true, listen: "100.64.0.1:4960" }));
    });

    expect({ during, after: switchState() }).toEqual({
      during: { says: "Turning on…", busy: "true", address: false },
      after: { checked: "true", says: "On. Pair your phone below." },
    });
  });

  it("keeps keyboard focus on the switch while saving, and ignores presses meanwhile", async () => {
    let finish: (v: PhoneLinkSettingsView) => void = () => {};
    const client = {
      ...accepting({ ...SHIPPED, listen: "100.64.0.1:4960" }),
      saveSettings: vi.fn(
        () =>
          new Promise<PhoneLinkSettingsView>((resolve) => {
            finish = resolve;
          }),
      ),
    } satisfies PhoneLinkSettingsClient;
    await mount(client);
    const sw = screen.getByRole("switch", { name: "Pairing" });
    act(() => sw.focus());

    await flip();
    const during = {
      disabled: sw.hasAttribute("disabled"),
      ariaDisabled: sw.getAttribute("aria-disabled"),
      focused: document.activeElement === sw,
    };
    await flip();
    await act(async () => {
      finish(view({ ...SHIPPED, enabled: true, listen: "100.64.0.1:4960" }));
    });

    expect({
      during,
      sent: client.saveSettings.mock.calls.length,
      after: {
        focused: document.activeElement === sw,
        ariaDisabled: sw.getAttribute("aria-disabled"),
      },
    }).toEqual({
      during: { disabled: false, ariaDisabled: "true", focused: true },
      sent: 1,
      after: { focused: true, ariaDisabled: null },
    });
  });

  it("an address that cannot listen: switch reads not on, the reason sits under it, Turn off stops it", async () => {
    let row: PhoneLinkSettings | null = {
      ...SHIPPED,
      listen: "100.99.1.1:4960",
    };
    const client = {
      settings: vi.fn(async () => view(row)),
      saveSettings: vi.fn(async (s: PhoneLinkSettings) => {
        row = s;
        return view(s, null, s.enabled ? CANT_LISTEN : null);
      }),
      addresses: vi.fn(async () => FOUND),
    } satisfies PhoneLinkSettingsClient;
    const problems: (string | null)[] = [];
    await act(async () => {
      render(
        <PhoneLinkSettingsForm
          client={client}
          onProblem={(p) => problems.push(p)}
        />,
      );
    });

    await flip();
    const sw = screen.getByRole("switch", { name: "Pairing" });
    const why = screen.getByTestId("pairing-switch-problem");
    const failed = {
      ...switchState(),
      status: sw.getAttribute("data-status"),
      why: why.textContent,
      role: why.getAttribute("role"),
      describedBy: (sw.getAttribute("aria-describedby") ?? "")
        .split(" ")
        .includes(why.id),
      aboveAddress: Boolean(
        why.compareDocumentPosition(screen.getByLabelText("Address")) &
          Node.DOCUMENT_POSITION_FOLLOWING,
      ),
    };
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Turn off" }));
    });

    expect({
      failed,
      problems: problems.filter((p, i) => p !== problems[i - 1]),
      sent: client.saveSettings.mock.calls.map(([s]) => s.enabled),
      after: switchState(),
      focused: document.activeElement === sw,
      gone: [
        screen.queryByTestId("pairing-switch-problem"),
        screen.queryByRole("button", { name: "Turn off" }),
      ],
    }).toEqual({
      failed: {
        checked: "false",
        says: "Not on. It couldn't start.",
        status: "failed",
        why: CANT_LISTEN,
        role: "alert",
        describedBy: true,
        aboveAddress: true,
      },
      problems: [null, CANT_LISTEN, null],
      sent: [true, false],
      after: { checked: "false", says: "Off. Turn it on to pair a phone." },
      focused: true,
      gone: [null, null],
    });
  });

  it("re-reads whether it listens when told to, keeping a half-typed address", async () => {
    let problem: string | null = CANT_LISTEN;
    const row = { ...SHIPPED, enabled: true, listen: "100.99.1.1:4960" };
    const client = {
      ...accepting(row),
      settings: vi.fn(async () => view(row, null, problem)),
    } satisfies PhoneLinkSettingsClient;
    const { rerender } = await act(async () =>
      render(<PhoneLinkSettingsForm client={client} refresh={0} />),
    );
    const before = switchState();
    await act(async () => {
      fireEvent.change(screen.getByLabelText("Address"), {
        target: { value: "100.99.1" },
      });
    });

    problem = null;
    await act(async () => {
      rerender(<PhoneLinkSettingsForm client={client} refresh={1} />);
    });

    expect({
      before,
      after: switchState(),
      typed: (screen.getByLabelText("Address") as HTMLInputElement).value,
    }).toEqual({
      before: { checked: "false", says: "Not on. It couldn't start." },
      after: { checked: "true", says: "On. Pair your phone below." },
      typed: "100.99.1",
    });
  });
});

describe("PhoneLinkSettingsForm: the address field", () => {
  it("clears 'Pick an address first.' as soon as an address is typed", async () => {
    await mount(accepting(null, FOUND));
    await flip();
    const shown = screen.queryAllByRole("alert").map((a) => a.textContent);

    await act(async () => {
      fireEvent.change(screen.getByLabelText("Address"), {
        target: { value: "1" },
      });
    });

    expect({
      shown,
      after: screen.queryAllByRole("alert").length,
      invalid: screen.getByLabelText("Address").getAttribute("aria-invalid"),
    }).toEqual({
      shown: ["Pick an address first.Choose one below, or type ip:port."],
      after: 0,
      invalid: "false",
    });
  });

  it("marks the field invalid after a refused wildcard, and clears it on typing", async () => {
    const client = {
      settings: vi.fn(async () => view(null)),
      saveSettings: vi.fn(async (_s: PhoneLinkSettings) => {
        throw {
          errors: [
            'listen: "0.0.0.0:4960" means every network at once; use this machine\'s own address instead',
          ],
        };
      }),
      addresses: vi.fn(async () => []),
    } satisfies PhoneLinkSettingsClient;
    await mount(client);
    const field = screen.getByLabelText("Address");
    await act(async () => {
      fireEvent.change(field, { target: { value: "0.0.0.0:4960" } });
    });
    await flip();
    const refused = {
      invalid: field.getAttribute("aria-invalid"),
      describedBy:
        document.getElementById(field.getAttribute("aria-describedby") ?? "")
          ?.textContent ?? null,
    };

    await act(async () => {
      fireEvent.change(field, { target: { value: "100.64.0.1:4960" } });
    });

    expect({
      refused,
      retyped: field.getAttribute("aria-invalid"),
      alerts: screen.queryAllByRole("alert").length,
    }).toEqual({
      refused: {
        invalid: "true",
        describedBy:
          'Address: "0.0.0.0:4960" means every network at once; use this machine\'s own address instead',
      },
      retyped: "false",
      alerts: 0,
    });
  });

  it("names an address Tailscale does not claim by the address alone", async () => {
    await mount(
      accepting(null, [
        { kind: "tailscale", ip: "100.101.102.103" },
        { kind: "other", ip: "100.72.3.4" },
      ]),
    );

    const other = screen.getByRole("button", {
      name: "Use address 100.72.3.4:4960",
    });
    expect({
      text: other.textContent,
      tailscale: screen.getAllByRole("button", { name: /Tailscale/ }).length,
    }).toEqual({ text: "100.72.3.4", tailscale: 1 });
  });

  it("offers the backend's suggested port, not one of its own", async () => {
    const client = {
      ...accepting(null, FOUND),
      settings: vi.fn(async () => view(null, null, null, 5151)),
    } satisfies PhoneLinkSettingsClient;
    await mount(client);

    expect(
      screen
        .getAllByRole("button", { name: /^Use / })
        .map((b) => b.getAttribute("aria-label")),
    ).toEqual([
      "Use Tailscale address 100.101.102.103:5151",
      "Use Home network address 192.168.1.20:5151",
    ]);
  });

  it("a failed address lookup says why, and typing the address still works", async () => {
    const why = "The Tailscale lookup settings are broken: invalid value: 0";
    const client = {
      ...accepting(null),
      addresses: vi.fn(async (): Promise<AddressChoice[]> => {
        throw why;
      }),
    } satisfies PhoneLinkSettingsClient;
    await mount(client);

    expect({
      group: screen.queryByRole("group", { name: "This computer's addresses" }),
      says: screen.queryByText(/Type this computer's address and a port/)
        ?.textContent,
      field: screen.getByLabelText("Address").hasAttribute("disabled"),
      alerts: screen.queryAllByRole("alert").map((a) => a.textContent),
    }).toEqual({
      group: null,
      says: "No Tailscale or home network found. Type this computer's address and a port.",
      field: false,
      alerts: [why],
    });
  });
});

describe("PhoneLinkSettingsForm", () => {
  it("turns the link on and off from the switch, saving each time", async () => {
    const client = accepting({ ...SHIPPED, listen: "100.64.0.1:4960" });
    const onSaved = vi.fn();
    await mount(client, onSaved);

    await flip();
    const on = switchState();
    await flip();

    expect({
      on,
      off: switchState(),
      live: screen
        .getByTestId("pairing-switch-state")
        .getAttribute("aria-live"),
      sent: client.saveSettings.mock.calls.map(([s]) => s.enabled),
      reread: onSaved.mock.calls.length,
    }).toEqual({
      on: { checked: "true", says: "On. Pair your phone below." },
      off: { checked: "false", says: "Off. Turn it on to pair a phone." },
      live: "polite",
      sent: [true, false],
      reread: 2,
    });
  });

  it("says an empty list opens no shell, and saves it empty", async () => {
    const client = accepting({
      ...SHIPPED,
      listen: "100.64.0.1:4960",
      commands: ["pty_open"],
    });
    await mount(client);
    const listed = summaryLines();

    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Allow nothing" }));
    });
    await flip();

    expect({
      listed,
      empty: summaryLines(),
      sent: client.saveSettings.mock.calls[0]?.[0].commands,
    }).toEqual({
      listed: ["1 command."],
      empty: [
        "Nothing.",
        "The phone can watch and type in terminals opened here.",
        "It cannot open a shell.",
      ],
      sent: [],
    });
  });

  it("warns on the summary line when the whole app is allowed", async () => {
    await mount(accepting({ ...SHIPPED, listen: "100.64.0.1:4960" }));

    await act(async () => {
      fireEvent.click(
        screen.getByRole("button", { name: "Allow the whole app" }),
      );
    });

    expect({
      lines: summaryLines(),
      tone: screen
        .getByTestId("phone-link-commands-summary")
        .getAttribute("data-tone"),
    }).toEqual({
      lines: [
        "The whole app.",
        "The phone can open terminals and run commands.",
      ],
      tone: "warning",
    });
  });

  it("labels the list's group and its text box, each with its own name", async () => {
    await mount(accepting(SHIPPED));

    expect({
      group: screen
        .getByRole("group", { name: "What the phone may start" })
        .contains(screen.getByTestId("phone-link-commands-summary")),
      box: screen.getByLabelText("Commands, one per line").tagName,
    }).toEqual({ group: true, box: "TEXTAREA" });
  });

  it("marks an edit as not saved until it is saved", async () => {
    const client = accepting({ ...SHIPPED, listen: "100.64.0.1:4960" });
    await mount(client);
    const before = screen.queryByTestId("phone-link-unsaved");

    await act(async () => {
      fireEvent.change(screen.getByLabelText("Address"), {
        target: { value: "100.64.0.2:4960" },
      });
    });
    const edited = screen.getByTestId("phone-link-unsaved").textContent;
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Save" }));
    });

    expect({
      before,
      edited,
      after: screen.queryByTestId("phone-link-unsaved"),
      sent: client.saveSettings.mock.calls.map(([s]) => s.listen),
    }).toEqual({
      before: null,
      edited: "Not saved yet.Save keeps it. The switch saves it too.",
      after: null,
      sent: ["100.64.0.2:4960"],
    });
  });

  it("shows an unreadable row as an alert and saves over it from the shipped row", async () => {
    const why =
      "Pairing is off: settings row `phone_link` cannot be read. Fix: save it again in Settings > Pairing. (missing field `commands`)";
    const client = {
      settings: vi.fn(async () => view(null, why)),
      saveSettings: vi.fn(async (s: PhoneLinkSettings) => view(s)),
      addresses: vi.fn(async () => []),
    } satisfies PhoneLinkSettingsClient;
    await mount(client);
    const alert = screen.getByTestId("phone-link-unreadable");
    const shown = { text: alert.textContent, role: alert.getAttribute("role") };

    await act(async () => {
      fireEvent.change(screen.getByLabelText("Address"), {
        target: { value: "100.64.0.1:4960" },
      });
    });
    await flip();

    expect({
      shown,
      sent: client.saveSettings.mock.calls[0]?.[0],
      gone: screen.queryByTestId("phone-link-unreadable"),
    }).toEqual({
      shown: { text: why, role: "alert" },
      sent: { ...SHIPPED, enabled: true, listen: "100.64.0.1:4960" },
      gone: null,
    });
  });

  it("Save after Pairing was turned off elsewhere keeps it off", async () => {
    const client = accepting({
      ...SHIPPED,
      enabled: true,
      listen: "100.64.0.1:4960",
    });
    const { rerender } = await act(async () =>
      render(<PhoneLinkSettingsForm client={client} refresh={0} />),
    );
    const before = switchState();

    // Another window or MCP turns it off; the backend announces the change.
    await client.saveSettings({
      ...SHIPPED,
      enabled: false,
      listen: "100.64.0.1:4960",
    });
    client.saveSettings.mockClear();
    await act(async () => {
      rerender(<PhoneLinkSettingsForm client={client} refresh={1} />);
    });
    const told = switchState();
    await act(async () => {
      fireEvent.change(screen.getByLabelText("Commands, one per line"), {
        target: { value: "pty_open" },
      });
    });
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Save" }));
    });

    expect({
      before,
      told,
      sent: client.saveSettings.mock.calls.map(([s]) => [
        s.enabled,
        s.listen,
        s.commands,
      ]),
      after: switchState(),
    }).toEqual({
      before: { checked: "true", says: "On. Pair your phone below." },
      told: { checked: "false", says: "Off. Turn it on to pair a phone." },
      sent: [[false, "100.64.0.1:4960", ["pty_open"]]],
      after: { checked: "false", says: "Off. Turn it on to pair a phone." },
    });
  });

  it("Save reads the stored row, so an unannounced outside turn-off is not undone", async () => {
    const client = accepting({
      ...SHIPPED,
      enabled: true,
      listen: "100.64.0.1:4960",
    });
    await mount(client);

    // Turned off elsewhere, and this panel was never told.
    await client.saveSettings({
      ...SHIPPED,
      enabled: false,
      listen: "100.64.0.9:4960",
    });
    client.saveSettings.mockClear();
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Allow nothing" }));
    });
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Save" }));
    });

    // The address was not edited here, so the stored one stands too.
    expect(
      client.saveSettings.mock.calls.map(([s]) => [s.enabled, s.listen]),
    ).toEqual([[false, "100.64.0.9:4960"]]);
  });

  it("a second Save, or Turn off, pressed during a save sends nothing", async () => {
    let finish: (v: PhoneLinkSettingsView) => void = () => {};
    const row = { ...SHIPPED, enabled: true, listen: "100.99.1.1:4960" };
    const client = {
      ...accepting(row),
      settings: vi.fn(async () => view(row, null, CANT_LISTEN)),
      saveSettings: vi.fn(
        (_s: PhoneLinkSettings) =>
          new Promise<PhoneLinkSettingsView>((resolve) => {
            finish = resolve;
          }),
      ),
    } satisfies PhoneLinkSettingsClient;
    await mount(client);
    const save = screen.getByRole("button", { name: "Save" });
    const off = screen.getByRole("button", { name: "Turn off" });

    // Two presses in one tick: `busy` has not re-rendered for the second.
    await act(async () => {
      fireEvent.click(save);
      fireEvent.click(save);
    });
    await act(async () => {
      fireEvent.click(save);
      fireEvent.click(off);
    });
    const during = client.saveSettings.mock.calls.length;
    await act(async () => {
      finish(view(row, null, CANT_LISTEN));
    });

    expect({ during, after: client.saveSettings.mock.calls.length }).toEqual({
      during: 1,
      after: 1,
    });
  });

  it("a listener that stopped says so, not that it couldn't start", async () => {
    const row = { ...SHIPPED, enabled: true, listen: "100.64.0.1:4960" };
    const client = {
      ...accepting(row),
      settings: vi.fn(async () => ({
        ...view(row, null, "Turn Pairing off and on again to restart it."),
        stopped: true,
      })),
    } satisfies PhoneLinkSettingsClient;
    await mount(client);

    expect({
      ...switchState(),
      status: screen
        .getByTestId("pairing-switch-state")
        .getAttribute("data-status"),
      why: screen.getByTestId("pairing-switch-problem").textContent,
    }).toEqual({
      checked: "false",
      says: "Stopped. It isn't listening any more.",
      status: "failed",
      why: "Turn Pairing off and on again to restart it.",
    });
  });

  it("says only a problem's first line; the file and cause wait under Details", async () => {
    const row = { ...SHIPPED, enabled: true, listen: "100.64.0.1:4960" };
    const cause =
      "remote link file /Users/someone/Library/Application Support/hylla/remote-link.json: Permission denied (os error 13)";
    const client = {
      ...accepting(row),
      settings: vi.fn(async () => ({
        ...view(
          row,
          null,
          `The new key did not save. Pairing is off until it does.\n${cause}`,
        ),
        stopped: true,
      })),
    } satisfies PhoneLinkSettingsClient;
    await mount(client);
    const details = screen.getByTestId("problem-details");

    expect({
      alerts: screen.queryAllByRole("alert").map((a) => a.textContent),
      described: screen
        .getByRole("switch")
        .getAttribute("aria-describedby")
        ?.split(" ")
        .map((id) => document.getElementById(id)?.textContent),
      open: details.hasAttribute("open"),
      detail: details.querySelector("code")?.textContent,
    }).toEqual({
      alerts: ["The new key did not save. Pairing is off until it does."],
      described: [
        "Stopped. It isn't listening any more.",
        "The new key did not save. Pairing is off until it does.",
      ],
      open: false,
      detail: cause,
    });
  });

  it("shows the backend's refusal of every-network as an alert and stays off", async () => {
    const refusal =
      'listen: "0.0.0.0:4960" means every network at once; use this machine\'s own address instead';
    const client = {
      settings: vi.fn(async () => view(null)),
      saveSettings: vi.fn(async (_s: PhoneLinkSettings) => {
        throw { errors: [refusal] };
      }),
      addresses: vi.fn(async () => []),
    } satisfies PhoneLinkSettingsClient;
    const onSaved = vi.fn();
    await mount(client, onSaved);

    await act(async () => {
      fireEvent.change(screen.getByLabelText("Address"), {
        target: { value: " 0.0.0.0:4960 " },
      });
    });
    await flip();
    const alert = screen.getByRole("alert");

    expect({
      sent: client.saveSettings.mock.calls.map(([s]) => s.listen),
      alert: alert.textContent,
      tone: alert.getAttribute("data-tone"),
      checked: screen.getByRole("switch").getAttribute("aria-checked"),
      reread: onSaved.mock.calls.length,
    }).toEqual({
      sent: ["0.0.0.0:4960"],
      alert:
        'Address: "0.0.0.0:4960" means every network at once; use this machine\'s own address instead',
      tone: "error",
      checked: "false",
      reread: 0,
    });
  });
});
