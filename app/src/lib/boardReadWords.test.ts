import { HyllaClientError } from "@/lib/hylla";
import { describe, expect, it } from "vitest";
import {
  BOARD_SINCE_CMD,
  boardReadFailure,
  failureWords,
  NO_ANSWER,
  TOO_SLOW,
} from "./boardReadWords";

/**
 * Each error below has the shape the transport gives it (proven in
 * `hylla/transport.test.ts`). A person reads only the board's own sentence,
 * or one of two plain ones; the request line stays in the log.
 */

const abort = () => {
  const e = new Error("This operation was aborted");
  e.name = "AbortError";
  return e;
};

describe("failureWords", () => {
  it("says the board's own sentence from a plain-text answer", () => {
    const err = new HyllaClientError(
      "http",
      "503 /kanban_card: The work graph is busy.",
      { status: 503, detail: "The work graph is busy." },
    );
    expect(failureWords(err)).toBe("The work graph is busy.");
  });

  it("says the board's own sentence from a JSON answer", () => {
    const err = new HyllaClientError(
      "http",
      '500 /kanban_card: {"error":"The store is closed."}',
      {
        status: 500,
        detail: '{"error":"The store is closed."}',
        body: { error: "The store is closed." },
      },
    );
    expect(failureWords(err)).toBe("The store is closed.");
  });

  it("says the board did not answer when its answer has no words", () => {
    const err = new HyllaClientError("http", "502 /kanban_card: ", {
      status: 502,
      detail: "  ",
    });
    expect(failureWords(err)).toBe(NO_ANSWER);
  });

  it("says the board did not answer when the request failed", () => {
    const err = new HyllaClientError(
      "network",
      "request to /kanban_card failed",
      { cause: new TypeError("Failed to fetch") },
    );
    expect(failureWords(err)).toBe(NO_ANSWER);
  });

  it("says the board took too long when the wait ran out", () => {
    const err = new HyllaClientError(
      "network",
      "request to /kanban_card timed out after 10000ms",
      { cause: abort(), timeoutMs: 10_000 },
    );
    expect(failureWords(err)).toBe(TOO_SLOW);
  });

  it("says the board took too long when its answer stopped arriving in time", () => {
    const err = new HyllaClientError(
      "network",
      "body read from /kanban_card timed out after 30000ms",
      { cause: abort() },
    );
    expect(failureWords(err)).toBe(TOO_SLOW);
  });

  it("says the board took too long when the desktop did not answer in time", () => {
    const err = new HyllaClientError(
      "tauri",
      "invoke hylla_kanban_card timed out after 10000ms",
      { timeoutMs: 10_000 },
    );
    expect(failureWords(err)).toBe(TOO_SLOW);
  });

  it("keeps the desktop's own words", () => {
    expect(
      failureWords(new HyllaClientError("tauri", "work.db is locked")),
    ).toBe("work.db is locked");
    expect(failureWords(new HyllaClientError("tauri", ""))).toBe(NO_ANSWER);
  });

  it("keeps the words of an answer that could not be read", () => {
    const err = new HyllaClientError(
      "decode",
      "malformed JSON from /kanban_card",
    );
    expect(failureWords(err)).toBe("malformed JSON from /kanban_card");
  });

  it("keeps the words of any other failure as they are", () => {
    expect(
      failureWords(new Error("The board read whole does not match.")),
    ).toBe("The board read whole does not match.");
    expect(failureWords("work.db is locked")).toBe("work.db is locked");
  });
});

describe("boardReadFailure", () => {
  it("says to update the computer when it does not know the changes read", () => {
    const refused = `"${BOARD_SINCE_CMD}" is not declared in Settings > Pairing > What the phone may start`;
    const said = boardReadFailure(new HyllaClientError("tauri", refused));
    expect(said).toContain("Update Hylla on your computer");
    expect(said).toContain(refused);
  });

  it("says only the person's words for any other failure", () => {
    const err = new HyllaClientError(
      "network",
      "request to /kanban_board_since failed",
      { cause: new TypeError("Failed to fetch") },
    );
    expect(boardReadFailure(err)).toBe(NO_ANSWER);
  });
});
