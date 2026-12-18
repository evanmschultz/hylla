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
  expect(document.activeElement).toBe(
    screen.getByRole("heading", { name: /aaaa:bbbb/ }),
  );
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

it("clears the old removal mark only after the Camera pairing succeeds", async () => {
  stubBrowserGaps();
  const link = new FakeNativeLink();
  const disk = { "link.removed_by": link.pairAnswer.fingerprint };
  mockPhoneShell({
    link,
    files: { "hylla-mobile.json": disk },
    answer: (cmd) => (cmd === "push_device_token" ? null : undefined),
  });
  render(<MobileApp cameraOffer={offer} />);
  fireEvent.click(
    await screen.findByRole("button", { name: "Use pairing link" }),
  );
  await waitFor(() => expect(disk["link.removed_by"]).toBeUndefined());
  expect(link.paired).toEqual(link.pairAnswer);
});
