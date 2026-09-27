import { describe, expect, it } from "vitest";
import {
  checkLaunchCommand,
  LaunchCommandRefused,
  launchCommandFault,
} from "./launchCommand";

describe("checkLaunchCommand", () => {
  it("keeps one line of text, trimmed", () => {
    expect(checkLaunchCommand("  tmux new -A -s orch ")).toBe(
      "tmux new -A -s orch",
    );
  });

  it("reads empty as none", () => {
    expect(checkLaunchCommand("   ")).toBeUndefined();
  });

  it.each([
    "tmux\nrm -rf ~",
    "tmux\rls",
    "a\tb",
    "x\x1b[A",
    "x\x7f",
  ])("refuses a control byte: %j", (raw) => {
    expect(() => checkLaunchCommand(raw)).toThrow(LaunchCommandRefused);
  });
});

describe("launchCommandFault", () => {
  it.each([
    ["tmux new -A -s orch", null],
    ["", "it is empty"],
    ["a\nb", "it holds a control character"],
    [42, "it is not text"],
  ])("%j -> %j", (stored, fault) => {
    expect(launchCommandFault(stored)).toBe(fault);
  });
});
