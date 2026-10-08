// @vitest-environment jsdom

import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { afterEach, describe, expect, it } from "vitest";
import {
  CONTRACT,
  GONE_PTY,
  openRpc,
  runContract,
} from "./desktopContract.test-support";
import { FakeDesktop } from "./fakeDesktop.test-support";

afterEach(() => {
  clearMocks();
});

/**
 * The same run and the same answers the gated tier holds the real desktop to
 * (`app/src-tauri/tests/phone_link_client.rs`), so a fake that drifts from the
 * desktop fails here rather than passing every spec built on it.
 */
describe("FakeDesktop against the desktop's contract", () => {
  it("answers the phone's link client as the real desktop does", async () => {
    const desktop = new FakeDesktop();
    // A desktop that hands the phone shells, none of them GONE_PTY.
    desktop.ownShell = 1;
    desktop.goneShells.add(GONE_PTY);
    mockIPC((cmd, args) => desktop.link.handle(cmd, args));

    const rpc = await openRpc();
    const got = await runContract(rpc);
    rpc.close();

    expect(got).toEqual(CONTRACT);
  });
});
