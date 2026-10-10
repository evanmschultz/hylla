/**
 * The embedding route: the one declaration ingest cannot run without.
 *
 * Writes BOTH halves of that declaration in one save — the
 * `providers.<provider_id>` endpoint row and the `models.embed_content` row —
 * because they are useless apart: a model names a provider, and a provider with
 * no model routes nothing. Split across two forms, a person has to know that to
 * get a working install.
 *
 * `provider_id` is READ OFF the model id rather than typed twice: the model is
 * already `<provider>/<rest>`, so a second field could disagree with it.
 *
 * THE SECRET RULE (HYLLA.md §1): the key field takes a variable NAME. There is
 * no field here a key VALUE belongs in, and the backend screens the name before
 * serialization — a pasted credential is refused, nothing persists, and the
 * refusal names the rule, never the paste.
 *
 * Hylla declares no endpoint, model or width of its own. Every placeholder
 * below is an EXAMPLE shown to make one reachable; none of them is submitted.
 */

import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import { Fold } from "@/components/ui/fold-bar";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import type {
  AlgoModelSetting,
  ModelSettingWire,
  ProviderSetting,
  ProviderSettingWire,
} from "@/lib/hylla";
import { createHyllaClient, HyllaClientError } from "@/lib/hylla";
import { useEffect, useMemo, useState } from "react";

/** The algo id ingest and vector query read (`models.embed_content`). */
const ALGO_ID = "embed_content";

/** Draft fields are raw strings so an entry survives to the backend verbatim. */
interface Draft {
  model: string;
  /**
   * The DECLARED provider whose stored row the connection fields below were
   * loaded from — `""` when they describe no stored row.
   *
   * The model names the row a save WRITES, and it is editable, so without this
   * the five connection fields go on describing whichever provider was paired
   * when the form opened while the write lands on another one. That is not a
   * stale display: it REPLACES a second provider's endpoint, key name and
   * timeouts with a first provider's, and nothing on screen said so.
   */
  provider_id: string;
  base_url: string;
  auth_mode: string;
  key_env_var: string;
  embedding_dim: string;
  max_input_tokens: string;
  tokenizer: string;
  fallback_policy: string;
  timeout_ms: string;
  connect_timeout_ms: string;
  /**
   * What the spoken note says, WRITTEN WHEN THE LOAD HAPPENED.
   *
   * A load is an EVENT, and a sentence derived from state cannot report one: a
   * person who repoints away from the declared provider and back lands on a
   * draft that matches the declaration again, so a derived note goes silent
   * exactly when five fields have just moved for the second time. Recording the
   * words at the load also freezes what they NAME — a row with no key loads no
   * key field, and a later keystroke cannot turn that sentence false.
   *
   * Lives with the draft because the announcement is about THIS editing
   * session: cancelling or saving clears both together.
   */
  switch_note: string;
}

/**
 * The five connection fields as a STORED provider row spells them.
 *
 * Shared by the two places a row reaches the form — retyping the model at a
 * declared provider, and a row that arrived since the form opened — so the two
 * cannot drift into showing different subsets of the same row.
 */
function connectionOf(
  providerId: string,
  row: ProviderSetting,
): Pick<
  Draft,
  | "provider_id"
  | "base_url"
  | "auth_mode"
  | "key_env_var"
  | "timeout_ms"
  | "connect_timeout_ms"
> {
  return {
    provider_id: providerId,
    base_url: row.base_url,
    auth_mode: row.auth_mode,
    key_env_var: row.key_env_var ?? "",
    timeout_ms: row.timeout_ms.toString(),
    connect_timeout_ms: row.connect_timeout_ms.toString(),
  };
}

/**
 * The connection fields a row actually PUTS ON SCREEN.
 *
 * The key field exists only in `api_key` mode, so a sentence naming a key at an
 * open endpoint points at a control that is not there — and the note is the one
 * thing a screen-reader user hears about the switch.
 */
function loadedFields(row: ProviderSetting): string {
  return row.auth_mode === "api_key"
    ? "endpoint, key and timeouts"
    : "endpoint and timeouts";
}

/** The label each connection field is known by on screen. */
type ConnectionField = Exclude<
  keyof ReturnType<typeof connectionOf>,
  "provider_id"
>;

/**
 * A `Record` rather than a list, so a field added to [`connectionOf`] is a
 * missing key `tsc` refuses — a message naming four of five replaced fields is
 * a quieter lie than no message at all.
 */
const CONNECTION_LABELS: Readonly<Record<ConnectionField, string>> = {
  base_url: "Endpoint",
  auth_mode: "Sign in with",
  key_env_var: "Key variable name",
  timeout_ms: "Request timeout",
  connect_timeout_ms: "Connect timeout",
};

/** `a`, `a and b`, `a, b and c` — the labels read aloud as a sentence. */
function andList(items: readonly string[]): string {
  if (items.length < 2) return items.join("");
  return `${items.slice(0, -1).join(", ")} and ${items[items.length - 1]}`;
}

/**
 * Has the stored row moved away from the one this form was opened over?
 *
 * Compared against the OPEN SNAPSHOT, never the draft: the person's own typing
 * must reach the row, so only a change nobody here saw may refuse a save. A row
 * ABSENT at open counts as moved — the fields on screen describe some other
 * provider entirely. Only the fields this form WRITES are compared, because a
 * leaf it carries through untouched is not a leaf it can revert.
 */
function connectionMoved(
  providerId: string,
  opened: ProviderSetting | undefined,
  arrived: ProviderSetting,
): boolean {
  if (!opened) return true;
  const was = connectionOf(providerId, opened);
  const now = connectionOf(providerId, arrived);
  return (Object.keys(was) as (keyof typeof was)[]).some(
    (field) => was[field] !== now[field],
  );
}

/** The part of `<provider>/<rest>` before the first slash; `""` when absent. */
function providerIdOf(model: string): string {
  const trimmed = model.trim();
  const slash = trimmed.indexOf("/");
  return slash > 0 ? trimmed.slice(0, slash) : "";
}

/** Numeric fields, each with the label its refusal names. */
const NUMERIC: readonly (readonly [keyof Draft, string])[] = [
  ["embedding_dim", "Vector size"],
  ["max_input_tokens", "Token limit"],
  ["timeout_ms", "Request timeout"],
  ["connect_timeout_ms", "Connect timeout"],
];

/** Required fields, each with the label its refusal names. */
const REQUIRED: readonly (readonly [keyof Draft, string])[] = [
  ["model", "Model"],
  ["base_url", "Endpoint"],
  ["embedding_dim", "Vector size"],
  ["max_input_tokens", "Token limit"],
  ["tokenizer", "Tokenizer"],
  ["fallback_policy", "Over the limit"],
  ["timeout_ms", "Request timeout"],
  ["connect_timeout_ms", "Connect timeout"],
];

/** The declaration as it reads back, or `null` when nothing is declared. */
interface Declared {
  model: ModelSettingWire | null;
  provider: ProviderSettingWire | null;
  /**
   * EVERY declared provider row, not just the paired one. A save may repoint
   * the route at a provider that is already declared, and that row's leaves are
   * as loseable as the paired row's — keeping only the pair is what made them
   * loseable.
   */
  providers: ProviderSettingWire[];
}

function toDraft(d: Declared): Draft {
  const m = d.model?.setting;
  const p = d.provider?.setting;
  return {
    model: m?.model ?? "",
    provider_id: d.provider?.provider_id ?? "",
    base_url: p?.base_url ?? "",
    auth_mode: p?.auth_mode ?? "api_key",
    key_env_var: p?.key_env_var ?? "",
    embedding_dim: m?.embedding_dim?.toString() ?? "",
    max_input_tokens: m?.max_input_tokens?.toString() ?? "",
    tokenizer: m?.tokenizer ?? "",
    fallback_policy: m?.fallback_policy ?? "",
    timeout_ms: p?.timeout_ms?.toString() ?? "",
    connect_timeout_ms: p?.connect_timeout_ms?.toString() ?? "",
    switch_note: "",
  };
}

/**
 * Reads both halves and pairs them: the `embed_content` model row, and the
 * provider row the model's own prefix names. A model whose provider is missing
 * reads back as an INCOMPLETE route rather than a declared one, because that is
 * exactly the state ingest refuses on.
 */
async function readDeclaration(
  client: ReturnType<typeof createHyllaClient>,
): Promise<Declared> {
  const [models, providers] = await Promise.all([
    client.modelSettingsList(),
    client.providerSettingsList(),
  ]);
  const model = models.find((m) => m.algo_id === ALGO_ID) ?? null;
  const wanted = providerIdOf(model?.setting.model ?? "");
  return {
    model,
    provider: providers.find((p) => p.provider_id === wanted) ?? null,
    providers,
  };
}

/** Declare the endpoint and model ingest embeds with. */
export function EmbeddingRoutePanel() {
  const client = useMemo(() => createHyllaClient(), []);
  const [declared, setDeclared] = useState<Declared | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [draft, setDraft] = useState<Draft | null>(null);
  const [formError, setFormError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  async function reload(): Promise<void> {
    try {
      setDeclared(await readDeclaration(client));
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
        const next = await readDeclaration(client);
        if (!cancelled) {
          setDeclared(next);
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

  /**
   * Editing the model REPOINTS the write, so the connection fields follow it.
   *
   * When the typed prefix names a provider that is ALREADY DECLARED, this loads
   * that provider's own stored row into the five fields. Otherwise the write
   * would carry the previously-paired provider's endpoint and key name onto it
   * — a silent overwrite of a row the person never opened, and one this form
   * cannot show them.
   *
   * This reads the snapshot the form opened over, which a concurrent declaring
   * writer can outrun; `save` re-reads and refuses on exactly that gap, so the
   * two together are what make everything a save writes on screen first.
   *
   * A prefix NO row declares leaves the fields alone: there is nothing to load,
   * and what is on screen becomes the new row, visible and editable. And
   * reloading only on a CHANGE of declared id is what keeps retyping the model
   * over the same provider from reverting the person's own edits.
   *
   * The note is written HERE, on the same branch that moves the fields, so the
   * two cannot disagree about whether a load happened.
   */
  function setModel(value: string): void {
    const rows = declared?.providers ?? [];
    setDraft((d) => {
      if (!d) return d;
      const next = providerIdOf(value);
      const row = rows.find((p) => p.provider_id === next)?.setting;
      if (!row || next === d.provider_id) return { ...d, model: value };
      return {
        ...d,
        model: value,
        ...connectionOf(next, row),
        switch_note: `Loaded the ${loadedFields(row)} saved for ${next}.`,
      };
    });
  }

  /**
   * Choosing an open endpoint CLEARS the key name with it.
   *
   * The key field is hidden in that mode, so a name carried over from `api_key`
   * is one nobody can see or delete — and the save guard refuses on it, naming a
   * field that is not on the screen. That is a dead end, not a correction.
   */
  function setAuthMode(mode: string): void {
    setDraft((d) =>
      d
        ? {
            ...d,
            auth_mode: mode,
            key_env_var: mode === "none" ? "" : d.key_env_var,
          }
        : d,
    );
  }

  /**
   * `from` is the SUCCESSFUL read this form was OPENED over — what the person
   * has actually seen — and it is a PARAMETER because that is what makes a save
   * without one unrepresentable. A write REPLACES two rows whole while this
   * form edits a slice of each, so with no snapshot the remaining leaves are
   * erased by a form that never showed them, and a component-state read could
   * be `null` exactly when the read failed.
   *
   * The unshown leaves are carried out of a FRESH read taken at the write, not
   * out of `from`: `from` answers "was this on screen", the fresh read answers
   * "what is in the row", and conflating them is how a row declared while this
   * form sat open gets rebuilt from fields describing a different provider.
   */
  async function save(from: Declared): Promise<void> {
    if (!draft) return;
    for (const [key, label] of REQUIRED) {
      if (!draft[key].trim()) return setFormError(`${label} is required.`);
    }
    // Read RAW: only an EMPTY field is a cleared one. `Number` trims
    // internally, so a whitespace-only field would otherwise pass as `0`.
    for (const [key, label] of NUMERIC) {
      const raw = draft[key];
      const parsed = Number(raw);
      if (!(Number.isSafeInteger(parsed) && parsed > 0)) {
        return setFormError(
          `${label} must be a whole number above zero — got “${raw}”.`,
        );
      }
    }
    const providerId = providerIdOf(draft.model);
    if (!providerId) {
      return setFormError(
        `Model must start with the provider and a slash — got “${draft.model.trim()}”.`,
      );
    }
    // A key NAME belongs to `api_key` only; the backend refuses the other
    // pairing, and saying so here points at the field rather than the row.
    const keyName = draft.key_env_var.trim();
    if (draft.auth_mode === "api_key" && !keyName) {
      return setFormError("Key variable name is required for an API key.");
    }
    if (draft.auth_mode === "none" && keyName) {
      return setFormError(
        "Remove the key variable name, or switch to API key.",
      );
    }
    // A client guard that can only say NO. The backend holds the domain and
    // refuses this too, so nothing widens here; what this buys is WORDS. The
    // backend's refusal is a character class, and a character class is the
    // least readable way to tell someone they pasted their key.
    if (keyName && !/^[A-Z_][A-Z0-9_]*$/.test(keyName)) {
      return setFormError(
        "That looks like a key, not a variable name. This field takes a name like OPENROUTER_API_KEY. Your key stays in your environment.",
      );
    }

    setBusy(true);
    try {
      // The row this save writes is re-read HERE, at the irreversible step. The
      // same settings db is written by another window, the Tauri command and
      // the operator MCP tool, and the five fields were loaded from a list read
      // when this form opened. So a destination can have moved underneath them
      // two ways: DECLARED since — `setModel` never loaded it and the fields
      // still describe whichever provider was paired at open — or CHANGED since
      // — loaded, then rewritten elsewhere, so a save would put the aged values
      // back. Both replace a real endpoint, key name and timeouts nobody here
      // ever saw, and neither is visible to a form-open list, which is a
      // preflight and can never authorize an overwrite (HYLLA.md §9). A FAILED
      // read lands in the catch below, so a save over an unreadable route
      // writes nothing rather than guessing.
      const fresh = await readDeclaration(client);
      const arrived = fresh.providers.find((p) => p.provider_id === providerId);
      const opened = from.providers.find((p) => p.provider_id === providerId);
      if (
        arrived &&
        connectionMoved(providerId, opened?.setting, arrived.setting)
      ) {
        // Refuse ONCE and show what arrived, rather than merging silently: the
        // person asked to write a row that turned out to hold something else,
        // and the only honest next screen is that row's own values under their
        // eyes.
        //
        // Putting them there OVERWRITES whatever the person had typed into the
        // same five fields — the same last-read-wins loss this guard exists to
        // prevent, pointed the other way. It is still the right screen: a form
        // cannot show two values in one box. So the fields that MOVED are named
        // rather than left for someone to spot, and "save again" no longer
        // reads as an instruction to commit values nobody has looked at.
        //
        // Which of them the person TYPED is not asked, because the form keeps
        // no record of what it last put on screen and a guess either way would
        // be a claim about their work. What changed is observable; who authored
        // it is not.
        const now = connectionOf(providerId, arrived.setting);
        const replaced = (Object.keys(CONNECTION_LABELS) as ConnectionField[])
          .filter((field) => draft[field] !== now[field])
          .map((field) => CONNECTION_LABELS[field]);
        setDeclared(fresh);
        setDraft((d) => (d ? { ...d, ...now } : d));
        return setFormError(
          replaced.length
            ? `${providerId} was saved somewhere else while this was open. Replaced on screen with its saved values: ${andList(replaced)}. Check them, then save again.`
            : `${providerId} was saved somewhere else while this was open. Nothing on screen changed. Save again.`,
        );
      }

      // A settings write REPLACES the whole row, and this form edits a SLICE of
      // both rows. The provider's `response_format` is declarable in TOML alone;
      // the model's `reasoning_effort` and batch leaves are declarable in TOML,
      // through `hylla_settings_model_set`, and in the algo-models panel. None
      // has a field here, so rebuilding from the draft erases them silently when
      // someone opens this form to change a timeout. Carry the stored row and
      // overwrite only what was edited.
      //
      // Carried from the row THIS SAVE WRITES, found by the id being written —
      // never from the pair that was loaded. Retyping the model at an
      // ALREADY-DECLARED provider writes that row, so reading the loaded pair
      // would carry nothing and rebuild it from this form's fields alone. A
      // provider id no row declares genuinely has no leaves to keep. The leaves
      // this form DOES show are kept in step by `setModel`, which loads that
      // row the moment the model repoints at it.
      const priorProvider: Partial<ProviderSetting> = arrived?.setting ?? {};
      // The key NAME is the one exception — CLEARING it must reach the row, and
      // a carried value would outlive the switch to `auth_mode: "none"`.
      const { key_env_var: _cleared, ...carriedProvider } = priorProvider;

      // The provider FIRST: a model row naming a provider table that does not
      // exist is the state this panel exists to prevent.
      const provider: ProviderSettingWire = {
        provider_id: providerId,
        setting: {
          ...carriedProvider,
          base_url: draft.base_url.trim(),
          auth_mode: draft.auth_mode,
          ...(keyName ? { key_env_var: keyName } : {}),
          timeout_ms: Number(draft.timeout_ms),
          connect_timeout_ms: Number(draft.connect_timeout_ms),
        },
        updated_at: 0,
      };
      await client.providerSettingsUpsert(provider);

      const setting: AlgoModelSetting = {
        ...(fresh.model?.setting ?? {}),
        model: draft.model.trim(),
        embedding_dim: Number(draft.embedding_dim),
        max_input_tokens: Number(draft.max_input_tokens),
        tokenizer: draft.tokenizer.trim(),
        fallback_policy: draft.fallback_policy,
      };
      await client.modelSettingsUpsert({
        algo_id: ALGO_ID,
        setting,
        updated_at: 0,
      });

      setDraft(null);
      setFormError(null);
      await reload();
    } catch (e) {
      setFormError(e instanceof HyllaClientError ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  }

  const model = declared?.model ?? null;
  const provider = declared?.provider ?? null;
  const complete = model !== null && provider !== null;

  return (
    <div className="flex flex-col gap-3" data-testid="embed-route-panel">
      <div className="flex items-center justify-between gap-3">
        <div className="flex min-w-0 flex-col gap-0.5">
          <Label>Embedding route</Label>
          <span className="text-xs text-muted-foreground">
            Ingest will not run until this is declared.
          </span>
        </div>
        <Button
          variant="outline"
          size="sm"
          data-testid="embed-route-edit"
          // A form can only be opened over a snapshot `save` can carry from, so
          // the destructive write is unreachable rather than refused. A fresh
          // install still reaches it: nothing declared reads back as an EMPTY
          // `Declared`, which `toDraft` renders as the blank form.
          disabled={declared === null}
          onClick={() => {
            if (!declared) return;
            setDraft(toDraft(declared));
            setFormError(null);
          }}
        >
          {complete ? "Edit route" : "Declare route"}
        </Button>
      </div>

      {loadError ? (
        <Alert
          variant="destructive"
          data-tone="error"
          data-testid="embed-route-load-error"
        >
          <AlertTitle>Could not read the embedding route</AlertTitle>
          <AlertDescription className="flex flex-col items-start gap-2">
            {/* Only said where it is TRUE: a later reload can fail over a
                snapshot already in hand, and editing stays open there. */}
            {declared === null ? (
              <span>Editing is off until this loads.</span>
            ) : (
              <span>Showing the last route that loaded.</span>
            )}
            <span className="text-xs opacity-90">{loadError}</span>
            <Button
              variant="outline"
              size="sm"
              data-testid="embed-route-retry"
              onClick={() => void reload()}
            >
              Try again
            </Button>
          </AlertDescription>
        </Alert>
      ) : null}

      {declared === null && !loadError ? (
        <p className="text-xs text-muted-foreground">Loading…</p>
      ) : null}

      {declared !== null && !complete ? (
        <div
          className="rounded-2xl border border-dashed border-border/60 bg-card/40 px-4 py-4"
          data-testid="embed-route-empty"
        >
          <p className="text-sm">No embedding route declared.</p>
          <p className="mt-1 text-xs text-muted-foreground">
            {model && !provider
              ? `The model names “${providerIdOf(model.setting.model)}”, which has no endpoint yet.`
              : "Declare an endpoint and a model to ingest anything."}
          </p>
        </div>
      ) : null}

      {complete ? (
        <dl
          className="grid grid-cols-[auto_1fr] gap-x-4 gap-y-1 rounded-2xl border border-border/60 bg-card/40 px-4 py-3 text-xs"
          data-testid="embed-route-summary"
        >
          <dt className="text-muted-foreground">Model</dt>
          <dd className="truncate">{model.setting.model}</dd>
          <dt className="text-muted-foreground">Endpoint</dt>
          <dd className="truncate">{provider.setting.base_url}</dd>
          <dt className="text-muted-foreground">Key from</dt>
          <dd className="truncate">
            {provider.setting.key_env_var ?? "no key — open endpoint"}
          </dd>
          <dt className="text-muted-foreground">Vector size</dt>
          <dd>{model.setting.embedding_dim}</dd>
        </dl>
      ) : null}

      {/* BOTH, and `declared` is the load-bearing half: it is the snapshot
          `save` carries the unshown leaves out of, and passing it in from here
          is what makes a save without one unrepresentable rather than
          refused. */}
      {draft && declared ? (
        <form
          data-testid="embed-route-form"
          className="flex flex-col gap-4 rounded-2xl border border-border/60 bg-card/40 p-4"
          onSubmit={(e) => {
            e.preventDefault();
            void save(declared);
          }}
        >
          {formError ? (
            <Alert
              variant="destructive"
              data-tone="error"
              data-testid="embed-route-error"
            >
              <AlertDescription>{formError}</AlertDescription>
            </Alert>
          ) : null}

          <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
            <Field
              label="Model"
              id="embed-field-model"
              hint="Provider, then the model. Example: openrouter/openai/text-embedding-3-small"
              // Five fields changing under someone who typed in a sixth is a
              // surprise unless it is said — and said where a screen reader
              // hears it, since the person doing the typing may never see the
              // line. PAST tense, and recorded at the load rather than derived
              // from the draft: a present-tense claim about what the fields
              // hold goes false on the next keystroke, and a derived one goes
              // SILENT on a load that lands back where it started.
              note={{
                testId: "embed-route-provider-switched",
                text: draft.switch_note,
              }}
            >
              <Input
                id="embed-field-model"
                aria-describedby="embed-field-model-hint"
                value={draft.model}
                placeholder="openrouter/openai/text-embedding-3-small"
                onChange={(e) => setModel(e.target.value)}
              />
            </Field>
            <Field
              label="Endpoint"
              id="embed-field-base_url"
              hint="Any OpenAI-compatible URL. Example: https://openrouter.ai/api/v1"
            >
              <Input
                id="embed-field-base_url"
                aria-describedby="embed-field-base_url-hint"
                value={draft.base_url}
                placeholder="https://openrouter.ai/api/v1"
                onChange={(e) => set("base_url", e.target.value)}
              />
            </Field>
            <Field label="Sign in with" id="embed-field-auth_mode">
              <Select value={draft.auth_mode} onValueChange={setAuthMode}>
                <SelectTrigger id="embed-field-auth_mode">
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  <SelectItem value="api_key">An API key</SelectItem>
                  <SelectItem value="none">Nothing — open endpoint</SelectItem>
                </SelectContent>
              </Select>
            </Field>
            {draft.auth_mode === "api_key" ? (
              <Field
                label="Key variable name"
                id="embed-field-key_env_var"
                hint="The NAME of an environment variable, never the key. Hylla reads its value when it runs. Example: OPENROUTER_API_KEY"
              >
                <Input
                  id="embed-field-key_env_var"
                  aria-describedby="embed-field-key_env_var-hint"
                  value={draft.key_env_var}
                  placeholder="OPENROUTER_API_KEY"
                  onChange={(e) => set("key_env_var", e.target.value)}
                />
              </Field>
            ) : null}
            <Field
              label="Vector size"
              id="embed-field-embedding_dim"
              hint="What your model returns. Example: 1536"
            >
              <Input
                id="embed-field-embedding_dim"
                aria-describedby="embed-field-embedding_dim-hint"
                inputMode="numeric"
                value={draft.embedding_dim}
                placeholder="1536"
                onChange={(e) => set("embedding_dim", e.target.value)}
              />
            </Field>
          </div>

          <Fold
            title="Limits and timeouts"
            className="rounded-xl border border-border/50 px-3 py-1"
            labelClassName="text-xs font-medium"
          >
            <div className="mt-3 mb-2 grid grid-cols-1 gap-4 sm:grid-cols-2">
              <Field
                label="Token limit"
                id="embed-field-max_input_tokens"
                hint="Most tokens in one input. Example: 8191"
              >
                <Input
                  id="embed-field-max_input_tokens"
                  aria-describedby="embed-field-max_input_tokens-hint"
                  inputMode="numeric"
                  value={draft.max_input_tokens}
                  placeholder="8191"
                  onChange={(e) => set("max_input_tokens", e.target.value)}
                />
              </Field>
              <Field
                label="Tokenizer"
                id="embed-field-tokenizer"
                hint="Counts against that limit. Only cl100k_base works today."
              >
                <Input
                  id="embed-field-tokenizer"
                  aria-describedby="embed-field-tokenizer-hint"
                  value={draft.tokenizer}
                  placeholder="cl100k_base"
                  onChange={(e) => set("tokenizer", e.target.value)}
                />
              </Field>
              <Field
                label="Over the limit"
                id="embed-field-fallback_policy"
                hint="Skipping is the only one that runs today."
              >
                <Select
                  value={draft.fallback_policy || undefined}
                  onValueChange={(v) => set("fallback_policy", v)}
                >
                  <SelectTrigger
                    id="embed-field-fallback_policy"
                    aria-describedby="embed-field-fallback_policy-hint"
                  >
                    <SelectValue placeholder="Choose" />
                  </SelectTrigger>
                  {/*
                   * The other two policies are OFFERED AND DISABLED rather than
                   * hidden: `split` and `resummarize` are real declarations the
                   * config cascade accepts, so hiding them would misdescribe
                   * the domain, while leaving them pickable hands a person a
                   * route that fails the moment content ingest runs
                   * (`validate_content_fallback`). Each says why it is off.
                   */}
                  <SelectContent>
                    <SelectItem value="reject">Skip it and say so</SelectItem>
                    <SelectItem value="split" disabled>
                      Split it up — not built yet
                    </SelectItem>
                    <SelectItem value="resummarize" disabled>
                      Summarise it — never for content
                    </SelectItem>
                  </SelectContent>
                </Select>
              </Field>
              <Field
                label="Request timeout"
                id="embed-field-timeout_ms"
                hint="Milliseconds. Example: 30000"
              >
                <Input
                  id="embed-field-timeout_ms"
                  aria-describedby="embed-field-timeout_ms-hint"
                  inputMode="numeric"
                  value={draft.timeout_ms}
                  placeholder="30000"
                  onChange={(e) => set("timeout_ms", e.target.value)}
                />
              </Field>
              <Field
                label="Connect timeout"
                id="embed-field-connect_timeout_ms"
                hint="Milliseconds. Example: 5000"
              >
                <Input
                  id="embed-field-connect_timeout_ms"
                  aria-describedby="embed-field-connect_timeout_ms-hint"
                  inputMode="numeric"
                  value={draft.connect_timeout_ms}
                  placeholder="5000"
                  onChange={(e) => set("connect_timeout_ms", e.target.value)}
                />
              </Field>
            </div>
          </Fold>

          <div className="flex justify-end gap-2">
            <Button
              type="button"
              variant="ghost"
              size="sm"
              data-testid="embed-route-cancel"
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
              data-testid="embed-route-save"
            >
              {busy ? "Saving…" : "Save route"}
            </Button>
          </div>
        </form>
      ) : null}
    </div>
  );
}

/** Labelled field; the hint is wired as the control's description. */
function Field({
  label,
  id,
  hint,
  note,
  children,
}: {
  label: string;
  id: string;
  hint?: string;
  /**
   * A spoken slot for something that HAPPENED to this field, mounted for as
   * long as the field is — empty text included.
   *
   * `role="status"` carries an implicit `aria-live="polite"`, so the words are
   * announced at the next quiet moment rather than cutting across the typing
   * that caused them. The region is kept MOUNTED and only its contents change,
   * because one that arrives together with its words is announced unevenly
   * across screen readers (ARIA APG, live-region practice: the region is the
   * container, the change is its content). `aria-describedby` is the wrong
   * instrument here — a description is spoken when the control takes focus,
   * and focus is already in the field that triggered this.
   */
  note?: { testId: string; text: string };
  children: React.ReactNode;
}) {
  return (
    <div className="flex flex-col gap-1.5">
      <Label htmlFor={id} className="text-xs">
        {label}
      </Label>
      {children}
      {hint ? (
        <p id={`${id}-hint`} className="text-[0.6875rem] text-muted-foreground">
          {hint}
        </p>
      ) : null}
      {/* UNDER the hint: how to fill the field is what a first read needs, and
          an event that has not happened yet must not come first. `empty:` keeps
          the silent region out of the layout without taking it out of the
          accessibility tree, which `hidden` would. */}
      {note ? (
        <p
          role="status"
          data-testid={note.testId}
          className="text-[0.6875rem] text-foreground empty:sr-only"
        >
          {note.text}
        </p>
      ) : null}
    </div>
  );
}
