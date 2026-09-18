// GUARD, enumerated sample: host validity, IPv6 literals and userinfo are not covered.
import { describe, expect, it } from "vitest";
import { parseBoardUrl } from "./board-url";

describe("parseBoardUrl", () => {
  it("rejects the empty string", () => {
    expect(parseBoardUrl("").ok).toBe(false);
  });

  it("rejects the ftp scheme", () => {
    expect(parseBoardUrl("ftp://192.168.1.2:8787/").ok).toBe(false);
  });

  it("rejects a host without a scheme", () => {
    expect(parseBoardUrl("192.168.1.2:8787").ok).toBe(false);
  });

  it("accepts http and normalises a trailing slash", () => {
    expect(parseBoardUrl("http://192.168.1.2:8787")).toEqual({
      ok: true,
      url: "http://192.168.1.2:8787/",
    });
  });

  it("accepts https", () => {
    expect(parseBoardUrl("https://board.example")).toEqual({
      ok: true,
      url: "https://board.example/",
    });
  });
});
