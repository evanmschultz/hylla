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

function view(settings: PhoneLinkSettings | null): PhoneLinkSettingsView {
  return {
    settings,
    shipped: SHIPPED,
    fullAppCommands: ["pty_open", "shell_run_command"],
    alwaysAllowed: ["remote_sessions"],
  };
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
    const listed = screen.getByTestId(
      "phone-link-commands-summary",
    ).textContent;

    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Allow nothing" }));
    });
    await flip();

    expect({
      listed,
      empty: screen.getByTestId("phone-link-commands-summary").textContent,
      sent: client.saveSettings.mock.calls[0]?.[0].commands,
    }).toEqual({
      listed: "1 command.",
      empty:
        "Nothing. The phone can watch and type in terminals opened here. It cannot open a shell.",
      sent: [],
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
      alert: refusal,
      tone: "error",
      checked: "false",
      reread: 0,
    });
  });
});
