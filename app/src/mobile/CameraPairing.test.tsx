// @vitest-environment jsdom
import { FakeNativeLink } from "@/lib/remote/nativeLinkFake.test-support";
import { clearMocks } from "@tauri-apps/api/mocks";
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { MobileApp } from "./MobileApp";
import { mockPhoneShell, stubBrowserGaps } from "./phoneShell.test-support";
import { markRemoved } from "./removedMark";

afterEach(() => {
  cleanup();
  clearMocks();
});

const offer = {
  kind: "pair" as const,
  handle: "opaque",
  hosts: ["10.0.0.1:4953", "[::1]:4953"],
  fingerprint: "aaaa:bbbb",
};

it("shows all addresses before the first tap and sends only the selected handle", async () => {
  stubBrowserGaps();
  const link = new FakeNativeLink();
  link.holdPair = true;
  link.matchCode = "482 913";
  const disk = { "link.removed_by": "old" };
  mockPhoneShell({ link, files: { "hylla-mobile.json": disk } });
  const view = render(<MobileApp cameraOffer={offer} />);
  await screen.findByText(offer.fingerprint);
  const first = screen.getByRole("heading", { name: "Review pairing link" });
  expect(document.activeElement).toBe(first);
  for (const address of offer.hosts)
    expect(screen.getByText(address)).toBeTruthy();
  expect(document.body.textContent).not.toContain(offer.handle);
  expect(link.pairs).toEqual([]);
  view.rerender(
    <MobileApp
      cameraOffer={{ ...offer, handle: "next", fingerprint: "cccc:dddd" }}
    />,
  );
  expect(screen.queryByText(offer.fingerprint)).toBeNull();
  const second = screen.getByRole("heading", { name: "Review pairing link" });
  expect(second).not.toBe(first);
  expect(document.activeElement).toBe(second);
  expect(second.tabIndex).toBe(-1); // Announce the offer without jumping the Tab order.
  expect(screen.getByText("cccc:dddd")).toBeTruthy();
  fireEvent.click(screen.getByRole("button", { name: "Use pairing link" }));
  await screen.findByText("482 913");
  expect(disk["link.removed_by"]).toBe("old");
  expect(link.pairs).toMatchObject([{ link: { handle: "next" } }]);
});

it("keeps a Camera offer behind unlock and refuses to replace a saved computer", async () => {
  stubBrowserGaps();
  const link = new FakeNativeLink();
  const saved = { host: "192.168.1.20:4953", fingerprint: "ab12-cd34" };
  link.paired = saved;
  link.lock = { locked: true, enabled: true };
  mockPhoneShell({
    link,
    files: { "hylla-mobile.json": { "link.removed_by": saved.fingerprint } },
  });
  const clear = vi.fn();
  const view = render(
    <MobileApp cameraOffer={offer} clearCameraOffer={clear} />,
  );
  const unlock = await screen.findByRole("button", { name: /unlock/i });
  expect(screen.queryByText(offer.fingerprint)).toBeNull();
  fireEvent.click(unlock);
  const message = await screen.findByText(/already linked to/i);
  expect(message.textContent).toContain(saved.host);
  expect(message.textContent).toContain("forget");
  expect(document.activeElement).toBe(
    screen.getByRole("heading", { name: /already linked to/i }),
  );
  expect(screen.queryByText(offer.fingerprint)).toBeNull();
  expect(screen.queryByTestId("pair-back")).toBeNull();
  expect(link.paired).toEqual(saved);
  expect(link.pairs).toEqual([]);
  fireEvent.click(screen.getByRole("button", { name: "Dismiss pairing link" }));
  expect(clear).toHaveBeenCalledWith(offer.handle);
  view.rerender(<MobileApp cameraOffer={null} clearCameraOffer={clear} />);
  expect(screen.queryByText(/already linked to/i)).toBeNull();
});

it("does not erase a newer removal reported after native Camera pairing", async () => {
  stubBrowserGaps();
  const link = new FakeNativeLink();
  const disk: Record<string, unknown> = {};
  mockPhoneShell({
    link,
    files: { "hylla-mobile.json": disk },
    answer: (cmd, args) => {
      if (cmd === "push_device_token") return null;
      if (cmd !== "link_pair") return undefined;
      return (async () => {
        const paired = await link.handle(cmd, args);
        await markRemoved(link.pairAnswer.fingerprint);
        return paired;
      })();
    },
  });
  render(<MobileApp cameraOffer={offer} />);
  fireEvent.click(
    await screen.findByRole("button", { name: "Use pairing link" }),
  );
  await waitFor(() => expect(screen.queryByText("Connecting…")).toBeNull());
  expect(disk["link.removed_by"]).toBe(link.pairAnswer.fingerprint);
  expect(link.paired).toEqual(link.pairAnswer);
});

it("asks to reopen a Camera code when the computer never answers", async () => {
  stubBrowserGaps();
  const link = new FakeNativeLink();
  link.refusePair = { kind: "approval-timeout", message: "expired" };
  mockPhoneShell({ link });
  render(<MobileApp cameraOffer={offer} />);
  fireEvent.click(
    await screen.findByRole("button", { name: "Use pairing link" }),
  );
  await screen.findByText("The computer did not answer. Open the code again.");
  expect(link.paired).toBeNull();
});
