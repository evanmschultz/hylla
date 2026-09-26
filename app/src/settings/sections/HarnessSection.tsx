/**
 * FE4b — harness-profiles settings section. Lists / edits / deletes the
 * `settings.db` harness tuples (SPEC §14.1) over the {@link HyllaClient} seam
 * (HTTP D2 in the browser, Tauri `invoke` in the desktop shell — one identical
 * surface). The form validates fail-loud CLIENT-side (empty required field →
 * inline `[role="alert"]`, ZERO request fired) so a bad tuple never reaches the
 * write route; the backend re-guards (zero timeout / unknown enum) regardless.
 *
 * SECURITY (HYLLA.md §12): the secret field is an env-var NAME input only — the
 * key VALUE stays in the environment/keychain and never crosses this seam.
 */

import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { Textarea } from "@/components/ui/textarea";
import type {
  HarnessAuthMode,
  HarnessOutputMode,
  HarnessProfile,
} from "@/lib/hylla";
import { createHyllaClient, HyllaClientError } from "@/lib/hylla";
import { type ReactNode, useEffect, useMemo, useState } from "react";
import { SectionHeader } from "../components/SectionHeader";

/**
 * Form-side profile: `mcp_seed` carried as RAW TEXT, lowered to JSON only on
 * save. WHY: a half-typed object must survive keystrokes, and a parse per
 * keystroke would either destroy it or coerce it to `null` — the exact seedless
 * shape the spawn path cannot compensate for.
 */
export type HarnessDraft = Omit<HarnessProfile, "mcp_seed"> & {
  mcp_seed: string;
};

/**
 * Fresh-profile template for the create form (backend restamps `updated_at`).
 * Seed starts EMPTY, never `null`: a default seed would be compiled-in isolation
 * policy, and a `null` one ships a profile whose only backstop is a refusal
 * downstream — so the seed is DECLARED here or the form refuses to save.
 */
export const BLANK: HarnessDraft = {
  name: "",
  argv: [],
  env: {},
  env_names: [],
  cwd: null,
  config_dir: "",
  mcp_seed: "",
  output_mode: "json",
  timeout_ms: 120_000,
  api_auth_mode: "subscription",
  api_key_env_var: null,
  api_base_url: null,
  updated_at: 0,
};

const OUTPUT_MODES: HarnessOutputMode[] = ["json", "jsonl", "text"];
const AUTH_MODES: HarnessAuthMode[] = ["subscription", "api_key", "none"];

/**
 * Plain words for the stored tokens, and ONE spelling so the picker and the
 * list row cannot drift. Keyed on the union: a widened mode fails to compile
 * here rather than rendering a raw token at the user.
 */
const AUTH_MODE_LABEL: Record<HarnessAuthMode, string> = {
  subscription: "Subscription",
  api_key: "API key",
  none: "No key",
};

/**
 * Why the key field is there or gone, said on screen. WHY a constant line per
 * mode rather than a conditional note: the answer must be readable BEFORE the
 * field disappears, and an always-present line keeps the form from reflowing.
 */
const AUTH_MODE_HINT: Record<HarnessAuthMode, string> = {
  subscription: "Harness signs in itself.",
  api_key: "Key comes from the env var below.",
  none: "No key needed. For local endpoints like Ollama.",
};

/**
 * Narrows a `Select`'s `string` callback value back to its source union member —
 * fail-loud on an off-list token instead of a bare `as` cast (any-free by
 * construction). WHY: `onValueChange` types the value as `string`; re-deriving
 * the member through the same list that seeded the `SelectItem`s keeps the union
 * honest, and an off-list value (only reachable if the option set ever drifts)
 * throws rather than silently coercing a bogus enum into the draft.
 */
function narrowSelect<T extends string>(allowed: readonly T[], v: string): T {
  const found = allowed.find((x) => x === v);
  if (!found) throw new Error(`unexpected select value ${JSON.stringify(v)}`);
  return found;
}

/** Stored seed → editable text. A seedless stored row surfaces as EMPTY, so re-saving it must supply one. */
function seedText(seed: unknown): string {
  return seed === null || seed === undefined
    ? ""
    : JSON.stringify(seed, null, 2);
}

/** Seed text → JSON, or `null` when unparseable. Wrapped so a legitimate `null` seed is not confused with a parse failure. */
function parseMcpSeed(text: string): { value: unknown } | null {
  try {
    return { value: JSON.parse(text) as unknown };
  } catch {
    return null;
  }
}

/** JSON object test, applied to BOTH seed slots the harness reads. */
function isSeedObject(v: unknown): v is Record<string, unknown> {
  return typeof v === "object" && v !== null && !Array.isArray(v);
}

const SEED_REQUIRED =
  "MCP seed is required — the JSON seeded into the run's MCP config.";

/**
 * Shape refusal, ONE spelling for both slots so they cannot drift. Names the
 * shape the harness can render, never a capability: `{}` is accepted and
 * addresses no server either, so addressability was never the discriminator.
 */
export const SEED_SHAPE =
  'MCP seed must be a JSON object whose optional "mcpServers" value is also a JSON object. {} is valid and declares zero servers.';

/**
 * Pure fail-loud validator — returns the FIRST human-facing error, or `null` if
 * every required predicate holds. Mirrors the backend guards so an invalid form
 * is rejected before any request (acceptance-2), never round-tripped.
 */
export function validateHarnessDraft(d: HarnessDraft): string | null {
  if (!d.name.trim()) return "Name is required.";
  if (d.argv.length === 0 || !d.argv[0]?.trim())
    return "argv is required — one argument per line, argv[0] = program.";
  if (d.argv.some((a) => a.trim().length === 0))
    return "argv has a blank line — one argument per line, no empties.";
  if (d.env_names.some((n) => n.trim().length === 0))
    return "Env vars to pass: remove the blank line.";
  const twice = d.env_names.find((n, i) => d.env_names.indexOf(n) !== i);
  if (twice !== undefined) return `Env vars to pass: ${twice} is listed twice.`;
  if (!d.config_dir.trim()) return "Config dir is required.";
  if (!d.mcp_seed.trim()) return SEED_REQUIRED;
  const seed = parseMcpSeed(d.mcp_seed);
  if (!seed) return "MCP seed must be valid JSON.";
  if (!isSeedObject(seed.value)) return SEED_SHAPE;
  // Mirrors the harness: an ABSENT key is the valid zero-servers case, so
  // requiring it would refuse a seed the runner accepts.
  if ("mcpServers" in seed.value && !isSeedObject(seed.value.mcpServers))
    return SEED_SHAPE;
  if (!Number.isFinite(d.timeout_ms) || d.timeout_ms <= 0)
    return "Timeout (ms) must be greater than 0.";
  if (d.api_auth_mode === "api_key" && !(d.api_key_env_var ?? "").trim())
    return "API key env-var NAME is required for api_key auth.";
  return null;
}

/**
 * Textarea text → `argv`, ONE argument per LINE. WHY line-delimited: an argv
 * element may legitimately contain spaces, so space-splitting a single-line
 * field would silently tear it (the exact shell-splitting
 * `crates/hylla-harness/src/profile.rs` forbids). Blank lines are KEPT here so
 * pressing Enter mid-edit is not swallowed; {@link validate} rejects them on
 * save — fail-loud, never silently trimmed.
 */
function parseArgv(text: string): string[] {
  return text.split(/\r?\n/);
}

/**
 * Textarea text → `env_names`, one name per line. An empty box is no names, so
 * it cannot become `[""]`; a blank line inside is kept for the validator to
 * refuse, as with argv.
 */
function parseEnvNames(text: string): string[] {
  return text.length === 0 ? [] : text.split(/\r?\n/);
}

/** Normalizes an optional text field: trimmed-empty → `null` (never sends `""`). */
function orNull(v: string): string | null {
  return v.trim().length > 0 ? v : null;
}

export function HarnessSection() {
  // Client is transport-stable for the window's life — memo so effects/handlers
  // share ONE instance (auto-selects Tauri invoke vs devserver HTTP).
  const client = useMemo(() => createHyllaClient(), []);
  const [profiles, setProfiles] = useState<HarnessProfile[] | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [draft, setDraft] = useState<HarnessDraft | null>(null);
  const [isNew, setIsNew] = useState(false);
  const [formError, setFormError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  async function reload(): Promise<void> {
    try {
      setProfiles(await client.harnessList());
      setLoadError(null);
    } catch (e) {
      // Surface via a DOM alert, never console-only (HYLLA.md §9).
      setLoadError(e instanceof HyllaClientError ? e.message : String(e));
    }
  }

  // Idempotent load; `cancelled` guards the React-19 strict-mode double-mount so
  // a stale first-mount resolution never clobbers the second mount's state.
  useEffect(() => {
    let cancelled = false;
    void (async () => {
      try {
        const rows = await client.harnessList();
        if (!cancelled) {
          setProfiles(rows);
          setLoadError(null);
        }
      } catch (e) {
        if (!cancelled)
          setLoadError(e instanceof HyllaClientError ? e.message : String(e));
      }
    })();
    return () => {
      cancelled = true;
    };
  }, [client]);

  function set<K extends keyof HarnessDraft>(
    key: K,
    value: HarnessDraft[K],
  ): void {
    setDraft((d) => (d ? { ...d, [key]: value } : d));
  }

  async function save(): Promise<void> {
    if (!draft) return;
    const err = validateHarnessDraft(draft);
    const seed = err ? null : parseMcpSeed(draft.mcp_seed);
    if (err || !seed) {
      // Fail-loud: set the inline alert and RETURN before any request fires.
      setFormError(err ?? "MCP seed must be valid JSON.");
      return;
    }
    setBusy(true);
    try {
      await client.harnessUpsert({ ...draft, mcp_seed: seed.value });
      setDraft(null);
      setFormError(null);
      await reload();
    } catch (e) {
      setFormError(e instanceof HyllaClientError ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  }

  async function remove(name: string): Promise<void> {
    setBusy(true);
    try {
      await client.harnessDelete(name);
      await reload();
    } catch (e) {
      setLoadError(e instanceof HyllaClientError ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className="flex flex-col gap-6" data-testid="harness-section">
      <div className="flex items-start justify-between gap-4">
        <SectionHeader
          title="Harnesses"
          description="Launch profiles for the agent harnesses Hylla spawns (SPEC §14.1). Secrets are env-var NAMES only — key values stay in your environment."
        />
        <Button
          variant="outline"
          size="sm"
          data-testid="harness-new"
          onClick={() => {
            setDraft({ ...BLANK });
            setIsNew(true);
            setFormError(null);
          }}
        >
          New profile
        </Button>
      </div>

      {loadError ? (
        <Alert
          variant="destructive"
          data-tone="error"
          data-testid="harness-load-error"
        >
          <AlertTitle>Could not load harness profiles</AlertTitle>
          <AlertDescription>{loadError}</AlertDescription>
        </Alert>
      ) : null}

      <ul className="flex flex-col gap-2" data-testid="harness-list">
        {profiles === null && !loadError ? (
          <li className="text-sm text-muted-foreground">Loading…</li>
        ) : null}
        {profiles?.length === 0 ? (
          <li className="text-sm text-muted-foreground">
            No harness profiles yet.
          </li>
        ) : null}
        {profiles?.map((p) => (
          <li
            key={p.name}
            data-testid={`harness-row-${p.name}`}
            className="flex items-center justify-between gap-3 rounded-2xl border border-border/60 bg-card/40 px-4 py-3"
          >
            <div className="flex min-w-0 flex-col">
              <span className="text-sm font-medium">{p.name}</span>
              <span className="truncate text-xs text-muted-foreground">
                {p.argv[0] ?? "—"} · {p.output_mode} ·{" "}
                {AUTH_MODE_LABEL[p.api_auth_mode]}
              </span>
            </div>
            <div className="flex shrink-0 gap-1.5">
              <Button
                variant="ghost"
                size="xs"
                data-testid={`harness-edit-${p.name}`}
                onClick={() => {
                  setDraft({ ...p, mcp_seed: seedText(p.mcp_seed) });
                  setIsNew(false);
                  setFormError(null);
                }}
              >
                Edit
              </Button>
              <Button
                variant="destructive"
                size="xs"
                disabled={busy}
                data-testid={`harness-delete-${p.name}`}
                onClick={() => void remove(p.name)}
              >
                Delete
              </Button>
            </div>
          </li>
        ))}
      </ul>

      {draft ? (
        <form
          data-testid="harness-form"
          className="flex flex-col gap-4 rounded-2xl border border-border/60 bg-card/40 p-4"
          onSubmit={(e) => {
            e.preventDefault();
            void save();
          }}
        >
          <h2 className="text-sm font-semibold">
            {isNew ? "New harness profile" : `Edit “${draft.name}”`}
          </h2>

          {formError ? (
            <Alert
              variant="destructive"
              data-tone="error"
              data-testid="harness-error"
            >
              <AlertDescription>{formError}</AlertDescription>
            </Alert>
          ) : null}

          <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
            <Field label="Name" htmlFor="harness-name">
              <Input
                id="harness-name"
                data-testid="harness-field-name"
                value={draft.name}
                // Name is the primary key — immutable on edit (upsert-on-name).
                disabled={!isNew}
                onChange={(e) => set("name", e.target.value)}
              />
            </Field>
            <Field label="Config dir" htmlFor="harness-config-dir">
              <Input
                id="harness-config-dir"
                data-testid="harness-field-config_dir"
                value={draft.config_dir}
                onChange={(e) => set("config_dir", e.target.value)}
              />
            </Field>
            <Field label="argv (one argument per line)" htmlFor="harness-argv">
              <Textarea
                id="harness-argv"
                rows={4}
                spellCheck={false}
                data-testid="harness-field-argv"
                placeholder={"claude\n-p\ntwo words"}
                value={draft.argv.join("\n")}
                onChange={(e) => set("argv", parseArgv(e.target.value))}
              />
            </Field>
            <Field
              label="Env vars to pass (one name per line)"
              htmlFor="harness-env-names"
            >
              <Textarea
                id="harness-env-names"
                rows={4}
                spellCheck={false}
                data-testid="harness-field-env_names"
                aria-describedby="harness-env-names-hint"
                placeholder={"PATH\nHOME"}
                value={draft.env_names.join("\n")}
                onChange={(e) =>
                  set("env_names", parseEnvNames(e.target.value))
                }
              />
              <p
                id="harness-env-names-hint"
                className="text-xs text-muted-foreground"
                data-testid="harness-env-names-hint"
              >
                <span className="block">
                  Names only. Values come from your environment.
                </span>
                <span className="block">
                  Most harnesses need PATH and HOME.
                </span>
                {draft.api_auth_mode === "api_key" ? (
                  <span className="block">
                    The API key variable is added for you.
                  </span>
                ) : null}
              </p>
            </Field>
            <Field label="MCP seed (JSON)" htmlFor="harness-mcp-seed">
              <Textarea
                id="harness-mcp-seed"
                rows={4}
                spellCheck={false}
                data-testid="harness-field-mcp_seed"
                placeholder={'{"mcpServers": {}}'}
                value={draft.mcp_seed}
                onChange={(e) => set("mcp_seed", e.target.value)}
              />
            </Field>
            <Field label="Timeout (ms)" htmlFor="harness-timeout">
              <Input
                id="harness-timeout"
                type="number"
                min={1}
                data-testid="harness-field-timeout"
                value={
                  Number.isFinite(draft.timeout_ms) ? draft.timeout_ms : ""
                }
                onChange={(e) => set("timeout_ms", e.target.valueAsNumber)}
              />
            </Field>
            <Field label="Output mode" htmlFor="harness-output-mode">
              <Select
                value={draft.output_mode}
                onValueChange={(v) =>
                  set("output_mode", narrowSelect(OUTPUT_MODES, v))
                }
              >
                <SelectTrigger
                  id="harness-output-mode"
                  data-testid="harness-field-output_mode"
                >
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  {OUTPUT_MODES.map((m) => (
                    <SelectItem key={m} value={m}>
                      {m}
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
            </Field>
            <Field label="Auth mode" htmlFor="harness-auth-mode">
              <Select
                value={draft.api_auth_mode}
                onValueChange={(v) =>
                  set("api_auth_mode", narrowSelect(AUTH_MODES, v))
                }
              >
                <SelectTrigger
                  id="harness-auth-mode"
                  data-testid="harness-field-auth_mode"
                >
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  {AUTH_MODES.map((m) => (
                    <SelectItem key={m} value={m}>
                      {AUTH_MODE_LABEL[m]}
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
              <p
                className="text-xs text-muted-foreground"
                data-testid="harness-auth-hint"
              >
                {AUTH_MODE_HINT[draft.api_auth_mode]}
              </p>
            </Field>
            {draft.api_auth_mode === "api_key" ? (
              <Field label="API key env-var NAME" htmlFor="harness-key-env">
                <Input
                  id="harness-key-env"
                  data-testid="harness-field-key_env_var"
                  placeholder="OPENROUTER_API_KEY"
                  value={draft.api_key_env_var ?? ""}
                  onChange={(e) =>
                    set("api_key_env_var", orNull(e.target.value))
                  }
                />
              </Field>
            ) : null}
            <Field label="API base URL (optional)" htmlFor="harness-base-url">
              <Input
                id="harness-base-url"
                data-testid="harness-field-base_url"
                value={draft.api_base_url ?? ""}
                onChange={(e) => set("api_base_url", orNull(e.target.value))}
              />
            </Field>
          </div>

          <div className="flex justify-end gap-2">
            <Button
              type="button"
              variant="ghost"
              size="sm"
              data-testid="harness-cancel"
              onClick={() => {
                setDraft(null);
                setFormError(null);
              }}
            >
              Cancel
            </Button>
            <Button
              type="submit"
              size="sm"
              disabled={busy}
              data-testid="harness-save"
            >
              {busy ? "Saving…" : "Save"}
            </Button>
          </div>
        </form>
      ) : null}
    </div>
  );
}

/** One labelled form field — `htmlFor`/`id` paired for keyboard + SR a11y. */
function Field({
  label,
  htmlFor,
  children,
}: {
  label: string;
  htmlFor: string;
  children: ReactNode;
}) {
  return (
    <div className="flex flex-col gap-1.5">
      <Label htmlFor={htmlFor} className="text-xs">
        {label}
      </Label>
      {children}
    </div>
  );
}
