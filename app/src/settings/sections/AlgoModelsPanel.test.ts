/**
 * Save rebuilds a model row from the panel's draft, so any row field the panel
 * has no editor for must survive the round trip or an unrelated edit erases it.
 *
 * NO GATE RUNS THIS FILE: `pnpm test` (vitest) is in neither the pre-push
 * recipe nor hosted CI. It is a local check.
 */

import { describe, expect, it } from "vitest";
import type { ModelSettingWire } from "@/lib/hylla/types";
import { toDraft, toWire } from "./AlgoModelsPanel";

describe("AlgoModelsPanel draft round trip", () => {
  it("keeps fields the panel cannot edit", () => {
    const row: ModelSettingWire = {
      algo_id: "embed_content",
      setting: {
        model: "openai/text-embedding-3-small",
        embedding_dim: 512,
        request_dimensions: true,
        max_batch_items: 96,
        max_batch_bytes: 400_000,
      },
      updated_at: 7,
    };

    const draft = toDraft(row);
    const saved = toWire({ ...draft, model: "openai/text-embedding-3-large" });

    expect(saved.setting).toEqual({
      model: "openai/text-embedding-3-large",
      embedding_dim: 512,
      request_dimensions: true,
      max_batch_items: 96,
      max_batch_bytes: 400_000,
    });
  });

  it("adds nothing to a row that declared none of them", () => {
    const saved = toWire(
      toDraft({ algo_id: "a", setting: { model: "m/x" }, updated_at: 0 }),
    );
    expect(saved.setting).toEqual({ model: "m/x" });
  });
});
