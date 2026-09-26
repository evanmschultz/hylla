// @vitest-environment jsdom

import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { act } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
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

function view(
  settings: PhoneLinkSettings | null,
  unreadable: string | null = null,
): PhoneLinkSettingsView {
  return {
    settings,
    unreadable,
    shipped: SHIPPED,
    fullAppCommands: ["pty_open", "shell_run_command"],
    alwaysAllowed: ["remote_sessions"],
  };
}

/** One entry per line the summary shows. */
function summaryLines(): string[] {
  return Array.from(
    screen.getByTestId("phone-link-commands-summary").querySelectorAll("span"),
    (line) => line.textContent ?? "",
  );
}

/** Accepts every save and answers with what was saved, as the backend does. */
function accepting(start: PhoneLinkSettings | null) {
  return {
    settings: vi.fn(async () => view(start)),
    saveSettings: vi.fn(async (s: PhoneLinkSettings) => view(s)),
  } satisfies PhoneLinkSettingsClient;
}

async function mount(client: PhoneLinkSettingsClient, onSaved?: () => void) {
  await act(async () => {
    render(<PhoneLinkSettingsForm client={client} onSaved={onSaved} />);
  });
}

async function flip() {
  await act(async () => {
    fireEvent.click(screen.getByRole("switch", { name: "Phone link" }));
  });
}

describe("PhoneLinkSettingsForm", () => {
  it("turns the link on and off from the switch, saving each time", async () => {
    const client = accepting({ ...SHIPPED, listen: "100.64.0.1:4960" });
    const onSaved = vi.fn();
    await mount(client, onSaved);

    await flip();
    const on = {
      checked: screen.getByRole("switch").getAttribute("aria-checked"),
      status: screen.getByRole("status").textContent,
    };
    await flip();

    expect({
      on,
      off: screen.getByRole("switch").getAttribute("aria-checked"),
      status: screen.getByRole("status").textContent,
      sent: client.saveSettings.mock.calls.map(([s]) => s.enabled),
      reread: onSaved.mock.calls.length,
    }).toEqual({
      on: { checked: "true", status: "Phone link is on." },
      off: "false",
      status: "Phone link is off.",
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
      "Phone link is off: settings row `phone_link` cannot be read. Fix: save it again in Settings > Phone link. (missing field `commands`)";
    const client = {
      settings: vi.fn(async () => view(null, why)),
      saveSettings: vi.fn(async (s: PhoneLinkSettings) => view(s)),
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

  it("shows the backend's refusal of every-network as an alert and stays off", async () => {
    const refusal =
      'listen: "0.0.0.0:4960" means every network at once; use this machine\'s own address instead';
    const client = {
      settings: vi.fn(async () => view(null)),
      saveSettings: vi.fn(async (_s: PhoneLinkSettings) => {
        throw { errors: [refusal] };
      }),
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
