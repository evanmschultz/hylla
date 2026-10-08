// @vitest-environment jsdom

import type { HarnessProfile } from "@/lib/hylla";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { act } from "react";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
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

/**
 * The desktop's harness rows. The section and Hylla's own client run for
 * real; only the desktop answers, through Tauri's own IPC mock, as its
 * `hylla_harness_*` commands do.
 */
const stored = { rows: [] as HarnessProfile[], upserts: [] as unknown[] };

beforeEach(() => {
  mockWindows("main");
  mockIPC((cmd, raw) => {
    const args = (raw ?? {}) as Record<string, unknown>;
    switch (cmd) {
      case "hylla_harness_list":
        return stored.rows;
      case "hylla_harness_upsert":
        stored.upserts.push(args.profile);
        return null;
      case "hylla_harness_delete":
        return true;
      default:
        throw `the test's desktop has no ${cmd}`;
    }
  });
});

afterEach(() => {
  cleanup();
  clearMocks();
  stored.rows = [];
  stored.upserts = [];
});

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

describe("validateHarnessDraft — auth mode", () => {
  it("requires the key env-var NAME only under api_key", () => {
    const keyed: HarnessDraft = {
      ...otherwiseValid("{}"),
      api_auth_mode: "api_key",
      api_key_env_var: null,
    };

    expect(validateHarnessDraft(keyed)).toMatch(/API key env-var NAME/);
    expect(
      validateHarnessDraft({ ...keyed, api_auth_mode: "none" }),
    ).toBeNull();
    expect(
      validateHarnessDraft({ ...keyed, api_auth_mode: "subscription" }),
    ).toBeNull();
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

  it("says why the key field is absent, beside the auth picker", async () => {
    await act(async () => {
      render(<HarnessSection />);
    });

    fireEvent.click(screen.getByTestId("harness-new"));

    // BLANK is subscription, and the key field is hidden there too — so the
    // reason has to be READ, not inferred from a missing input.
    expect(screen.queryByTestId("harness-field-key_env_var")).toBeNull();
    expect(screen.getByTestId("harness-auth-hint").textContent).toBe(
      "Harness signs in itself.",
    );
  });
});

describe("edit form — credential-less harness", () => {
  const ollama: HarnessProfile = {
    name: "ollama",
    argv: ["ollama", "run", "llama3"],
    env: {},
    env_names: ["PATH", "HOME"],
    cwd: null,
    config_dir: "/tmp/cfg",
    mcp_seed: {},
    output_mode: "json",
    timeout_ms: 120_000,
    api_auth_mode: "none",
    api_key_env_var: null,
    api_base_url: "http://127.0.0.1:11434/v1",
    updated_at: 0,
  };

  it("renders a stored none-auth row and says why no key field is shown", async () => {
    stored.rows = [ollama];
    await act(async () => {
      render(<HarnessSection />);
    });

    expect(screen.getByTestId("harness-row-ollama").textContent).toContain(
      "No key",
    );

    fireEvent.click(screen.getByTestId("harness-edit-ollama"));

    expect(screen.queryByTestId("harness-field-key_env_var")).toBeNull();
    expect(screen.getByTestId("harness-auth-hint").textContent).toBe(
      "No key needed. For local endpoints like Ollama.",
    );
  });

  it("shows the stored env var names one per line", async () => {
    stored.rows = [ollama];
    await act(async () => {
      render(<HarnessSection />);
    });

    fireEvent.click(screen.getByTestId("harness-edit-ollama"));

    const names = screen.getByLabelText("Env vars to pass (one name per line)");
    expect((names as HTMLTextAreaElement).value).toBe("PATH\nHOME");
  });

  it("says the key variable is added only when auth is by API key", async () => {
    stored.rows = [
      ollama,
      {
        ...ollama,
        name: "keyed",
        api_auth_mode: "api_key",
        api_key_env_var: "K",
      },
    ];
    await act(async () => {
      render(<HarnessSection />);
    });
    const hint = () => screen.getByTestId("harness-env-names-hint").textContent;

    fireEvent.click(screen.getByTestId("harness-edit-ollama"));
    expect(hint()).not.toContain("API key");

    fireEvent.click(screen.getByTestId("harness-edit-keyed"));
    expect(hint()).toContain("The API key variable is added for you.");
  });
});

describe("env var names", () => {
  it("refuses a blank line, as argv does", () => {
    expect(
      validateHarnessDraft({
        ...otherwiseValid("{}"),
        env_names: ["PATH", ""],
      }),
    ).toBe("Env vars to pass: remove the blank line.");
  });

  it("refuses a name listed twice, naming it", () => {
    expect(
      validateHarnessDraft({
        ...otherwiseValid("{}"),
        env_names: ["PATH", "KEY", "HOME", "KEY"],
      }),
    ).toBe("Env vars to pass: KEY is listed twice.");
    expect(
      validateHarnessDraft({
        ...otherwiseValid("{}"),
        env_names: ["PATH", "HOME"],
      }),
    ).toBeNull();
  });

  /** Opens the create form with every required field but the names filled. */
  async function openFilledNewForm(): Promise<void> {
    await act(async () => {
      render(<HarnessSection />);
    });
    fireEvent.click(screen.getByTestId("harness-new"));
    const type = (id: string, value: string) =>
      fireEvent.change(screen.getByTestId(id), { target: { value } });
    type("harness-field-name", "probe");
    type("harness-field-config_dir", "/tmp/cfg");
    type("harness-field-argv", "claude\n-p");
    type("harness-field-mcp_seed", "{}");
  }

  async function save(): Promise<void> {
    await act(async () => {
      fireEvent.click(screen.getByTestId("harness-save"));
    });
  }

  it("sends the typed names on save", async () => {
    await openFilledNewForm();
    fireEvent.change(screen.getByTestId("harness-field-env_names"), {
      target: { value: "PATH\nHOME" },
    });
    await save();

    expect(stored.upserts).toHaveLength(1);
    expect((stored.upserts[0] as HarnessProfile).env_names).toEqual([
      "PATH",
      "HOME",
    ]);
  });

  it("sends an empty box as no names, never one blank name", async () => {
    await openFilledNewForm();
    fireEvent.change(screen.getByTestId("harness-field-env_names"), {
      target: { value: "PATH" },
    });
    fireEvent.change(screen.getByTestId("harness-field-env_names"), {
      target: { value: "" },
    });
    await save();

    expect(stored.upserts).toHaveLength(1);
    expect((stored.upserts[0] as HarnessProfile).env_names).toEqual([]);
  });
});
