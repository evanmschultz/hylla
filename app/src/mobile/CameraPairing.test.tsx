// @vitest-environment jsdom
import { FakeNativeLink } from "@/lib/remote/nativeLinkFake.test-support";
import { clearMocks } from "@tauri-apps/api/mocks";
import {
  cleanup,
  fireEvent,
  render,
  screen,
  within,
} from "@testing-library/react";
import { afterEach, expect, it } from "vitest";
import { MobileApp } from "./MobileApp";
import { mockPhoneShell, stubBrowserGaps } from "./phoneShell.test-support";

afterEach(() => {
  cleanup();
  clearMocks();
});

it("keeps a Camera offer behind unlock and asks before replacing the saved computer", async () => {
  stubBrowserGaps();
  const link = new FakeNativeLink();
  const saved = { host: "192.168.1.20:4953", fingerprint: "ab12-cd34" };
  link.paired = saved;
  link.lock = { locked: true, enabled: true };
  mockPhoneShell({ link });
  const offer = `http://192.168.1.20:4953/#v=2&k=${"a".repeat(64)}&p=${"b".repeat(64)}&h=5000`;
  render(<MobileApp cameraOffer={offer} />);
  const unlock = await screen.findByRole("button", { name: /unlock/i });
  expect(screen.queryByText("Use the code from Camera")).toBeNull();
  fireEvent.click(unlock);
  fireEvent.click(
    await screen.findByRole("button", { name: "Use the code from Camera" }),
  );
  const ask = await screen.findByRole("alertdialog");
  fireEvent.click(within(ask).getByRole("button", { name: "Cancel" }));
  expect(link.paired).toEqual(saved);
  expect(document.body.textContent).not.toContain(offer);
});
