import { deviceKind } from "@/lib/deviceKind";
import { describe, expect, it } from "vitest";
import { localNetworkFix } from "./localNetwork";

describe("the Local Network fix", () => {
  it("names the device it is read on, and the switch's real place", () => {
    expect(localNetworkFix("Hylla", "iPad")).toBe(
      "On this iPad, turn on Settings › Privacy & Security › Local Network › Hylla.",
    );
    expect(localNetworkFix("Hylla Test", "iPhone")).toBe(
      "On this iPhone, turn on Settings › Privacy & Security › Local Network › Hylla Test.",
    );
  });

  it("names no iPhone where it cannot tell which device it is on", () => {
    expect(localNetworkFix("Hylla", null)).toBe(
      "On this device, turn on Settings › Privacy & Security › Local Network › Hylla.",
    );
  });
});

describe("deviceKind", () => {
  const on = (platform: string, maxTouchPoints: number) =>
    deviceKind({ platform, maxTouchPoints });

  it("tells an iPad from an iPhone, the desktop-mode iPad included", () => {
    expect([
      on("iPhone", 5),
      on("iPad", 5),
      on("MacIntel", 5),
      on("MacIntel", 0),
      on("Win32", 0),
      on("", 0),
    ]).toEqual(["iPhone", "iPad", "iPad", null, null, null]);
  });
});
