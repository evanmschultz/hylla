import { describe, expect, it } from "vitest";
import offline from "../../../mobile/src-tauri/defaults/phone-offline.json";
import {
  KEY_APPLETS,
  KEY_BOARD_LIST,
  KEY_OPENED_THREADS,
  readOfflineDecl,
} from "./boardCache";

const declared =
  (values: Record<string, unknown>) =>
  (key: string): unknown =>
    values[key];

describe("what this device keeps of the board", () => {
  it("reads the shipped declaration the device shell seeds: the board list, nothing else", () => {
    expect(readOfflineDecl(declared(offline))).toEqual({
      ok: true,
      boardList: true,
    });
  });

  it("keeps nothing when the owner turns the board list off", () => {
    expect(
      readOfflineDecl(declared({ ...offline, [KEY_BOARD_LIST]: false })),
    ).toEqual({ ok: true, boardList: false });
  });

  it("refuses by name what this build cannot keep, never treating it as something else", () => {
    const refused = (values: Record<string, unknown>) => {
      const decl = readOfflineDecl(declared({ ...offline, ...values }));
      return decl.ok ? "kept" : decl.problem;
    };
    expect(refused({ [KEY_OPENED_THREADS]: "last_viewed" })).toContain(
      "question 8",
    );
    expect(refused({ [KEY_APPLETS]: ["notes"] })).toContain("question 7");
    expect(refused({ [KEY_BOARD_LIST]: "yes" })).toContain(KEY_BOARD_LIST);
    expect(refused({ [KEY_BOARD_LIST]: undefined })).toContain(KEY_BOARD_LIST);
  });
});
