/**
 * The per-model concept-link thresholds (`concepts.analogy_policy`): for each
 * model, the lowest embedding match that reaches the judge and the lowest
 * judge confidence that links two concepts, plus the pair budget — the most
 * candidate pairs one link run or submission keeps.
 *
 * The row is stored whole, so every change here — add, edit, delete, budget —
 * builds the next row from the one on screen and saves it through ONE backend
 * check, the same one the command line and the corpus linker use. Each save
 * names the row on screen as the one it read, and the backend stores it only
 * while that is still the stored row. If the row changed elsewhere meanwhile,
 * nothing is written: the panel says so, keeps what was typed, and offers a
 * reload, so a save never overwrites a change it has not shown. The reload
 * fills every field the person did not type with the stored value, so the
 * next save carries only what they typed over the other writer's change.
 *
 * Every refusal is said here in plain words, using the labels on screen, and
 * sits beside the field or button that caused it. The panel checks each value
 * itself so the person never has to read the backend's wording; the backend
 * still checks again, and if it refuses anyway its own words are one click
 * away. Hylla ships no thresholds, so an empty panel says linking cannot run.
 */

import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import type {
  ConceptAnalogyPolicy,
  HyllaClient,
  ModelThresholds,
} from "@/lib/hylla";
import {
  changedElsewhere,
  createHyllaClient,
  HyllaClientError,
} from "@/lib/hylla";
import { useEffect, useMemo, useRef, useState } from "react";
import { FormField } from "../components/FormField";

/** Raw text, so what the person typed is checked exactly as typed. */
export interface ThresholdDraft {
  model: string;
  embed: string;
  judge: string;
  /** Only used while no row exists: the budget saves with the first model. */
  budget: string;
}

const BLANK: ThresholdDraft = { model: "", embed: "", judge: "", budget: "" };

/** The on-screen label of each field; every refusal names its field by it. */
export const LABELS = {
  model: "Model id",
  embed: "Embedding match",
  judge: "Judge confidence",
  budget: "Pair budget",
} as const;

/** The largest budget the row holds: the backend stores a 32-bit count. */
export const MAX_BUDGET = 4_294_967_295;

/** Plain decimal digits only: no sign, exponent, hex or other base. */
const DECIMAL = /^(?:\d+(?:\.\d*)?|\.\d+)$/;
const WHOLE = /^\d+$/;

/** A count as the panel shows it, digits grouped. */
export function count(n: number): string {
  return n.toLocaleString("en-US");
}

/** A score from 0 to 1 typed in plain decimal, or why it is not one. */
export function readScore(label: string, raw: string): number | string {
  const text = raw.trim();
  const n = Number(text);
  if (!DECIMAL.test(text) || n < 0 || n > 1) {
    return `${label} must be from 0 to 1.`;
  }
  return n;
}

/** A pair budget typed as a whole number in range, or why it is not one. */
export function readBudget(raw: string): number | string {
  const text = raw.trim();
  const n = Number(text);
  if (!WHOLE.test(text) || n < 1 || n > MAX_BUDGET) {
    return `${LABELS.budget} must be a whole number from 1 to ${count(MAX_BUDGET)}.`;
  }
  return n;
}

/** A C0 or C1 control character, or DEL: what no model id holds. */
function isControl(c: string): boolean {
  const n = c.codePointAt(0) ?? 0;
  return n < 0x20 || (n >= 0x7f && n <= 0x9f);
}

/** A typed model id, spaces around it dropped, or why it is not one. */
export function readModelId(raw: string): string | { refused: string } {
  const model = raw.trim();
  if (!model) return { refused: `${LABELS.model} is required.` };
  if ([...model].some(isControl)) {
    return {
      refused: `${LABELS.model} must not hold a tab or other control character.`,
    };
  }
  return model;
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

/** Whether the open form holds text the person typed since it opened. */
export function edited(draft: ThresholdDraft, opened: ThresholdDraft): boolean {
  return (Object.keys(BLANK) as (keyof ThresholdDraft)[]).some(
    (k) => draft[k] !== opened[k],
  );
}

/** Said only where the person typed something, so the promise is true. */
const KEPT = " What you typed is kept.";

/** What a refused change would have done: save a value, or delete a model. */
export type Verb = "save" | "delete";

const NOT_DONE: Record<Verb, string> = {
  save: "Not saved",
  delete: "Not deleted",
};

/** The refusal of a change built on a row that changed elsewhere. */
export function changedElsewhereText(
  typed: boolean,
  verb: Verb = "save",
): string {
  return `${NOT_DONE[verb]}: these thresholds changed elsewhere. Reload, then ${verb} again.${typed ? KEPT : ""}`;
}

/** The refusal of a change Hylla turned down for another reason. */
export function refusedText(verb: Verb): string {
  return `${NOT_DONE[verb]}: Hylla refused this change.`;
}

/** Said beside a typed field whose stored value changed elsewhere. */
export function storedNowText(value: string): string {
  return `Stored value is now ${value}.`;
}

/** The score fields an edit form shows a stored value in. */
const SCORES = ["embed", "judge"] as const;
type Score = (typeof SCORES)[number];

/**
 * The open form: what is in each field, what each field held when it last
 * showed the stored value, and, for a typed field whose stored value has
 * changed since, the words that say so.
 */
export interface FormState {
  draft: ThresholdDraft;
  opened: ThresholdDraft;
  notes: Partial<Record<Score, string>>;
}

/**
 * The form after a reload that read `stored` for the model it edits. A field
 * the person did not type takes the stored value, so a save never writes back
 * a value nobody typed over a change made elsewhere; a typed field keeps what
 * was typed and, if its stored value moved, says what it is now.
 */
export function reconcile(
  form: FormState,
  stored: ModelThresholds | undefined,
): FormState {
  // No stored value to take: a new model, or one deleted meanwhile, which
  // the save refuses by name.
  if (stored === undefined) return form;
  const draft = { ...form.draft };
  const opened = { ...form.opened };
  const notes = { ...form.notes };
  for (const k of SCORES) {
    const fresh = String(stored[k]);
    if (form.draft[k] === form.opened[k]) {
      draft[k] = fresh;
    } else if (fresh !== form.opened[k]) {
      notes[k] = storedNowText(fresh);
    }
    opened[k] = fresh;
    if (draft[k] === fresh) delete notes[k];
  }
  return { draft, opened, notes };
}

/**
 * The budget note after a reload that read `fresh` in place of `shown`, the
 * row on screen. `kept` says the budget field held typed text. Whenever the
 * note says anything it names the budget stored now, so it is never stale;
 * an untyped field shows the stored budget itself and needs none.
 */
export function budgetNoteAfterReload(
  note: string,
  kept: boolean,
  shown: ConceptAnalogyPolicy | null,
  fresh: ConceptAnalogyPolicy | null,
): string {
  if (!kept || fresh === null) return "";
  return note !== "" || shown?.budget !== fresh.budget
    ? storedNowText(count(fresh.budget))
    : "";
}

/** The status after a reload. */
export function reloadedText(typed: boolean): string {
  return `Reloaded.${typed ? KEPT : ""}`;
}

/**
 * A refusal in plain words, with what Hylla itself said when it said it.
 * `stale` marks one caused by a change made elsewhere, which a reload clears.
 */
interface Refusal {
  text: string;
  detail?: string;
  stale?: boolean;
}

type Field = "model" | "embed" | "judge" | "budget";

/** A change not made, and which field of the form caused it, if one did. */
interface Refused {
  refused: Refusal;
  field?: Field;
}

function detail(e: unknown): string {
  return e instanceof HyllaClientError || e instanceof Error
    ? e.message
    : String(e);
}

const IDS = {
  add: "thresholds-new",
  status: "thresholds-status",
  save: "thresholds-save",
  budget: "concept-thresholds-budget",
  budgetSave: "thresholds-budget-save",
  reloadError: "thresholds-reload-error",
  field: (f: Field) => `thresholds-field-${f}`,
  row: (model: string) => `thresholds-row-${model}`,
  edit: (model: string) => `thresholds-edit-${model}`,
  remove: (model: string) => `thresholds-delete-${model}`,
} as const;

function RefusalText({
  id,
  testId,
  refusal,
  onReload,
}: {
  id: string;
  testId: string;
  refusal: Refusal;
  /** Offered only for a refusal a reload clears. */
  onReload?: () => void;
}) {
  return (
    <div
      id={id}
      role="alert"
      data-tone="error"
      data-testid={testId}
      className="flex flex-col items-start gap-1 text-small text-destructive"
    >
      <p>{refusal.text}</p>
      {refusal.stale && onReload ? (
        <Button
          type="button"
          variant="outline"
          size="xs"
          data-testid={`${testId}-reload`}
          onClick={onReload}
        >
          Reload
        </Button>
      ) : null}
      {refusal.detail ? (
        <details className="text-muted-foreground">
          <summary className="cursor-pointer">What Hylla said</summary>
          <p className="break-words">{refusal.detail}</p>
        </details>
      ) : null}
    </div>
  );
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

/** The budget field's text for a row, so an untouched field follows it. */
function budgetText(policy: ConceptAnalogyPolicy | null): string {
  return policy ? String(policy.budget) : "";
}

export function ConceptThresholdsPanel({ client: injected }: Props = {}) {
  const client = useMemo(() => injected ?? createHyllaClient(), [injected]);
  const [loaded, setLoaded] = useState<Loaded>({ kind: "loading" });
  const [form, setForm] = useState<FormState | null>(null);
  const draft = form?.draft ?? null;
  /** The model the open form edits; `undefined` for a new one. */
  const [editing, setEditing] = useState<string | undefined>(undefined);
  const [budget, setBudget] = useState("");
  /** Said beside a typed budget whose stored value changed elsewhere. */
  const [budgetNote, setBudgetNote] = useState("");
  const [formErrors, setFormErrors] = useState<
    Partial<Record<Field | "save", Refusal>>
  >({});
  const [budgetError, setBudgetError] = useState<Refusal | null>(null);
  const [rowErrors, setRowErrors] = useState<Record<string, Refusal>>({});
  const [reloadError, setReloadError] = useState<Refusal | null>(null);
  const [status, setStatus] = useState("");
  const [busy, setBusy] = useState(false);
  /** The id of the element to focus once the next render settles. */
  const [focusId, setFocusId] = useState<string | null>(null);
  /** The button that opened the form, so Cancel can hand focus back. */
  const opener = useRef<string>(IDS.add);

  // Idempotent load; `live` guards the React-19 strict-mode double-mount.
  useEffect(() => {
    let live = true;
    client.conceptAnalogyPolicyGet().then(
      (policy) => {
        if (!live) return;
        setLoaded({ kind: "ready", policy });
        setBudget(budgetText(policy));
      },
      (e: unknown) => live && setLoaded({ kind: "failed", message: detail(e) }),
    );
    return () => {
      live = false;
    };
  }, [client]);

  // Focus lands only after the change it follows has rendered, so it never
  // falls to the page when the focused control goes away.
  useEffect(() => {
    if (focusId === null || busy) return;
    const target =
      document.getElementById(focusId) ?? document.getElementById(IDS.status);
    target?.focus();
    setFocusId(null);
  });

  const policy = loaded.kind === "ready" ? loaded.policy : null;
  const models = policy ? Object.keys(policy.thresholds).sort() : [];

  /** Shows `next` as the stored row; a budget field left as it was follows. */
  function show(next: ConceptAnalogyPolicy | null) {
    const was = budgetText(policy);
    setLoaded({ kind: "ready", policy: next });
    setBudget((typed) => (typed === was ? budgetText(next) : typed));
  }

  /** Whether the budget field holds text other than the stored budget. */
  function budgetTyped(): boolean {
    return budget !== budgetText(policy);
  }

  /** Whether the open form holds text the person typed. */
  function formTyped(): boolean {
    return form !== null && edited(form.draft, form.opened);
  }

  /** Puts `value` in field `f` of the open form. */
  function typeInto(f: keyof ThresholdDraft, value: string) {
    setForm((open) =>
      open ? { ...open, draft: { ...open.draft, [f]: value } } : open,
    );
  }

  /**
   * Builds the next row from the one on screen and stores it in that one's
   * place. Answers the row as stored, or why nothing was written. `typed`
   * says whether the change carries text the person typed, which a refusal
   * then promises to keep.
   */
  async function write(
    build: (
      current: ConceptAnalogyPolicy | null,
    ) => ConceptAnalogyPolicy | Refused,
    typed: boolean,
    verb: Verb = "save",
  ): Promise<ConceptAnalogyPolicy | Refused> {
    const read = policy;
    const next = build(read);
    if ("refused" in next) return next;
    setBusy(true);
    try {
      const stored = await client.conceptAnalogyPolicySet(next, read);
      show(stored);
      return stored;
    } catch (e) {
      return {
        refused: changedElsewhere(e)
          ? {
              text: changedElsewhereText(typed, verb),
              detail: detail(e),
              stale: true,
            }
          : { text: refusedText(verb), detail: detail(e) },
      };
    } finally {
      setBusy(false);
    }
  }

  /**
   * Reads the stored row again. Every field the person did not type takes
   * the stored value; a typed one keeps what was typed, and says so beside
   * it when its stored value changed meanwhile.
   */
  async function reload(): Promise<void> {
    if (busy) return;
    // Read before the row on screen changes, which moves what counts as typed.
    const typed = formTyped() || budgetTyped();
    const shown = policy;
    const budgetKept = budgetTyped();
    const model = editing;
    setBusy(true);
    try {
      let fresh: ConceptAnalogyPolicy | null;
      try {
        fresh = await client.conceptAnalogyPolicyGet();
      } catch (e) {
        setReloadError({
          text: "Could not reload the thresholds. Try again.",
          detail: detail(e),
        });
        return;
      }
      show(fresh);
      if (model !== undefined) {
        setForm((open) =>
          open ? reconcile(open, fresh?.thresholds[model]) : open,
        );
      }
      setBudgetNote((note) =>
        budgetNoteAfterReload(note, budgetKept, shown, fresh),
      );
      setReloadError(null);
      const kept = (r: Refusal | null | undefined) => r && !r.stale;
      setRowErrors((errors) =>
        Object.fromEntries(Object.entries(errors).filter(([, r]) => kept(r))),
      );
      setBudgetError((r) => (kept(r) ? r : null));
      setFormErrors(({ save, ...rest }) =>
        kept(save) ? { ...rest, save } : rest,
      );
      setStatus(reloadedText(typed));
      setFocusId(IDS.status);
    } finally {
      setBusy(false);
    }
  }

  /**
   * Why a save under `model`, an id the row on screen already holds, is not
   * made. The screen may be stale, so the store decides: an id still stored
   * is refused by name, and one deleted meanwhile is a change made elsewhere,
   * which a reload clears so the same save can go through.
   */
  async function stillTaken(model: string, typed: boolean): Promise<Refused> {
    setBusy(true);
    try {
      const now = await client.conceptAnalogyPolicyGet();
      return now && model in now.thresholds
        ? {
            refused: {
              text: `“${model}” already has thresholds. Edit that one instead.`,
            },
            field: "model",
          }
        : { refused: { text: changedElsewhereText(typed), stale: true } };
    } catch (e) {
      return {
        refused: {
          text: "Not saved: Hylla could not read the thresholds. Try again.",
          detail: detail(e),
        },
      };
    } finally {
      setBusy(false);
    }
  }

  function openForm(next: ThresholdDraft, model: string | undefined) {
    if (formTyped()) {
      // Opening another form would drop what is typed in this one.
      setStatus("Save or cancel the open form first. Its text is kept.");
      setFocusId(IDS.field("model"));
      return;
    }
    opener.current = model === undefined ? IDS.add : IDS.edit(model);
    // The last outcome is about an earlier action; left up, it reads as
    // this one's.
    setStatus("");
    setForm({ draft: next, opened: next, notes: {} });
    setEditing(model);
    setFormErrors({});
    setFocusId(IDS.field("model"));
  }

  function closeForm() {
    setForm(null);
    setFormErrors({});
    setFocusId(opener.current);
  }

  async function saveModel(): Promise<void> {
    if (!draft || busy) return;
    setStatus("");
    const id = readModelId(draft.model);
    const embed = readScore(LABELS.embed, draft.embed);
    const judge = readScore(LABELS.judge, draft.judge);
    const pairs = policy === null ? readBudget(draft.budget) : null;
    const errors: Partial<Record<Field, Refusal>> = {};
    if (typeof id !== "string") errors.model = { text: id.refused };
    if (typeof embed === "string") errors.embed = { text: embed };
    if (typeof judge === "string") errors.judge = { text: judge };
    if (typeof pairs === "string") errors.budget = { text: pairs };
    const first = (["model", "embed", "judge", "budget"] as const).find(
      (f) => errors[f],
    );
    if (
      first ||
      typeof id !== "string" ||
      typeof embed === "string" ||
      typeof judge === "string"
    ) {
      setFormErrors(errors);
      setFocusId(IDS.field(first ?? "model"));
      return;
    }
    const model = id;
    const was = editing;
    const taken =
      was !== model && policy !== null && model in policy.thresholds;
    const result = taken
      ? await stillTaken(model, formTyped())
      : await write((current) => {
          if (was !== undefined && !(current && was in current.thresholds)) {
            return {
              refused: {
                text: `“${was}” was deleted, so this edit was not saved.`,
              },
            };
          }
          if (current) return withModel(current, model, { embed, judge }, was);
          if (typeof pairs !== "number") {
            return {
              refused: { text: `${LABELS.budget} is required.` },
              field: "budget",
            };
          }
          return withModel({ thresholds: {}, budget: pairs }, model, {
            embed,
            judge,
          });
        }, formTyped());
    if ("refused" in result) {
      const at = result.field ?? "save";
      setFormErrors({ [at]: result.refused });
      setFocusId(result.field ? IDS.field(result.field) : IDS.save);
      return;
    }
    setForm(null);
    setFormErrors({});
    setStatus(`Saved thresholds for “${model}”.`);
    setFocusId(IDS.row(model));
  }

  async function removeModel(model: string): Promise<void> {
    if (busy) return;
    setStatus("");
    // A delete carries nothing typed, so its refusal promises nothing kept.
    const result = await write(
      (current) =>
        current && model in current.thresholds
          ? withoutModel(current, model)
          : { refused: { text: `“${model}” was already removed.` } },
      false,
      "delete",
    );
    if ("refused" in result) {
      setRowErrors((errors) => ({ ...errors, [model]: result.refused }));
      setFocusId(IDS.remove(model));
      return;
    }
    setRowErrors(({ [model]: _cleared, ...others }) => others);
    setStatus(`Removed “${model}”.`);
    setFocusId(IDS.status);
  }

  async function saveBudget(): Promise<void> {
    if (busy) return;
    setStatus("");
    const pairs = readBudget(budget);
    if (typeof pairs === "string") {
      setBudgetError({ text: pairs });
      setFocusId(IDS.budget);
      return;
    }
    const result = await write(
      (current) =>
        current
          ? { ...current, budget: pairs }
          : {
              refused: {
                text: "Not saved: the thresholds were cleared. Add a model first.",
              },
            },
      budgetTyped(),
    );
    if ("refused" in result) {
      setBudgetError(result.refused);
      setFocusId(IDS.budgetSave);
      return;
    }
    setBudget(String(result.budget));
    setBudgetNote("");
    setBudgetError(null);
    setStatus(`${LABELS.budget} saved: ${count(result.budget)}.`);
    setFocusId(IDS.budgetSave);
  }

  /** The props that tie a form field to its refusal. */
  function fieldProps(f: Field) {
    const id = IDS.field(f);
    const refused = formErrors[f] !== undefined;
    return {
      id,
      "aria-invalid": refused || undefined,
      "aria-describedby": refused ? `${id}-error ${id}-hint` : `${id}-hint`,
    };
  }

  function fieldError(f: Field) {
    const refusal = formErrors[f];
    return refusal
      ? { testId: `thresholds-error-${f}`, text: refusal.text }
      : null;
  }

  /**
   * The note beside a score field: said only while that field still holds
   * typed text, since an untyped one shows the stored value itself.
   */
  function scoreNote(f: Score) {
    const text =
      form && form.draft[f] !== form.opened[f] ? (form.notes[f] ?? "") : "";
    return { testId: `thresholds-stored-${f}`, text };
  }

  const focusRing =
    "outline-none focus-visible:ring-3 focus-visible:ring-ring/50";

  return (
    <div
      className="flex flex-col gap-3"
      data-testid="concept-thresholds-panel"
      data-setting-title="Concept link thresholds"
    >
      <div className="flex items-center justify-between gap-3">
        <h2 className="text-section">Concept link thresholds</h2>
        <Button
          id={IDS.add}
          variant="outline"
          size="sm"
          data-testid="thresholds-new"
          disabled={loaded.kind !== "ready"}
          onClick={() => openForm({ ...BLANK }, undefined)}
        >
          Add model
        </Button>
      </div>
      <p className="text-small text-muted-foreground">
        Lowest scores, 0 to 1, to link concepts
      </p>

      <p
        id={IDS.status}
        role="status"
        tabIndex={-1}
        data-testid="thresholds-status"
        className={`rounded-md text-small text-foreground empty:sr-only ${focusRing}`}
      >
        {status}
      </p>

      {reloadError ? (
        <RefusalText
          id={IDS.reloadError}
          testId="thresholds-reload-error"
          refusal={reloadError}
        />
      ) : null}

      {loaded.kind === "failed" ? (
        <Alert
          variant="destructive"
          data-tone="error"
          data-testid="thresholds-load-error"
        >
          <AlertTitle>Could not load the thresholds</AlertTitle>
          <AlertDescription>
            <p>Hylla could not read them. Open Settings again to retry.</p>
            <details className="text-muted-foreground">
              <summary className="cursor-pointer">What Hylla said</summary>
              <p className="break-words">{loaded.message}</p>
            </details>
          </AlertDescription>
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
              const refusal = rowErrors[model];
              const errorId = `${IDS.remove(model)}-error`;
              return (
                <li
                  key={model}
                  id={IDS.row(model)}
                  tabIndex={-1}
                  data-testid={`thresholds-row-${model}`}
                  className={`flex flex-col gap-2 rounded-2xl border border-border/60 bg-card/40 px-4 py-3 ${focusRing}`}
                >
                  <div className="flex items-center justify-between gap-3">
                    <div className="flex min-w-0 flex-col gap-0.5">
                      <span className="truncate text-body">{model}</span>
                      <span className="text-small text-muted-foreground">
                        {LABELS.embed} {t.embed} · {LABELS.judge} {t.judge}
                      </span>
                    </div>
                    <div className="flex shrink-0 items-center gap-2">
                      <Button
                        id={IDS.edit(model)}
                        variant="ghost"
                        size="xs"
                        aria-label={`Edit ${model}`}
                        onClick={() =>
                          openForm(
                            {
                              model,
                              embed: String(t.embed),
                              judge: String(t.judge),
                              budget: "",
                            },
                            model,
                          )
                        }
                      >
                        Edit
                      </Button>
                      <Button
                        id={IDS.remove(model)}
                        variant="outline"
                        size="xs"
                        aria-disabled={busy || undefined}
                        aria-label={`Delete ${model}`}
                        aria-describedby={refusal ? errorId : undefined}
                        onClick={() => void removeModel(model)}
                      >
                        Delete
                      </Button>
                    </div>
                  </div>
                  {refusal ? (
                    <RefusalText
                      id={errorId}
                      testId={`thresholds-row-error-${model}`}
                      refusal={refusal}
                      onReload={() => void reload()}
                    />
                  ) : null}
                </li>
              );
            })
          : null}
      </ul>

      {policy ? (
        <form
          className="flex flex-col gap-1.5"
          onSubmit={(e) => {
            e.preventDefault();
            void saveBudget();
          }}
        >
          <FormField
            label={LABELS.budget}
            id={IDS.budget}
            hint="Most pairs one run judges. More are cut, and the cut is reported"
            note={{
              testId: "thresholds-stored-budget",
              text: budgetTyped() ? budgetNote : "",
            }}
          >
            <div className="flex items-center gap-2">
              <Input
                id={IDS.budget}
                inputMode="numeric"
                className="min-w-0 flex-1"
                value={budget}
                aria-invalid={budgetError ? true : undefined}
                aria-describedby={
                  budgetError
                    ? `${IDS.budget}-error ${IDS.budget}-hint`
                    : `${IDS.budget}-hint`
                }
                onChange={(e) => setBudget(e.target.value)}
              />
              <Button
                id={IDS.budgetSave}
                type="submit"
                size="sm"
                variant="outline"
                aria-disabled={busy || undefined}
                data-testid="thresholds-budget-save"
              >
                Save budget
              </Button>
            </div>
            {/* Inside the field, so the refusal sits above the hint like
                every field's refusal does. */}
            {budgetError ? (
              <RefusalText
                id={`${IDS.budget}-error`}
                testId="thresholds-budget-error"
                refusal={budgetError}
                onReload={() => void reload()}
              />
            ) : null}
          </FormField>
        </form>
      ) : null}

      {draft ? (
        <form
          data-testid="thresholds-form"
          noValidate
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

          <div className="grid grid-cols-1 gap-4 sm:grid-cols-3">
            <FormField
              label={LABELS.model}
              id={IDS.field("model")}
              hint="The exact id the model is called by"
              error={fieldError("model")}
            >
              <Input
                {...fieldProps("model")}
                value={draft.model}
                spellCheck={false}
                onChange={(e) => typeInto("model", e.target.value)}
              />
            </FormField>
            <FormField
              label={LABELS.embed}
              id={IDS.field("embed")}
              hint="Pairs below it are not judged"
              error={fieldError("embed")}
              note={scoreNote("embed")}
            >
              <Input
                {...fieldProps("embed")}
                inputMode="decimal"
                value={draft.embed}
                onChange={(e) => typeInto("embed", e.target.value)}
              />
            </FormField>
            <FormField
              label={LABELS.judge}
              id={IDS.field("judge")}
              hint="Pairs below it are not linked"
              error={fieldError("judge")}
              note={scoreNote("judge")}
            >
              <Input
                {...fieldProps("judge")}
                inputMode="decimal"
                value={draft.judge}
                onChange={(e) => typeInto("judge", e.target.value)}
              />
            </FormField>
          </div>

          {policy === null ? (
            <FormField
              label={LABELS.budget}
              id={IDS.field("budget")}
              hint="Most pairs one run judges. Saved with this first model"
              error={fieldError("budget")}
            >
              <Input
                {...fieldProps("budget")}
                inputMode="numeric"
                value={draft.budget}
                onChange={(e) => typeInto("budget", e.target.value)}
              />
            </FormField>
          ) : null}

          <div className="flex flex-col items-end gap-2">
            <div className="flex justify-end gap-2">
              <Button
                type="button"
                variant="ghost"
                size="sm"
                onClick={closeForm}
              >
                Cancel
              </Button>
              <Button
                id={IDS.save}
                type="submit"
                size="sm"
                aria-disabled={busy || undefined}
                aria-describedby={
                  formErrors.save ? `${IDS.save}-error` : undefined
                }
                data-testid="thresholds-save"
              >
                {busy ? "Saving…" : "Save thresholds"}
              </Button>
            </div>
            {formErrors.save ? (
              <RefusalText
                id={`${IDS.save}-error`}
                testId="thresholds-error"
                refusal={formErrors.save}
                onReload={() => void reload()}
              />
            ) : null}
          </div>
        </form>
      ) : null}
    </div>
  );
}
