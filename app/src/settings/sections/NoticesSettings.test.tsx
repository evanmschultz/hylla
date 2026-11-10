// @vitest-environment jsdom

import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { afterEach, expect, it } from "vitest";
import { NoticesSettings } from "./NoticesSettings";

const notices = {
  desktop: {
    attention: true,
    long_command: true,
    question: true,
    long_command_ms: 30000,
  },
  phone: {
    attention: true,
    long_command: true,
    question: true,
    long_command_ms: 30000,
  },
  away_after_ms: 60000,
  question_poll_ms: 10000,
};

afterEach(() => {
  cleanup();
  clearMocks();
});

it("does not invent an enabled preference when its declaration is missing", async () => {
  mockIPC((command) => {
    if (command === "hylla_notices_get") return { notices, shipped: notices };
    if (command === "hylla_notice_read_sync_get") return { preference: null };
    throw new Error(`Unexpected ${command}`);
  });
  render(<NoticesSettings />);
  expect((await screen.findByRole("alert")).textContent).toContain("not set");
  expect(
    screen
      .getByRole("switch", { name: "Read bubbles across devices" })
      .hasAttribute("disabled"),
  ).toBe(true);
});

it("stores sync off without changing delivery choices", async () => {
  const writes: unknown[] = [];
  mockIPC((command, args) => {
    if (command === "hylla_notices_get") return { notices, shipped: notices };
    if (command === "hylla_notice_read_sync_get")
      return { preference: { sync: true } };
    if (command === "hylla_notice_read_sync_set") {
      writes.push(args);
      return;
    }
    throw new Error(`Unexpected ${command}`);
  });
  render(<NoticesSettings />);
  const control = await screen.findByRole("switch", {
    name: "Read bubbles across devices",
  });
  await waitFor(() =>
    expect(control.getAttribute("aria-checked")).toBe("true"),
  );
  fireEvent.click(control);
  await waitFor(() =>
    expect(control.getAttribute("aria-checked")).toBe("false"),
  );
  expect(writes).toEqual([{ preference: { sync: false } }]);
  expect(screen.queryByRole("alert")).toBeNull();
});

it("keeps read sync disabled while saving and shows a refused save", async () => {
  let reject!: (reason: string) => void;
  const writes: unknown[] = [];
  mockIPC((command, args) => {
    if (command === "hylla_notices_get") return { notices, shipped: notices };
    if (command === "hylla_notice_read_sync_get")
      return { preference: { sync: true } };
    if (command === "hylla_notice_read_sync_set") {
      writes.push(args);
      return new Promise((_, refuse) => {
        reject = refuse;
      });
    }
    throw new Error(`Unexpected ${command}`);
  });
  render(<NoticesSettings />);
  const control = await screen.findByRole("switch", {
    name: "Read bubbles across devices",
  });
  await waitFor(() =>
    expect(control.getAttribute("aria-checked")).toBe("true"),
  );
  fireEvent.click(control);
  await waitFor(() =>
    expect(writes).toEqual([{ preference: { sync: false } }]),
  );
  expect(control.hasAttribute("disabled")).toBe(true);
  fireEvent.click(control);
  expect(writes).toHaveLength(1);
  reject("read-sync write refused");
  expect((await screen.findByRole("alert")).textContent).toContain(
    "read-sync write refused",
  );
  await waitFor(() => expect(control.hasAttribute("disabled")).toBe(false));
  expect(control.getAttribute("aria-checked")).toBe("true");
});
