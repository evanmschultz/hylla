// @vitest-environment jsdom

import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { afterEach, describe, expect, it } from "vitest";
import { answerPhoneMarkup, FakePhoneMarkup } from "./phoneMarkup.test-support";
import { CONTRACT, runContract } from "./phoneMarkupContract.test-support";

afterEach(() => {
  clearMocks();
});

/**
 * The same run and the same answers the gated tier holds the real phone
 * commands to (`mobile/src-tauri/src/markup_contract.rs`), so a fake that
 * drifts from the phone fails here rather than passing every spec built on it.
 */
describe("FakePhoneMarkup against the phone's markup contract", () => {
  it("answers the phone's markup client as the real commands do", async () => {
    mockIPC(() => {
      throw "the fake answers every markup command";
    });
    const phone = new FakePhoneMarkup();
    // The run holds the viewer open, as the gated tier holds the real one.
    phone.closesItself = false;
    answerPhoneMarkup(phone);

    expect(await runContract()).toEqual(CONTRACT);
  });
});
