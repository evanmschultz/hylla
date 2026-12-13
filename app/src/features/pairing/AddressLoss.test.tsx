// @vitest-environment jsdom
import { emit } from "@tauri-apps/api/event";
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { AddressLoss } from "./AddressLoss";

afterEach(async () => {
  cleanup();
  // Release the asynchronous event listener before removing its runtime.
  await new Promise((resolve) => setTimeout(resolve, 0));
  clearMocks();
});

it("shows address loss on launch and again after recovery, without claiming an absent tailnet", async () => {
  let addressLoss: { address: string; tailscale: boolean } | null = {
    address: "192.168.1.20:4960",
    tailscale: true,
  };
  const change = vi.fn(async () => {});
  mockIPC(() => ({ addressLoss }), { shouldMockEvents: true });
  render(<AddressLoss changeAddress={change} />);
  const dialog = await screen.findByRole("alertdialog", {
    name: /address changed/i,
  });
  expect(dialog.textContent).toContain("can still connect over Tailscale");
  const button = within(dialog).getByRole("button", { name: "Change address" });
  await waitFor(() => expect(document.activeElement).toBe(button));
  fireEvent.click(button);
  await waitFor(() => expect(change).toHaveBeenCalled());
  addressLoss = null;
  await emit("hylla://phone-address-changed");
  await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull());
  addressLoss = { address: "192.168.1.20:4960", tailscale: false };
  await emit("hylla://phone-address-changed");
  expect((await screen.findByRole("alertdialog")).textContent).toContain(
    "not listening on Tailscale",
  );
});
