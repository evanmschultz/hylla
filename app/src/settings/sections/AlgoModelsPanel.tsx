/**
 * EM4E — per-algo model-routing panel (SPEC §7.7/§5.4). Lists / adds / edits /
 * deletes the `models.<algo_id>` settings rows over the {@link HyllaClient} seam
 * (devserver HTTP in the browser, Tauri `invoke` in the shell — ONE surface,
 * Em4d client). Mounted inside {@link ModelsSection}.
 *
 * FAIL-LOUD, NO CLIENT COERCION (HYLLA.md §1, §1.1.22): the backend
 * `AlgoModelSetting::validate(algo_id)` HOLDS the validation domain — an
 * out-of-domain effort/fallback token, `<= 0` cap, negative `margin`, or
 * non-canonical `algo_id` is a typed 4xx / IPC `Err` with NOTHING persisted; the
 * detail rides through {@link HyllaClientError.message} onto a `[role="alert"]` /
 * `[data-tone="error"]` surface, not console-only, not silently clamped. A client
 * guard may REFUSE ahead of that domain but may not widen it: it surfaces a
 * reason and stops the save, it does not coerce a value or inject a default, so
 * read and write stay in domain sync.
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
import type { AlgoModelSetting, ModelSettingWire } from "@/lib/hylla";
import { createHyllaClient, HyllaClientError } from "@/lib/hylla";
import { useEffect, useMemo, useState } from "react";
import { MODEL_FIELD_LABELS, modelSlotName } from "../labels";

/**
 * Effort domain (mirrors `ReasoningEffort::from_normalized`); `""` = unset.
 *
 * Held to that enum, token for token and in order, by
 * `crates/hylla-config/tests/effort_domain_is_one_domain.rs` — no wire surface
 * serves the domain, so a tier offered here that the backend refuses is a 400
 * the operator meets only after picking it.
 */
const EFFORTS = ["low", "medium", "high", "xhigh", "max"] as const;
/** Closed over-cap policy domain (mirrors `FallbackPolicy::from_normalized`); `""` = unset. */
const POLICIES = ["resummarize", "split", "reject"] as const;
/** A yes-or-no field's tokens; `""` = unset, which is neither. */
const YES_NO = ["yes", "no"] as const;
/** Radix `SelectItem` forbids an empty value → sentinel maps to the unset (`""`) state. */
const UNSET = "__unset__";

/**
 * Numeric draft fields, each with the label its refusal names.
 *
 * They render as TEXT because `input[type="number"]` discards an entry it cannot
 * parse before any handler runs, leaving an empty control byte-identical to a
 * deliberate clear — the declared value would then leave the save with nothing
 * left to refuse on. Raw text keeps the operator's declaration intact until the
 * panel can store it or say no to it.
 */
const NUMERIC_FIELDS: readonly (readonly [keyof Draft, string])[] = [
  ["max_input_tokens", MODEL_FIELD_LABELS.max_input_tokens],
  ["max_batch_tokens", MODEL_FIELD_LABELS.max_batch_tokens],
  ["max_batch_items", MODEL_FIELD_LABELS.max_batch_items],
  ["max_batch_bytes", MODEL_FIELD_LABELS.max_batch_bytes],
  ["embedding_dim", MODEL_FIELD_LABELS.embedding_dim],
  ["margin", MODEL_FIELD_LABELS.margin],
];

/**
 * Editable draft — all raw strings so "unset" (`""`) stays distinct from `0`
 * and forwards verbatim. Every field of the row has an editor: save rebuilds
 * the row from the draft, so a field without one would be erased by an
 * unrelated edit.
 */
export interface Draft {
  algo_id: string;
  model: string;
  reasoning_effort: string;
  max_input_tokens: string;
  max_batch_tokens: string;
  max_batch_items: string;
  max_batch_bytes: string;
  embedding_dim: string;
  /** `"yes"`, `"no"`, or `""` for unset. */
  request_dimensions: string;
  tokenizer: string;
  fallback_policy: string;
  margin: string;
}

const BLANK: Draft = {
  algo_id: "",
  model: "",
  reasoning_effort: "",
  max_input_tokens: "",
  max_batch_tokens: "",
  max_batch_items: "",
  max_batch_bytes: "",
  embedding_dim: "",
  request_dimensions: "",
  tokenizer: "",
  fallback_policy: "",
  margin: "",
};

/**
 * Row → draft (numbers back to text; absent stays `""`).
 *
 * Holds every field of the write type: save rebuilds the row from the draft,
 * so a field missing here is ERASED from a setting an operator declared
 * elsewhere and the resolver silently falls back to the shipped definition.
 */
export function toDraft(w: ModelSettingWire): Draft {
  const s = w.setting;
  return {
    algo_id: w.algo_id,
    model: s.model,
    reasoning_effort: s.reasoning_effort ?? "",
    max_input_tokens: s.max_input_tokens?.toString() ?? "",
    max_batch_tokens: s.max_batch_tokens?.toString() ?? "",
    max_batch_items: s.max_batch_items?.toString() ?? "",
    max_batch_bytes: s.max_batch_bytes?.toString() ?? "",
    embedding_dim: s.embedding_dim?.toString() ?? "",
    request_dimensions:
      s.request_dimensions === undefined
        ? ""
        : s.request_dimensions
          ? "yes"
          : "no",
    tokenizer: s.tokenizer ?? "",
    fallback_policy: s.fallback_policy ?? "",
    margin: s.margin?.toString() ?? "",
  };
}

/** Build the wire payload — omit `""` fields, forward numbers VERBATIM (backend owns the cap/margin domain). */
export function toWire(d: Draft): ModelSettingWire {
  const setting: AlgoModelSetting = { model: d.model.trim() };
  if (d.reasoning_effort) setting.reasoning_effort = d.reasoning_effort;
  if (d.max_input_tokens.trim())
    setting.max_input_tokens = Number(d.max_input_tokens);
  if (d.max_batch_tokens.trim())
    setting.max_batch_tokens = Number(d.max_batch_tokens);
  if (d.max_batch_items.trim())
    setting.max_batch_items = Number(d.max_batch_items);
  if (d.max_batch_bytes.trim())
    setting.max_batch_bytes = Number(d.max_batch_bytes);
  if (d.embedding_dim.trim()) setting.embedding_dim = Number(d.embedding_dim);
  if (d.request_dimensions !== "")
    setting.request_dimensions = d.request_dimensions === "yes";
  if (d.tokenizer.trim()) setting.tokenizer = d.tokenizer.trim();
  if (d.fallback_policy) setting.fallback_policy = d.fallback_policy;
  if (d.margin.trim()) setting.margin = Number(d.margin);
  // `updated_at` is OUTPUT-only (backend stamps; `#[serde(default)]` ignores inbound).
  return { algo_id: d.algo_id.trim(), setting, updated_at: 0 };
}

/** The models each job uses: list + editor. */
export function AlgoModelsPanel() {
  const client = useMemo(() => createHyllaClient(), []);
  const [rows, setRows] = useState<ModelSettingWire[] | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [draft, setDraft] = useState<Draft | null>(null);
  const [isNew, setIsNew] = useState(false);
  const [formError, setFormError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  async function reload(): Promise<void> {
    try {
      setRows(await client.modelSettingsList());
      setLoadError(null);
    } catch (e) {
      setLoadError(e instanceof HyllaClientError ? e.message : String(e));
    }
  }

  // Idempotent load; `cancelled` guards the React-19 strict-mode double-mount.
  useEffect(() => {
    let cancelled = false;
    void (async () => {
      try {
        const list = await client.modelSettingsList();
        if (!cancelled) {
          setRows(list);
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

  function set<K extends keyof Draft>(key: K, value: Draft[K]): void {
    setDraft((d) => (d ? { ...d, [key]: value } : d));
  }

  async function save(): Promise<void> {
    if (!draft) return;
    // Minimal client guard — backend owns the full domain (§1.1.22).
    if (!draft.algo_id.trim()) return setFormError("Job is required.");
    if (!draft.model.trim()) return setFormError("Model is required.");
    // Read RAW: only an EMPTY field is the operator clearing one, and anything
    // else is content they can still see. Trimming first conflates the two, and
    // `Number` trims internally, so a whitespace-only field would pass a
    // finiteness test as `0` and store a value nobody declared.
    for (const [key, label] of NUMERIC_FIELDS) {
      const raw = draft[key];
      if (raw === "") continue;
      if (raw.trim() === "" || !Number.isFinite(Number(raw))) {
        return setFormError(`${label} must be a number — got “${raw}”.`);
      }
    }
    // The first arm substitutes a field-labelled refusal for a backend error
    // keyed where the operator is not looking. NON-POSITIVE reaches
    // `AlgoModelSetting::validate` as `ConfigError::InvalidCap`, keyed by
    // keypath. NON-INTEGRAL never reaches validation: the field is `i64`, so a
    // fractional value dies in deserialization as a type error naming the wire
    // path. A value neither half admits is refused downstream, never lost.
    const budget = draft.max_batch_tokens.trim();
    if (budget) {
      const parsed = Number(budget);
      if (!(Number.isInteger(parsed) && parsed > 0)) {
        return setFormError(
          `Max batch tokens must be a positive whole number — got “${budget}”.`,
        );
      }
      // The wire field is a JSON number and the transport is `JSON.stringify`,
      // so an integer past the safe range arrives at storage as a NEIGHBOUR
      // nobody declared. Storage would accept it; the transport cannot carry
      // it, so REFUSE and name the limit rather than alter a declaration. The
      // cost is exact-but-unsafe integers, `2 ** 53` first among them.
      if (!Number.isSafeInteger(parsed)) {
        return setFormError(
          `Max batch tokens must be at most ${Number.MAX_SAFE_INTEGER} — a larger value cannot cross the wire unchanged; got “${budget}”.`,
        );
      }
    }
    // NEW draft colliding with a stored algo_id would silently clobber — refuse loudly.
    if (isNew && rows?.some((r) => r.algo_id === draft.algo_id.trim())) {
      return setFormError(
        `“${draft.algo_id.trim()}” already exists. Edit it instead.`,
      );
    }
    setBusy(true);
    try {
      const setting = toWire(draft);
      if (isNew) {
        await client.modelSettingsCreate(setting);
      } else {
        await client.modelSettingsUpsert(setting);
      }
      setDraft(null);
      setFormError(null);
      await reload();
    } catch (e) {
      setFormError(e instanceof HyllaClientError ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  }

  async function remove(algoId: string): Promise<void> {
    setBusy(true);
    try {
      await client.modelSettingsDelete(algoId);
      await reload();
    } catch (e) {
      setLoadError(e instanceof HyllaClientError ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className="flex flex-col gap-3" data-testid="algo-models-panel">
      <div className="flex items-center justify-between">
        <Label>Models for each job</Label>
        <Button
          variant="outline"
          size="sm"
          data-testid="algo-new"
          onClick={() => {
            setDraft({ ...BLANK });
            setIsNew(true);
            setFormError(null);
          }}
        >
          Add a model
        </Button>
      </div>

      {loadError ? (
        <Alert
          variant="destructive"
          data-tone="error"
          data-testid="algo-load-error"
        >
          <AlertTitle>Could not load model settings</AlertTitle>
          <AlertDescription>{loadError}</AlertDescription>
        </Alert>
      ) : null}

      <ul className="flex flex-col gap-2" data-testid="algo-list">
        {rows === null && !loadError ? (
          <li className="text-body text-muted-foreground">Loading…</li>
        ) : null}
        {rows?.length === 0 ? (
          <li
            className="text-body text-muted-foreground"
            data-testid="algo-empty"
          >
            None set here. Each job uses its shipped model.
          </li>
        ) : null}
        {rows?.map((r) => (
          <li
            key={r.algo_id}
            data-testid={`algo-row-${r.algo_id}`}
            className="flex items-center justify-between gap-3 rounded-2xl border border-border/60 bg-card/40 px-4 py-3"
          >
            <div className="flex min-w-0 flex-col gap-0.5">
              <span className="text-body">{modelSlotName(r.algo_id)}</span>
              <span className="truncate text-small text-muted-foreground">
                {r.algo_id} · {r.setting.model}
                {r.setting.reasoning_effort
                  ? ` · ${r.setting.reasoning_effort}`
                  : ""}
                {r.setting.fallback_policy
                  ? ` · ${r.setting.fallback_policy}`
                  : ""}
              </span>
            </div>
            <div className="flex shrink-0 items-center gap-2">
              <Button
                variant="ghost"
                size="xs"
                data-testid={`algo-edit-${r.algo_id}`}
                onClick={() => {
                  setDraft(toDraft(r));
                  setIsNew(false);
                  setFormError(null);
                }}
              >
                Edit
              </Button>
              <Button
                variant="outline"
                size="xs"
                disabled={busy}
                data-testid={`algo-delete-${r.algo_id}`}
                onClick={() => void remove(r.algo_id)}
              >
                Delete
              </Button>
            </div>
          </li>
        ))}
      </ul>

      {draft ? (
        <form
          data-testid="algo-form"
          className="flex flex-col gap-4 rounded-2xl border border-border/60 bg-card/40 p-4"
          onSubmit={(e) => {
            e.preventDefault();
            void save();
          }}
        >
          {/* The section's title is the page's h1, so the form's is an h2. */}
          <h2 className="text-section">
            {isNew ? "New model" : `Edit ${modelSlotName(draft.algo_id)}`}
          </h2>

          {formError ? (
            <Alert
              variant="destructive"
              data-tone="error"
              data-testid="algo-error"
            >
              <AlertDescription>{formError}</AlertDescription>
            </Alert>
          ) : null}

          <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
            <Field
              label="Job"
              id="algo-field-algo_id"
              hint="The name Hylla reads it by, such as summaries."
            >
              <Input
                id="algo-field-algo_id"
                value={draft.algo_id}
                disabled={!isNew}
                aria-describedby="algo-field-algo_id-hint"
                onChange={(e) => set("algo_id", e.target.value)}
              />
            </Field>
            <Field label={MODEL_FIELD_LABELS.model} id="algo-field-model">
              <Input
                id="algo-field-model"
                value={draft.model}
                onChange={(e) => set("model", e.target.value)}
              />
            </Field>
            <Field
              label={MODEL_FIELD_LABELS.reasoning_effort}
              id="algo-field-reasoning_effort"
              hint="Saved on the algorithm. No request reads it yet."
            >
              <TokenSelect
                id="algo-field-reasoning_effort"
                value={draft.reasoning_effort}
                options={EFFORTS}
                onChange={(v) => set("reasoning_effort", v)}
                describedBy="algo-field-reasoning_effort-hint"
              />
            </Field>
            <Field
              label={MODEL_FIELD_LABELS.fallback_policy}
              id="algo-field-fallback_policy"
            >
              <TokenSelect
                id="algo-field-fallback_policy"
                value={draft.fallback_policy}
                options={POLICIES}
                onChange={(v) => set("fallback_policy", v)}
              />
            </Field>
            <Field
              label={MODEL_FIELD_LABELS.max_input_tokens}
              id="algo-field-max_input_tokens"
            >
              <Input
                id="algo-field-max_input_tokens"
                inputMode="numeric"
                value={draft.max_input_tokens}
                onChange={(e) => set("max_input_tokens", e.target.value)}
              />
            </Field>
            <Field
              label={MODEL_FIELD_LABELS.max_batch_tokens}
              id="algo-field-max_batch_tokens"
            >
              <Input
                id="algo-field-max_batch_tokens"
                inputMode="numeric"
                value={draft.max_batch_tokens}
                onChange={(e) => set("max_batch_tokens", e.target.value)}
              />
            </Field>
            <Field
              label={MODEL_FIELD_LABELS.max_batch_items}
              id="algo-field-max_batch_items"
            >
              <Input
                id="algo-field-max_batch_items"
                inputMode="numeric"
                value={draft.max_batch_items}
                onChange={(e) => set("max_batch_items", e.target.value)}
              />
            </Field>
            <Field
              label={MODEL_FIELD_LABELS.max_batch_bytes}
              id="algo-field-max_batch_bytes"
              hint="In bytes."
            >
              <Input
                id="algo-field-max_batch_bytes"
                inputMode="numeric"
                value={draft.max_batch_bytes}
                aria-describedby="algo-field-max_batch_bytes-hint"
                onChange={(e) => set("max_batch_bytes", e.target.value)}
              />
            </Field>
            <Field label={MODEL_FIELD_LABELS.margin} id="algo-field-margin">
              <Input
                id="algo-field-margin"
                inputMode="numeric"
                value={draft.margin}
                onChange={(e) => set("margin", e.target.value)}
              />
            </Field>
            <Field
              label={MODEL_FIELD_LABELS.tokenizer}
              id="algo-field-tokenizer"
            >
              <Input
                id="algo-field-tokenizer"
                value={draft.tokenizer}
                onChange={(e) => set("tokenizer", e.target.value)}
              />
            </Field>
            <Field
              label={MODEL_FIELD_LABELS.embedding_dim}
              id="algo-field-embedding_dim"
            >
              <Input
                id="algo-field-embedding_dim"
                inputMode="numeric"
                value={draft.embedding_dim}
                onChange={(e) => set("embedding_dim", e.target.value)}
              />
            </Field>
            <Field
              label={MODEL_FIELD_LABELS.request_dimensions}
              id="algo-field-request_dimensions"
              hint="Only some models take a size. Yes needs an embedding size."
            >
              <TokenSelect
                id="algo-field-request_dimensions"
                value={draft.request_dimensions}
                options={YES_NO}
                onChange={(v) => set("request_dimensions", v)}
                describedBy="algo-field-request_dimensions-hint"
              />
            </Field>
          </div>

          <div className="flex justify-end gap-2">
            <Button
              type="button"
              variant="ghost"
              size="sm"
              data-testid="algo-cancel"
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
              data-testid="algo-save"
            >
              {busy ? "Saving…" : "Save"}
            </Button>
          </div>
        </form>
      ) : null}
    </div>
  );
}

/** Labelled field wrapper — keeps the grid rows uniform + wires the accessible name. */
function Field({
  label,
  id,
  hint,
  children,
}: {
  label: string;
  id: string;
  /** One short line under the control, announced with it via `aria-describedby`. */
  hint?: string;
  children: React.ReactNode;
}) {
  return (
    <div className="flex flex-col gap-1.5">
      <Label htmlFor={id}>{label}</Label>
      {children}
      {hint ? (
        <p id={`${id}-hint`} className="text-small text-muted-foreground">
          {hint}
        </p>
      ) : null}
    </div>
  );
}

/**
 * Closed-domain select with an explicit "Unset" row — a restricted control CANNOT
 * emit an out-of-domain token, so these two fields fail loud client-side by
 * construction; {@link NUMERIC_FIELDS} carry free text, so their domain stays
 * backend-gated behind a client refusal that can only say no.
 */
function TokenSelect({
  id,
  value,
  options,
  onChange,
  describedBy,
}: {
  id: string;
  value: string;
  options: readonly string[];
  onChange: (v: string) => void;
  describedBy?: string;
}) {
  return (
    <Select
      value={value || UNSET}
      onValueChange={(v) => onChange(v === UNSET ? "" : v)}
    >
      <SelectTrigger id={id} aria-describedby={describedBy}>
        <SelectValue />
      </SelectTrigger>
      <SelectContent>
        <SelectItem value={UNSET}>Unset</SelectItem>
        {options.map((o) => (
          <SelectItem key={o} value={o}>
            {o}
          </SelectItem>
        ))}
      </SelectContent>
    </Select>
  );
}
