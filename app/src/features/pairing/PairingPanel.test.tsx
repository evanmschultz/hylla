// @vitest-environment jsdom

import { parsePairingLink } from "@/lib/remote/connection";
import { cleanup, render, screen } from "@testing-library/react";
import { act } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
  type FaultListener,
  type PairingClient,
  PairingPanel,
  type PairingView,
} from "./PairingPanel";

afterEach(cleanup);

const LINK = `http://192.168.1.20:4960/#t=${"ab".repeat(32)}`;

const ON: PairingView = {
  state: "on",
  link: LINK,
  expiresAtUnix: 1_900_000_000,
};

const SETTINGS_FILE =
  "/Users/op/Library/Application Support/io.hylla.app/desktop-settings.toml";

const OFF: PairingView = {
  state: "off",
  settingsFile: SETTINGS_FILE,
  key: "remote_terminal.bind",
  envVar: "HYLLA_REMOTE_TERMINAL__BIND",
};

function client(view: PairingView = ON): PairingClient & {
  push: FaultListener;
} {
  let listener: FaultListener = () => {};
  return {
    show: vi.fn(async () => view),
    revoke: vi.fn(async () => view),
    onFault: vi.fn(async (next: FaultListener) => {
      listener = next;
      return () => {};
    }),
    push: (fault) => listener(fault),
  };
}

describe("PairingPanel", () => {
  it("renders the pairing code as selectable text beside the INSECURE label", async () => {
    await act(async () => {
      render(<PairingPanel client={client()} />);
    });

    const code = screen.getByTestId("pairing-code");
    const insecure = screen.getByTestId("pairing-insecure");
    expect({
      code: code.textContent,
      parsed: parsePairingLink(code.textContent ?? "").wsUrl,
      selectable: code.className.includes("select-text"),
      insecure: insecure.textContent?.includes("INSECURE"),
    }).toEqual({
      code: LINK,
      parsed: "ws://192.168.1.20:4960/ws",
      selectable: true,
      insecure: true,
    });
  });

  it("says the server is off and names the settings file and the key to declare", async () => {
    await act(async () => {
      render(<PairingPanel client={client(OFF)} />);
    });

    const off = screen.getByTestId("pairing-off");
    expect({
      role: off.getAttribute("role"),
      says: off.textContent?.includes("The remote terminal is off"),
      file: screen.getByTestId("pairing-settings-file").textContent,
      key: off.textContent?.includes("remote_terminal.bind"),
      alert: screen.queryByRole("alert"),
      code: screen.queryByTestId("pairing-code"),
      revoke: screen
        .getByRole("button", { name: "Revoke" })
        .hasAttribute("disabled"),
    }).toEqual({
      role: "status",
      says: true,
      file: SETTINGS_FILE,
      key: true,
      alert: null,
      code: null,
      revoke: true,
    });
  });

  it("shows a fault the backend pushes, then the fresh code once it clears", async () => {
    const fake = client();
    await act(async () => {
      render(<PairingPanel client={fake} />);
    });

    await act(async () => {
      fake.push("remote pairing file x is unreadable");
    });
    const alert = screen.queryByRole("alert");
    const codeDuringFault = screen.queryByTestId("pairing-code");

    await act(async () => {
      fake.push(null);
    });

    expect({
      alert: alert?.textContent,
      tone: alert?.getAttribute("data-tone"),
      codeDuringFault,
      shows: vi.mocked(fake.show).mock.calls.length,
      code: screen.queryByTestId("pairing-code")?.textContent,
      alertAfter: screen.queryByRole("alert"),
    }).toEqual({
      alert: "remote pairing file x is unreadable",
      tone: "error",
      codeDuringFault: null,
      shows: 2,
      code: LINK,
      alertAfter: null,
    });
  });
});
