// @vitest-environment jsdom

import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { afterEach, describe, expect, it } from "vitest";
import {
  boardSearchFailure,
  boardSearchRefusal,
  boardSearchWords,
} from "./boardSearchWords";
import { createHyllaClient } from "./client";

afterEach(() => clearMocks());

/**
 * What Hylla's own client rejects with when the desktop's board search
 * command returns `refusal`, through Tauri's IPC mock at the true boundary.
 */
async function refused(refusal: unknown): Promise<unknown> {
  mockWindows("main");
  mockIPC(() => {
    throw refusal;
  });
  const client = createHyllaClient({ transport: { kind: "tauri" } });
  return client.boardSearch({ query: "heron", mode: "vector" }).then(
    () => {
      throw new Error("the search was not refused");
    },
    (e: unknown) => e,
  );
}

it("normalizes explicitly projected card identities without losing the key", async () => {
  mockWindows("main");
  mockIPC(() => ({
    at_seq: 1,
    cards: [
      {
        node_id: "hylla.work@main/card/a",
        card_id: "a",
        score: null,
        reasons: [],
      },
    ],
    matched: 1,
    truncated: false,
    next_cursor: null,
    modes: ["keyword"],
  }));
  const client = createHyllaClient({ transport: { kind: "tauri" } });
  const answer = await client.boardSearch({
    fields: ["node_id", "card_id", "score", "reasons"],
  });
  expect(answer.cards[0].id).toBe("hylla.work@main/card/a");
  expect(answer.cards[0].key).toBe("a");
});

describe("a refused board search in the person's words", () => {
  it("says meaning is off, where to turn it on, and that words still work", async () => {
    const err = await refused({
      error:
        "vector board search needs board embeddings, which are off. Turn them on in the `board.search` setting, or search by keyword.",
      refusal: "embeddings_off",
    });
    expect(boardSearchRefusal(err)?.kind).toBe("embeddings_off");
    expect(boardSearchWords(err)).toEqual({
      said: "Search by meaning is off. Turn it on in Settings › General › Board, or search by words.",
      detail: null,
    });
    // The typed words stay on the error for whoever reads it.
    expect((err as Error).message).toContain("board.search");
  });

  it("names the box to fix for each setting field, never the field", async () => {
    for (const [field, said] of [
      ["embedding_model", "Choose a meaning model first."],
      [
        "similarity_threshold",
        "Set Closeness needed to a number from -1 to 1.",
      ],
      [
        "keyword_weight",
        "The word and meaning weights must each be from 0 to 1, and not both 0.",
      ],
    ] as const) {
      const err = await refused({
        error: `board search setting refused: ${field} is wrong`,
        refusal: "setting",
        field,
      });
      expect(boardSearchWords(err)).toEqual({ said, detail: null });
    }
  });

  it("keeps the desktop's words one step away for a model that can't be used", async () => {
    const err = await refused({
      error:
        "the board embedding model can't be used: api key environment variable `OPENROUTER_API_KEY` is unset or blank",
      refusal: "model",
    });
    expect(boardSearchWords(err)).toEqual({
      said: "That meaning model can't be used. Check it under Settings › Models.",
      detail:
        "The board embedding model can't be used: api key environment variable `OPENROUTER_API_KEY` is unset or blank",
    });
  });

  it("says Hylla started without its model settings, and to restart it", async () => {
    const err = await refused({
      error:
        "board embeddings are on, but this host was started without its model declarations; restart it",
      refusal: "models_not_wired",
    });
    expect(boardSearchRefusal(err)?.kind).toBe("models_not_wired");
    expect(boardSearchWords(err)).toEqual({
      said: "Hylla started without its model settings. Restart Hylla, then try again.",
      detail: null,
    });
  });

  it("says meaning search is getting ready, and that words work meanwhile", async () => {
    const err = await refused({
      error:
        "vector board search is getting ready: the board's vector index is still being made. Search by keyword until it is ready.",
      refusal: "getting_ready",
    });
    expect(boardSearchRefusal(err)?.kind).toBe("getting_ready");
    expect(boardSearchWords(err)).toEqual({
      said: "Search by meaning is getting ready. Search by words until it is.",
      detail: null,
    });
  });

  it("says why meaning search could not get ready in plain words from its kind, the storage's words kept for asking", async () => {
    const reason =
      "Storage backend error: sqlite backend error: attempt to write a readonly database";
    const err = await refused({
      error: `vector board search could not get ready: the board's vector index could not be made: ${reason}. Try again, or search by keyword.`,
      refusal: "index_failed",
      reason,
      cause: "read_only",
    });
    expect(boardSearchRefusal(err)?.kind).toBe("index_failed");
    expect(boardSearchRefusal(err)?.reason).toBe(reason);
    expect(boardSearchRefusal(err)?.cause).toBe("read_only");
    expect(boardSearchWords(err)).toEqual({
      said: "Search by meaning could not get ready. Try again, or search by words.",
      why: "Hylla is not allowed to change the board's file.",
      detail: reason,
    });
  });

  it("reads the kind, never the message: the same words under another kind say that kind", async () => {
    const reason = "attempt to write a readonly database";
    for (const [cause, why] of [
      ["disk_full", "The disk is full."],
      ["model", "The meaning model could not be used."],
      // A kind from later, or none, is said as something that went wrong.
      ["a kind from later", "Something went wrong while getting it ready."],
      [undefined, "Something went wrong while getting it ready."],
    ] as const) {
      const err = await refused({
        error: `vector board search could not get ready: ${reason}`,
        refusal: "index_failed",
        reason,
        cause,
      });
      expect(boardSearchWords(err).why).toBe(why);
      expect(boardSearchWords(err).detail).toBe(
        "Attempt to write a readonly database",
      );
    }
  });

  it("says a failure of no known kind in the desktop's own words", async () => {
    for (const refusal of [
      { error: "limit must be greater than zero", refusal: "other" },
      {
        error: "limit must be greater than zero",
        refusal: "a kind from later",
      },
      "limit must be greater than zero",
    ]) {
      const err = await refused(refusal);
      expect(boardSearchWords(err)).toEqual({
        said: "Limit must be greater than zero",
        detail: null,
      });
      // As a search's failure, it is said plainly, its words kept for asking.
      expect(boardSearchFailure(err)).toEqual({
        said: "The search could not finish. Cards that hold your words still show.",
        detail: "Limit must be greater than zero",
      });
    }
  });

  it("says a search the meaning model failed in plain words from its kind, the provider's words kept for asking", async () => {
    const words =
      "board embedding with fixture/text-embedding-fixture failed: llm transport error: error sending request for url (http://127.0.0.1:9/v1/embeddings)";
    const err = await refused({
      error: words,
      refusal: "failed",
      cause: "model",
    });
    expect(boardSearchRefusal(err)?.kind).toBe("failed");
    for (const said of [boardSearchWords(err), boardSearchFailure(err)])
      expect(said).toEqual({
        said: "The search could not finish. Cards that hold your words still show.",
        why: "The meaning model did not answer, or could not be used.",
        detail: `B${words.slice(1)}`,
      });
    // The plain words never carry the provider's.
    expect(boardSearchFailure(err).said).not.toContain("llm");
    // Of no kind it knows, still plain.
    const odd = await refused({ error: words, refusal: "failed" });
    expect(boardSearchFailure(odd).why).toBe(
      "Something went wrong while searching.",
    );
  });
});
