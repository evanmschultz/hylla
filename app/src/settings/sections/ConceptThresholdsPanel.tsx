/**
 * The per-model concept-link thresholds (`concepts.analogy_policy`): for each
 * model, the lowest embedding match that reaches the judge and the lowest
 * judge confidence that links two concepts, plus how many pairs one
 * submission may queue.
 *
 * The row is stored whole, so every change here — add, edit, delete, budget —
 * saves the whole row through ONE backend check, the same one the command line
 * and the corpus linker use. A value outside 0 to 1 is refused there and the
 * refusal is shown here; the panel never clamps or fills one in. Hylla ships
 * no thresholds, so an empty panel says that linking cannot run yet.
 */

import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import type {
  ConceptAnalogyPolicy,
  HyllaClient,
  ModelThresholds,
} from "@/lib/hylla";
import { createHyllaClient, HyllaClientError } from "@/lib/hylla";
import { useEffect, useMemo, useState } from "react";
import { FormField } from "../components/FormField";

/** Raw text, so a value the person typed reaches the refusal unchanged. */
export interface ThresholdDraft {
  model: string;
  embed: string;
  judge: string;
}

const BLANK: ThresholdDraft = { model: "", embed: "", judge: "" };

/** What a refusal calls each field. */
const LABELS = {
  embed: "Embedding match",
  judge: "Judge confidence",
} as const;

function message(e: unknown): string {
  return e instanceof HyllaClientError || e instanceof Error
    ? e.message
    : String(e);
}

/**
 * A number from the person's text, or the reason it is not one. Only a
 * finite number passes; the range is the backend's to check.
 */
export function readNumber(label: string, raw: string): number | string {
  if (raw.trim() === "" || !Number.isFinite(Number(raw))) {
    return `${label} must be a number from 0 to 1 — got “${raw}”.`;
  }
  return Number(raw);
}

/** The row with `model`'s thresholds set (or added), every other kept. */
export function withModel(
  policy: ConceptAnalogyPolicy,
  model: string,
  thresholds: ModelThresholds,
  replacing?: string,
): ConceptAnalogyPolicy {
  const next = { ...policy.thresholds };
  if (replacing !== undefined) delete next[replacing];
  next[model] = thresholds;
  return { ...policy, thresholds: next };
}

/** The row without `model`, every other kept. */
export function withoutModel(
  policy: ConceptAnalogyPolicy,
  model: string,
): ConceptAnalogyPolicy {
  const next = { ...policy.thresholds };
  delete next[model];
  return { ...policy, thresholds: next };
}

type Props = {
  /** Injected in tests; the app builds its own. */
  client?: Pick<
    HyllaClient,
    "conceptAnalogyPolicyGet" | "conceptAnalogyPolicySet"
  >;
};

type Loaded =
  | { kind: "loading" }
  | { kind: "ready"; policy: ConceptAnalogyPolicy | null }
  | { kind: "failed"; message: string };

export function ConceptThresholdsPanel({ client: injected }: Props = {}) {
  const client = useMemo(() => injected ?? createHyllaClient(), [injected]);
  const [loaded, setLoaded] = useState<Loaded>({ kind: "loading" });
  const [draft, setDraft] = useState<ThresholdDraft | null>(null);
  /** The model the open form edits; `undefined` for a new one. */
  const [editing, setEditing] = useState<string | undefined>(undefined);
  const [budget, setBudget] = useState("");
  const [formError, setFormError] = useState<string | null>(null);
  const [rowError, setRowError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  // Idempotent load; `live` guards the React-19 strict-mode double-mount.
  useEffect(() => {
    let live = true;
    client.conceptAnalogyPolicyGet().then(
      (policy) => {
        if (!live) return;
        setLoaded({ kind: "ready", policy });
        setBudget(policy ? String(policy.budget) : "");
      },
      (e: unknown) =>
        live && setLoaded({ kind: "failed", message: message(e) }),
    );
    return () => {
      live = false;
    };
  }, [client]);

  const policy = loaded.kind === "ready" ? loaded.policy : null;
  const models = policy ? Object.keys(policy.thresholds).sort() : [];

  /** The budget the person typed, or the reason it is not one. */
  function readBudget(): number | string {
    const raw = budget;
    const n = Number(raw);
    if (raw.trim() === "" || !Number.isSafeInteger(n)) {
      return `Most pairs per submission must be a whole number — got “${raw}”.`;
    }
    return n;
  }

  /** Saves the whole row; answers the refusal's words, or null on success. */
  async function store(next: ConceptAnalogyPolicy): Promise<string | null> {
    setBusy(true);
    try {
      const stored = await client.conceptAnalogyPolicySet(next);
      setLoaded({ kind: "ready", policy: stored });
      setBudget(String(stored.budget));
      return null;
    } catch (e) {
      return message(e);
    } finally {
      setBusy(false);
    }
  }

  async function saveModel(): Promise<void> {
    if (!draft) return;
    const model = draft.model.trim();
    if (!model) return setFormError("Model id is required.");
    const embed = readNumber(LABELS.embed, draft.embed);
    if (typeof embed === "string") return setFormError(embed);
    const judge = readNumber(LABELS.judge, draft.judge);
    if (typeof judge === "string") return setFormError(judge);
    if (editing !== model && policy && model in policy.thresholds) {
      return setFormError(
        `“${model}” already has thresholds — edit it instead.`,
      );
    }
    let base = policy;
    if (!base) {
      const pairs = readBudget();
      if (typeof pairs === "string") return setFormError(pairs);
      base = { thresholds: {}, budget: pairs };
    }
    const refused = await store(
      withModel(base, model, { embed, judge }, editing),
    );
    if (refused) return setFormError(`Not saved. ${refused}`);
    setDraft(null);
    setFormError(null);
  }

  async function removeModel(model: string): Promise<void> {
    if (!policy) return;
    const refused = await store(withoutModel(policy, model));
    setRowError(refused ? `Not removed. ${refused}` : null);
  }

  async function saveBudget(): Promise<void> {
    const pairs = readBudget();
    if (typeof pairs === "string") return setRowError(pairs);
    if (!policy) {
      return setRowError("Add a model first. The budget saves with it.");
    }
    const refused = await store({ ...policy, budget: pairs });
    setRowError(refused ? `Not saved. ${refused}` : null);
  }

  const budgetId = "concept-thresholds-budget";

  return (
    <div
      className="flex flex-col gap-3"
      data-testid="concept-thresholds-panel"
      data-setting-title="Concept link thresholds"
    >
      <div className="flex items-center justify-between gap-3">
        <h2 className="text-section">Concept link thresholds</h2>
        <Button
          variant="outline"
          size="sm"
          data-testid="thresholds-new"
          disabled={loaded.kind !== "ready"}
          onClick={() => {
            setDraft({ ...BLANK });
            setEditing(undefined);
            setFormError(null);
          }}
        >
          Add model
        </Button>
      </div>
      <p className="text-small text-muted-foreground">
        Lowest scores, 0 to 1, to link concepts
      </p>

      {loaded.kind === "failed" ? (
        <Alert
          variant="destructive"
          data-tone="error"
          data-testid="thresholds-load-error"
        >
          <AlertTitle>Could not load the thresholds</AlertTitle>
          <AlertDescription>{loaded.message}</AlertDescription>
        </Alert>
      ) : null}

      {rowError ? (
        <Alert
          variant="destructive"
          data-tone="error"
          data-testid="thresholds-row-error"
        >
          <AlertDescription>{rowError}</AlertDescription>
        </Alert>
      ) : null}

      <ul className="flex flex-col gap-2" data-testid="thresholds-list">
        {loaded.kind === "loading" ? (
          <li className="text-body text-muted-foreground">Loading…</li>
        ) : null}
        {loaded.kind === "ready" && models.length === 0 ? (
          <li
            className="text-body text-muted-foreground"
            data-testid="thresholds-empty"
          >
            None set. Concept linking cannot run yet.
          </li>
        ) : null}
        {policy
          ? models.map((model) => {
              const t = policy.thresholds[model];
              return (
                <li
                  key={model}
                  data-testid={`thresholds-row-${model}`}
                  className="flex items-center justify-between gap-3 rounded-2xl border border-border/60 bg-card/40 px-4 py-3"
                >
                  <div className="flex min-w-0 flex-col gap-0.5">
                    <span className="truncate text-body">{model}</span>
                    <span className="text-small text-muted-foreground">
                      {LABELS.embed} {t.embed} · {LABELS.judge} {t.judge}
                    </span>
                  </div>
                  <div className="flex shrink-0 items-center gap-2">
                    <Button
                      variant="ghost"
                      size="xs"
                      aria-label={`Edit ${model}`}
                      onClick={() => {
                        setDraft({
                          model,
                          embed: String(t.embed),
                          judge: String(t.judge),
                        });
                        setEditing(model);
                        setFormError(null);
                      }}
                    >
                      Edit
                    </Button>
                    <Button
                      variant="outline"
                      size="xs"
                      disabled={busy}
                      aria-label={`Delete ${model}`}
                      onClick={() => void removeModel(model)}
                    >
                      Delete
                    </Button>
                  </div>
                </li>
              );
            })
          : null}
      </ul>

      {loaded.kind === "ready" ? (
        <form
          onSubmit={(e) => {
            e.preventDefault();
            void saveBudget();
          }}
        >
          <FormField
            label="Most pairs per submission"
            id={budgetId}
            hint={
              policy
                ? "More are cut, and the cut is reported"
                : "Saved with the first model you add"
            }
          >
            <div className="flex items-center gap-2">
              <Input
                id={budgetId}
                inputMode="numeric"
                className="min-w-0 flex-1"
                value={budget}
                aria-describedby={`${budgetId}-hint`}
                onChange={(e) => setBudget(e.target.value)}
              />
              {policy ? (
                <Button
                  type="submit"
                  size="sm"
                  variant="outline"
                  disabled={busy}
                  data-testid="thresholds-budget-save"
                >
                  Save budget
                </Button>
              ) : null}
            </div>
          </FormField>
        </form>
      ) : null}

      {draft ? (
        <form
          data-testid="thresholds-form"
          className="flex flex-col gap-4 rounded-2xl border border-border/60 bg-card/40 p-4"
          onSubmit={(e) => {
            e.preventDefault();
            void saveModel();
          }}
        >
          <h3 className="text-section">
            {editing === undefined
              ? "New model thresholds"
              : `Edit “${editing}”`}
          </h3>

          {formError ? (
            <Alert
              variant="destructive"
              data-tone="error"
              data-testid="thresholds-error"
            >
              <AlertDescription>{formError}</AlertDescription>
            </Alert>
          ) : null}

          <div className="grid grid-cols-1 gap-4 sm:grid-cols-3">
            <FormField
              label="Model id"
              id="thresholds-field-model"
              hint="The exact id the model is called by"
            >
              <Input
                id="thresholds-field-model"
                value={draft.model}
                spellCheck={false}
                aria-describedby="thresholds-field-model-hint"
                onChange={(e) => setDraft({ ...draft, model: e.target.value })}
              />
            </FormField>
            <FormField
              label={LABELS.embed}
              id="thresholds-field-embed"
              hint="Pairs below it are not judged"
            >
              <Input
                id="thresholds-field-embed"
                inputMode="decimal"
                value={draft.embed}
                aria-describedby="thresholds-field-embed-hint"
                onChange={(e) => setDraft({ ...draft, embed: e.target.value })}
              />
            </FormField>
            <FormField
              label={LABELS.judge}
              id="thresholds-field-judge"
              hint="Pairs below it are not linked"
            >
              <Input
                id="thresholds-field-judge"
                inputMode="decimal"
                value={draft.judge}
                aria-describedby="thresholds-field-judge-hint"
                onChange={(e) => setDraft({ ...draft, judge: e.target.value })}
              />
            </FormField>
          </div>

          <div className="flex justify-end gap-2">
            <Button
              type="button"
              variant="ghost"
              size="sm"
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
              data-testid="thresholds-save"
            >
              {busy ? "Saving…" : "Save thresholds"}
            </Button>
          </div>
        </form>
      ) : null}
    </div>
  );
}
