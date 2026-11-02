import { describe, expect, it } from "vitest";
import { asciiJson, partLanded, SAVE_PART_BYTES } from "./client";
import { HyllaClientError } from "./transport";

/**
 * The client's own rules for sending a new file in parts. Sending one, in
 * parts, to the real backends, with the refusals they give, is proven against
 * the real devserver (`tests/e2e/client-routes.spec.ts`) and on the real app
 * (`src-tauri/tests/real_app_board_control.rs`,
 * `tests/real-app/attachments.test.ts`).
 */
describe("a new attachment is sent in parts the link can carry", () => {
  const saved = {
    path: "/work/project/.hylla/attachments/photo.jpg",
    file_name: "photo.jpg",
    size: SAVE_PART_BYTES + 10,
    sha256: "a".repeat(64),
    media_type: "image/jpeg",
  };

  it("a part held exactly as sent goes on; the last part's answer is the saved file", () => {
    expect(
      partLanded(
        { state: "receiving", received: SAVE_PART_BYTES },
        SAVE_PART_BYTES,
        "photo.jpg",
      ),
    ).toBeUndefined();
    expect(
      partLanded({ state: "saved", saved }, SAVE_PART_BYTES + 10, "photo.jpg"),
    ).toEqual(saved);
  });

  it("refuses loudly when the desktop holds other than what was sent", () => {
    let refused: unknown;
    try {
      partLanded({ state: "receiving", received: 5 }, SAVE_PART_BYTES, "a");
    } catch (e) {
      refused = e;
    }
    expect(refused).toBeInstanceOf(HyllaClientError);
    expect((refused as HyllaClientError).kind).toBe("decode");
    expect((refused as Error).message).toContain("holds 5 bytes");
  });

  // A caller deletes its own copy on this hash, so no answer may read as one.
  it.each([
    ["absent", undefined],
    ["empty", ""],
    ["not a string", 42],
    ["null", null],
  ])("refuses loudly when the saved file's sha256 is %s", (_how, sha256) => {
    let refused: unknown;
    try {
      partLanded(
        {
          state: "saved",
          saved: { ...saved, sha256 } as unknown as typeof saved,
        },
        SAVE_PART_BYTES + 10,
        "photo.jpg",
      );
    } catch (e) {
      refused = e;
    }
    expect(refused).toBeInstanceOf(HyllaClientError);
    expect((refused as HyllaClientError).kind).toBe("decode");
    expect((refused as Error).message).toContain("sha256 of photo.jpg");
  });

  it("keeps the part header in ASCII so any file or folder name crosses", () => {
    const header = asciiJson({ name: "Skärmbild 😀.png", dir: "/Users/åsa" });
    expect(header).toMatch(/^[\x20-\x7e]*$/);
    expect(JSON.parse(header)).toEqual({
      name: "Skärmbild 😀.png",
      dir: "/Users/åsa",
    });
  });
});
