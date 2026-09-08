// @vitest-environment jsdom

import type { HyllaClient } from "@/lib/hylla";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { act } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";

vi.mock("@/lib/hylla", async (importOriginal) => {
  const original = await importOriginal<typeof import("@/lib/hylla")>();
  return {
    ...original,
    createHyllaClient: (): HyllaClient =>
      ({
        harnessList: vi.fn(async () => []),
        harnessUpsert: vi.fn(async () => undefined),
        harnessDelete: vi.fn(async () => undefined),
      }) as unknown as HyllaClient,
  };
});

import {
  BLANK,
  type HarnessDraft,
  HarnessSection,
  SEED_SHAPE,
  validateHarnessDraft,
} from "./HarnessSection";

// Radix mounts observers the jsdom environment does not ship.
globalThis.ResizeObserver ??= class {
  observe(): void {}
  unobserve(): void {}
  disconnect(): void {}
};

afterEach(cleanup);

/** Every OTHER required predicate satisfied, so only the seed can decide. */
function otherwiseValid(seed: string): HarnessDraft {
  return {
    ...BLANK,
    name: "claude",
    argv: ["claude", "-p"],
    config_dir: "/tmp/cfg",
    mcp_seed: seed,
  };
}

describe("validateHarnessDraft — MCP seed", () => {
  it("refuses the blank template's seedless draft with a human-facing message", () => {
    const blankSeedDraft = otherwiseValid(BLANK.mcp_seed);

    expect(validateHarnessDraft(blankSeedDraft)).toMatch(
      /MCP seed is required/,
    );
  });

  it("accepts the same draft once a seed is declared", () => {
    expect(
      validateHarnessDraft(otherwiseValid('{"mcpServers":{}}')),
    ).toBeNull();
  });

  it("refuses whitespace and unparseable seed text", () => {
    expect(validateHarnessDraft(otherwiseValid("   "))).toMatch(
      /MCP seed is required/,
    );
    expect(validateHarnessDraft(otherwiseValid("{mcpServers"))).toBe(
      "MCP seed must be valid JSON.",
    );
  });

  it("still refuses the earlier required fields before reaching the seed", () => {
    expect(validateHarnessDraft({ ...BLANK, mcp_seed: "{}" })).toBe(
      "Name is required.",
    );
  });
});

/**
 * The JSON type domain, CLOSED. Keying a `Record` on the union makes the table
 * total by construction: a type nobody enumerated fails to compile rather than
 * escaping the sweep.
 */
type JsonType = "null" | "boolean" | "number" | "string" | "array" | "object";

const JSON_LITERAL: Record<JsonType, string> = {
  null: "null",
  boolean: "true",
  number: "5",
  string: '"x"',
  array: "[]",
  object: "{}",
};

describe("validateHarnessDraft — seed shape across the JSON type domain", () => {
  for (const [type, literal] of Object.entries(JSON_LITERAL) as [
    JsonType,
    string,
  ][]) {
    const accepted = type === "object";

    it(`${accepted ? "accepts" : "refuses"} a ROOT that is a JSON ${type}`, () => {
      expect(validateHarnessDraft(otherwiseValid(literal))).toBe(
        accepted ? null : SEED_SHAPE,
      );
    });

    it(`${accepted ? "accepts" : "refuses"} an mcpServers value that is a JSON ${type}`, () => {
      expect(
        validateHarnessDraft(otherwiseValid(`{"mcpServers":${literal}}`)),
      ).toBe(accepted ? null : SEED_SHAPE);
    });
  }

  it("accepts a root object with NO mcpServers key — the harness reads that as zero servers", () => {
    expect(validateHarnessDraft(otherwiseValid('{"other":1}'))).toBeNull();
  });

  it("refuses shape by naming the shape, not a capability", () => {
    expect(SEED_SHAPE).toMatch(/JSON object/);
    expect(SEED_SHAPE).not.toMatch(/address/i);
  });
});

describe("create form", () => {
  it("renders an MCP-seed input so the refusal is satisfiable", async () => {
    await act(async () => {
      render(<HarnessSection />);
    });

    fireEvent.click(screen.getByTestId("harness-new"));

    // Presence only — the validator is the oracle, so this guard must not
    // co-fail with it.
    const seed = screen.getByTestId("harness-field-mcp_seed");
    expect(seed).toBe(screen.getByLabelText("MCP seed (JSON)"));
    expect(seed.tagName).toBe("TEXTAREA");
  });
});
