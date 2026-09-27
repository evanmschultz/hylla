import { FORKED_APP_NAME } from "@/lib/storageNames";
import { describe, expect, it, vi } from "vitest";

const sdk = vi.hoisted(() => ({
  createOpenAICompatible: vi.fn(
    (_opts: Record<string, unknown>) => (id: string) => ({ id }),
  ),
}));
vi.mock("@ai-sdk/openai-compatible", () => sdk);

import { buildLanguageModel } from "./agent";
import { EMPTY_PROVIDER_KEYS } from "./keyring";

describe("OpenRouter request headers", () => {
  it("send X-Title Hylla and no forked-app referer", async () => {
    await buildLanguageModel(
      "openrouter",
      { ...EMPTY_PROVIDER_KEYS, openrouter: "sk-or" },
      "some/model",
    );
    const opts = sdk.createOpenAICompatible.mock.calls[0]?.[0];
    expect(opts?.headers).toEqual({ "X-Title": "Hylla" });
    expect(JSON.stringify(opts)).not.toMatch(FORKED_APP_NAME);
  });
});
