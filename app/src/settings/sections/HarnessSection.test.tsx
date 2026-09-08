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

  it("refuses a seed that parses to JSON null", () => {
    expect(validateHarnessDraft(otherwiseValid("null"))).toMatch(
      /MCP seed is required/,
    );
  });

  it("refuses a seed that parses to a bare scalar", () => {
    for (const scalar of ["5", '"x"', "true"]) {
      expect(validateHarnessDraft(otherwiseValid(scalar))).toMatch(
        /MCP seed is required/,
      );
    }
  });

  it("refuses a seed that parses to an array — it cannot address a server", () => {
    expect(validateHarnessDraft(otherwiseValid("[]"))).toMatch(
      /MCP seed is required/,
    );
  });

  it("still refuses the earlier required fields before reaching the seed", () => {
    expect(validateHarnessDraft({ ...BLANK, mcp_seed: "{}" })).toBe(
      "Name is required.",
    );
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
