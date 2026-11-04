// @vitest-environment jsdom

import { HyllaClientError } from "@/lib/hylla/transport";
import { RemoteNotConnected } from "@/mobile/ipc/routes";
import { describe, expect, it } from "vitest";
import { sendFailure } from "./Composer";

describe("send outcome knowledge", () => {
  it("preserves raw error and non-error messages without inventing uncertainty", () => {
    expect(sendFailure(new Error("Local failure."))).toEqual({
      message: "Local failure.",
      unsure: false,
    });
    expect(sendFailure("Plain failure.")).toEqual({
      message: "Plain failure.",
      unsure: false,
    });
    expect(sendFailure(null)).toEqual({ message: "null", unsure: false });
  });

  it("keeps only string refusal details", () => {
    expect(
      sendFailure(
        new HyllaClientError("http", "Refused", {
          body: { error: "Refused", detail: { why: "bad" } },
        }),
      ),
    ).toEqual({ message: "Refused", unsure: false });
    expect(
      sendFailure(
        new HyllaClientError("http", "Refused", {
          body: { error: "Refused", detail: "Readable reason." },
        }),
      ),
    ).toEqual({
      message: "Refused",
      detail: "Readable reason.",
      unsure: false,
    });
  });
  it.each([
    new HyllaClientError("network", "response lost"),
    new HyllaClientError("network", "body ended early", {
      cause: new TypeError("stream ended"),
    }),
    new HyllaClientError("decode", "successful response was not JSON"),
    new HyllaClientError("tauri", "deadline", { timeoutMs: 10_000 }),
    new HyllaClientError("tauri", "link ended", {
      cause: { name: "RemoteError", kind: "protocol", unsent: false },
    }),
  ])("does not infer no commit from missing confirmation (case %#): %s", (error) => {
    expect(sendFailure(error).unsure).toBe(true);
  });

  it.each([
    new RemoteNotConnected("hylla_card_comment"),
    { name: "RemoteError", kind: "protocol", unsent: true },
  ])("keeps explicit never-sent evidence ahead of uncertainty (case %#)", (cause) => {
    for (const kind of ["tauri", "network", "decode"] as const) {
      expect(
        sendFailure(new HyllaClientError(kind, "not sent", { cause })).unsure,
      ).toBe(false);
    }
  });

  it.each([
    new HyllaClientError("http", "blank text", {
      status: 400,
      body: { error: "Write something first.", detail: "blank text" },
    }),
    new HyllaClientError("tauri", "blank text", {
      body: { error: "Write something first." },
    }),
    new Error("local validation"),
  ])("keeps definite refusals distinct (case %#): %s", (error) => {
    expect(sendFailure(error).unsure).toBe(false);
  });
});
