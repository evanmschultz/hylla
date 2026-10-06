/**
 * FE4c — prompt-templates settings section. Lists / edits / deletes the
 * `settings.db` prompt registry (SPEC §14.3) over the {@link HyllaClient} seam
 * (HTTP D2 in the browser, Tauri `invoke` in the desktop shell — one surface).
 *
 * FAIL-LOUD, NO GENERIC FALLBACK (HYLLA.md §1, DL-253): templates are keyed
 * strictly by PROFILE × node-TYPE × ACTION; there is NO "default" template and
 * this UI offers NO fallback affordance — an unregistered key is a hard miss the
 * enrichment/LLM path errors on, never a silently-substituted default, and one
 * profile never borrows another profile's body. The empty state says so out loud
 * so a user knows a missing key must be created, not inherited. Client-side
 * validation rejects an empty key BEFORE any write fires.
 *
 * THE PROFILE AXIS IS CARRIED BY EVERY MUTATION, not just displayed: the list
 * spans every group, so a key identified by only two of its three axes could
 * address a row in another profile — silently overwriting a row the user was
 * not looking at. The backend refuses a write naming no profile, and a write
 * into a profile that does not exist. Profile names are USER-NAMED with no
 * fixed vocabulary (HYLLA.md §1), so the field is free text and this UI offers
 * no vocabulary of its own: a profile is found again by typing its name,
 * exactly as it was declared.
 *
 * SOURCE BADGE (DL-10 M0 loud-shadow): the devserver/Tauri `/prompt` surface
 * returns the SETTINGS layer only, so every listed row is badged `Settings`.
 * Builtin-vs-Settings shadow resolution (badge `Builtin` + override indicator)
 * lands with M0 — noted inline so the badge's single-source meaning is honest.
 */

import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { codeFontStack } from "@/lib/fonts";
import type { PromptTemplate } from "@/lib/hylla";
import { createHyllaClient, HyllaClientError } from "@/lib/hylla";
import { defaultKeymap, history, historyKeymap } from "@codemirror/commands";
import { Compartment, EditorState } from "@codemirror/state";
import { EditorView, keymap, lineNumbers, placeholder } from "@codemirror/view";
import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { SectionHeader } from "../components/SectionHeader";

/**
 * The shipped component the Profile field is prefilled with.
 *
 * WHY IT IS RESTATED HERE. The profile is a required, visible field the user
 * can see and change (DL-383 item 3), so the form needs a value before it has
 * any row to read one from, and no wire surface names one. It is only a
 * starting value: the backend refuses a write naming no profile, and a blank
 * field is refused here before any write.
 *
 * A literal, so it can drift from what ships. `settings-prompts.spec.ts` (`the
 * prefilled profile is a component the backend holds`) asserts the live
 * backend holds prompts under this name, so a rename of the shipped component
 * turns red there. A drifted name reaching a user fails loud, not silently: a
 * save into a component that does not exist is refused naming it.
 */
const DEFAULT_GROUP = "default";

/**
 * Surrounding Unicode `White_Space` — the set Rust's `str::trim` removes, which
 * `String.prototype.trim` is NOT.
 *
 * ECMAScript trims its own `WhiteSpace` ∪ `LineTerminator` productions; Rust
 * keys on the Unicode `White_Space` property. The two differ at exactly two
 * scalars, and each one reopens the hole {@link profileIdentity} exists to
 * close: U+0085 is `White_Space` but not ECMAScript whitespace, so `trim()`
 * keeps a character the backend strips and the collision guard misses a real
 * row; U+FEFF is the reverse, so `trim()` merges two profiles the backend keeps
 * apart. `\p{White_Space}` IS the property, so this cannot drift from the rule
 * it restates the way an enumerated character class would.
 *
 * NOT PROVEN, and stated rather than papered over: nothing compares the two
 * runtimes' Unicode versions, so the agreement rests on both naming the same
 * property rather than on a check. `settings-prompts.spec.ts` pins the cases
 * that actually reach a user against the live backend — NFC composition, which
 * macOS produces on every keystroke, and an ASCII-space-only name.
 */
const SURROUNDING_WHITE_SPACE = /^\p{White_Space}+|\p{White_Space}+$/gu;

/**
 * The profile identity the BACKEND keys on: NFC, then surrounding `White_Space`
 * removed — `ProfileName::parse`, `crates/hylla-settings/src/profile_name.rs`,
 * in that order.
 *
 * WHY THE FE HAS TO AGREE ON IT. The collision guard in `save` is the only
 * thing standing between a user and a silent overwrite, and it can only guard
 * what it can compare. macOS hands text back decomposed, so a profile typed
 * `café` reaches this form in a different encoding from the composed row the
 * backend stored; a raw string comparison then reads "no such row", the guard
 * stays quiet, and the upsert lands on the existing row's key and replaces its
 * body. Two rows to the UI, one row to the backend.
 *
 * It restates the NORMALISATION only, never the refusal: which names are too
 * invisible to key a profile is the backend's ruling. That refusal is NOT
 * mirrored here — `settings-prompts.spec.ts` drives a name the backend refuses
 * through the live form and asserts the typed 400 lands in the form alert,
 * which is the only claim this side can make.
 */
export function profileIdentity(raw: string): string {
  return raw.normalize("NFC").replace(SURROUNDING_WHITE_SPACE, "");
}

/** The mutable draft — key parts + body; `key` half is immutable once editing. */
interface Draft {
  prompt_group: string;
  node_type: string;
  action: string;
  template: string;
}

const BLANK: Draft = {
  prompt_group: DEFAULT_GROUP,
  node_type: "",
  action: "",
  template: "",
};

/**
 * Pure fail-loud validator — FIRST human-facing error or `null`. Mirrors the
 * backend's NOT-NULL key guard across ALL THREE axes so an invalid draft is
 * rejected client-side before any request, never round-tripped.
 * An empty template body is allowed (a registered-but-blank template is a valid
 * explicit choice — distinct from an UNREGISTERED key, which stays a hard miss).
 */
function validate(d: Draft): string | null {
  if (!profileIdentity(d.prompt_group)) return "Profile is required.";
  if (!d.node_type.trim()) return "Node type is required.";
  if (!d.action.trim()) return "Action is required.";
  return null;
}

/** Collision-proof structural identity for the compound registry key. */
function identityOf(
  prompt_group: string,
  node_type: string,
  action: string,
): string {
  return JSON.stringify([prompt_group, node_type, action]);
}

/** Selector-safe, deterministic projection of the structural registry key. */
function testIdOf(
  prompt_group: string,
  node_type: string,
  action: string,
): string {
  return encodeURIComponent(identityOf(prompt_group, node_type, action));
}

export function PromptTemplatesSection() {
  // Transport-stable for the window's life (Tauri invoke vs devserver HTTP).
  const client = useMemo(() => createHyllaClient(), []);
  const [templates, setTemplates] = useState<PromptTemplate[] | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [draft, setDraft] = useState<Draft | null>(null);
  const [isNew, setIsNew] = useState(false);
  const [newDraftLifetime, setNewDraftLifetime] = useState(0);
  const [formError, setFormError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  async function reload(): Promise<void> {
    try {
      setTemplates(await client.promptList());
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
        const rows = await client.promptList();
        if (!cancelled) {
          setTemplates(rows);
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

  /** Opens a blank create form. Shared so the empty state offers the SAME
   *  action as the header button rather than a second path to maintain. */
  function startNewDraft(): void {
    setNewDraftLifetime((lifetime) => lifetime + 1);
    setDraft({ ...BLANK });
    setIsNew(true);
    setFormError(null);
  }

  function set<K extends keyof Draft>(key: K, value: Draft[K]): void {
    setDraft((d) => (d ? { ...d, [key]: value } : d));
  }

  async function save(): Promise<void> {
    if (!draft) return;
    const err = validate(draft);
    if (err) {
      // Fail-loud: set the inline alert and RETURN before any request fires.
      setFormError(err);
      return;
    }
    // Collision guard: a NEW draft whose full three-axis key already exists would
    // silently clobber the stored row (backend upserts by key). Refuse loudly and
    // steer the user to Edit — no accidental overwrite of a registered template.
    // The profile axis compares on the BACKEND's identity, never on raw bytes:
    // two spellings that normalize together are ONE row there, so a raw compare
    // would wave the clobber through (see `profileIdentity`).
    const grp = profileIdentity(draft.prompt_group);
    if (isNew) {
      const nt = draft.node_type.trim();
      const act = draft.action.trim();
      if (
        templates?.some(
          (t) =>
            profileIdentity(t.prompt_group) === grp &&
            t.node_type === nt &&
            t.action === act,
        )
      ) {
        setFormError(
          `Template “${grp} × ${nt} × ${act}” already exists — edit it instead.`,
        );
        return;
      }
    }
    setBusy(true);
    try {
      await client.promptUpsert(
        grp,
        draft.node_type.trim(),
        draft.action.trim(),
        draft.template,
      );
      setDraft(null);
      setFormError(null);
      await reload();
    } catch (e) {
      setFormError(e instanceof HyllaClientError ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  }

  async function remove(
    prompt_group: string,
    node_type: string,
    action: string,
  ): Promise<void> {
    setBusy(true);
    try {
      await client.promptDelete(prompt_group, node_type, action);
      await reload();
    } catch (e) {
      setLoadError(e instanceof HyllaClientError ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className="flex flex-col gap-6" data-testid="prompts-section">
      <div className="flex items-start justify-between gap-4">
        <SectionHeader
          title="Prompt templates"
          description="One template per profile × node type × action. Nothing falls back — a key you have not registered fails loud."
        />
        <Button
          variant="outline"
          size="sm"
          data-testid="prompt-new"
          onClick={startNewDraft}
        >
          New template
        </Button>
      </div>

      {loadError ? (
        <Alert
          variant="destructive"
          data-tone="error"
          data-testid="prompt-load-error"
        >
          <AlertTitle>Could not load prompt templates</AlertTitle>
          <AlertDescription>{loadError}</AlertDescription>
        </Alert>
      ) : null}

      <ul className="flex flex-col gap-2" data-testid="prompt-list">
        {templates === null && !loadError ? (
          <li className="text-sm text-muted-foreground">Loading…</li>
        ) : null}
        {templates?.length === 0 ? (
          // Explicit fail-loud empty state — NO fallback affordance: an absent
          // key is a hard miss the LLM path errors on, never defaulted. RULE
          // ZERO: the three axes are three lines, detail behind a disclosure.
          <li>
            <Alert data-testid="prompt-empty" className="border-border/60">
              <AlertTitle>No templates yet</AlertTitle>
              <AlertDescription>
                <p>Hylla finds a template by three things:</p>
                {/* `list-disc` is explicit because preflight resets every list
                    to no marker: three unmarked lines read as loose sentences,
                    and the marker is the scanning aid (RULE ZERO). */}
                <ul className="my-2 list-disc pl-5">
                  <li>Profile — the set you pick at ingest.</li>
                  <li>Node type — what the node is.</li>
                  <li>Action — what you want done.</li>
                </ul>
                <p className="font-medium text-foreground">
                  Miss any one and the run stops.
                </p>
                {/* The next action belongs IN the empty state: the header
                    button is across the page and reads as chrome. */}
                <Button
                  variant="outline"
                  size="sm"
                  className="mt-3"
                  data-testid="prompt-empty-new"
                  onClick={startNewDraft}
                >
                  New template
                </Button>
                <details className="mt-3">
                  {/* Focus ring stated, so the disclosure focuses like every
                      other control here instead of the UA's full-width outline. */}
                  {/* `w-fit`: a block summary draws its focus ring across the
                      whole card, which reads as a stray input field. */}
                  <summary className="w-fit cursor-pointer rounded-sm focus-visible:outline-hidden focus-visible:ring-4 focus-visible:ring-ring/30">
                    Why it stops instead of guessing
                  </summary>
                  <p className="mt-1">
                    Nothing falls back. A profile never borrows another
                    profile&rsquo;s wording, so a summary can never be written
                    from a prompt you did not choose.
                  </p>
                </details>
              </AlertDescription>
            </Alert>
          </li>
        ) : null}
        {templates?.map((t) => {
          const identity = identityOf(t.prompt_group, t.node_type, t.action);
          const testId = testIdOf(t.prompt_group, t.node_type, t.action);
          return (
            <li
              key={identity}
              data-testid={`prompt-row-${testId}`}
              className="flex flex-wrap items-center justify-between gap-x-3 gap-y-2 rounded-2xl border border-border/60 bg-card/40 px-4 py-3"
            >
              {/* As in SettingRow: the actions move below the key once the key
                  has no room beside them, and a key longer than the row breaks
                  rather than running under them. */}
              <div className="flex min-w-0 flex-[1_1_9rem] flex-col gap-1">
                <span className="text-sm font-medium [overflow-wrap:anywhere]">
                  {/* The profile leads: it is the axis that decides WHICH row a
                      save lands on, so it is never inferable from the rest. */}
                  <span data-testid={`prompt-group-${testId}`}>
                    {t.prompt_group}
                  </span>{" "}
                  <span className="text-muted-foreground">×</span> {t.node_type}{" "}
                  <span className="text-muted-foreground">×</span> {t.action}
                </span>
                <span className="truncate text-xs text-muted-foreground">
                  {t.template.split("\n")[0] || "(empty template)"}
                </span>
              </div>
              <div className="flex shrink-0 items-center gap-2">
                {/* DL-10 M0: /prompt surfaces the settings layer only → always Settings. */}
                <Badge
                  variant="secondary"
                  data-testid={`prompt-source-${testId}`}
                  title="Stored in settings.db; Builtin-shadow resolution lands with M0."
                >
                  Settings
                </Badge>
                <Button
                  variant="ghost"
                  size="xs"
                  data-testid={`prompt-edit-${testId}`}
                  onClick={() => {
                    setDraft({
                      prompt_group: t.prompt_group,
                      node_type: t.node_type,
                      action: t.action,
                      template: t.template,
                    });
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
                  data-testid={`prompt-delete-${testId}`}
                  onClick={() =>
                    void remove(t.prompt_group, t.node_type, t.action)
                  }
                >
                  Delete
                </Button>
              </div>
            </li>
          );
        })}
      </ul>

      {draft ? (
        <form
          data-testid="prompt-form"
          className="flex flex-col gap-4 rounded-2xl border border-border/60 bg-card/40 p-4"
          onSubmit={(e) => {
            e.preventDefault();
            void save();
          }}
        >
          <h2 className="text-sm font-semibold">
            {isNew
              ? "New template"
              : `Edit “${draft.prompt_group} × ${draft.node_type} × ${draft.action}”`}
          </h2>

          {formError ? (
            <Alert
              variant="destructive"
              data-tone="error"
              data-testid="prompt-error"
            >
              {/* A short headline before the detail: a backend refusal arrives
                  as one long sentence, and RULE ZERO wants the first line
                  actionable without reading the paragraph. */}
              <AlertTitle>Could not save this template</AlertTitle>
              <AlertDescription>{formError}</AlertDescription>
            </Alert>
          ) : null}

          <div className="flex flex-col gap-1.5">
            <Label htmlFor="prompt-group" className="text-xs">
              Profile
            </Label>
            <Input
              id="prompt-group"
              data-testid="prompt-field-prompt_group"
              value={draft.prompt_group}
              // Key axis — immutable on edit, exactly like the other two.
              disabled={!isNew}
              // Free text: a profile is user-named with no fixed vocabulary
              // (HYLLA.md §1), so nothing here constrains it to a known set.
              onChange={(e) => set("prompt_group", e.target.value)}
            />
            <p className="text-xs text-muted-foreground">
              The set you pick at ingest. Name your own.
            </p>
          </div>

          <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
            <div className="flex flex-col gap-1.5">
              <Label htmlFor="prompt-node-type" className="text-xs">
                Node type
              </Label>
              <Input
                id="prompt-node-type"
                data-testid="prompt-field-node_type"
                value={draft.node_type}
                // Composite key half — immutable on edit (upsert-on-key).
                disabled={!isNew}
                onChange={(e) => set("node_type", e.target.value)}
              />
            </div>
            <div className="flex flex-col gap-1.5">
              <Label htmlFor="prompt-action" className="text-xs">
                Action
              </Label>
              <Input
                id="prompt-action"
                data-testid="prompt-field-action"
                value={draft.action}
                disabled={!isNew}
                onChange={(e) => set("action", e.target.value)}
              />
            </div>
          </div>

          <div className="flex flex-col gap-1.5">
            {/* CM6's editable region is a generated-id contenteditable, so `htmlFor`
                can't target it; instead the label carries an id and the editor wires
                it via `aria-labelledby` on `.cm-content` (accessible name, not orphan). */}
            <Label id="prompt-template-label" className="text-xs">
              Template
            </Label>
            {/* Identity changes destroy CM history so undo cannot cross templates.
                A new draft's lifetime stays fixed while its editable key fields change. */}
            <TemplateEditor
              key={
                isNew
                  ? `new:${newDraftLifetime}`
                  : `existing:${identityOf(
                      draft.prompt_group,
                      draft.node_type,
                      draft.action,
                    )}`
              }
              labelId="prompt-template-label"
              value={draft.template}
              onChange={(v) => set("template", v)}
            />
          </div>

          <div className="flex justify-end gap-2">
            <Button
              type="button"
              variant="ghost"
              size="sm"
              data-testid="prompt-cancel"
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
              data-testid="prompt-save"
            >
              {busy ? "Saving…" : "Save"}
            </Button>
          </div>
        </form>
      ) : null}
    </div>
  );
}

/**
 * Minimal CodeMirror 6 editor for a template body — reuses the already-bundled
 * `@codemirror/*` stack (state/view/commands) rather than a new dep. Byte-exact:
 * the doc IS the value, so whitespace/fences/newlines round-trip verbatim
 * (acceptance-1 edit round-trip).
 *
 * REACT-19 STRICT MODE: the view is created in an effect and DESTROYED in cleanup
 * (double-mount safe). External `value` changes reconcile through a SEPARATE
 * effect that dispatches ONLY when the incoming value differs from the live doc —
 * guarding against a feedback loop (our own `onChange` would otherwise re-set it).
 */
function TemplateEditor({
  value,
  onChange,
  labelId,
}: {
  value: string;
  onChange: (v: string) => void;
  /** Id of the visible `<Label>`; wired to `.cm-content` as `aria-labelledby`. */
  labelId: string;
}) {
  const host = useRef<HTMLDivElement | null>(null);
  const view = useRef<EditorView | null>(null);
  const labelCompartment = useRef(new Compartment());
  const committedValueRef = useRef(value);
  const committedLabelIdRef = useRef(labelId);
  // Keep the latest `onChange` reachable from the (once-built) update listener
  // without rebuilding the view. Synchronizing after commit prevents an
  // abandoned concurrent render from leaking its callback into the live view.
  const onChangeRef = useRef(onChange);
  useLayoutEffect(() => {
    onChangeRef.current = onChange;
    committedValueRef.current = value;
    committedLabelIdRef.current = labelId;
  }, [labelId, onChange, value]);

  useEffect(() => {
    if (!host.current) return;
    const v = new EditorView({
      parent: host.current,
      state: EditorState.create({
        doc: committedValueRef.current,
        extensions: [
          lineNumbers(),
          history(),
          keymap.of([...defaultKeymap, ...historyKeymap]),
          // Accessible name for the contenteditable (label can't `htmlFor` it).
          labelCompartment.current.of(
            EditorView.contentAttributes.of({
              "aria-labelledby": committedLabelIdRef.current,
            }),
          ),
          EditorView.lineWrapping,
          placeholder(
            "Template body — resolved verbatim per profile × node type × action…",
          ),
          EditorView.updateListener.of((u) => {
            if (u.docChanged) onChangeRef.current(u.state.doc.toString());
          }),
          EditorView.theme({
            "&": { fontSize: "0.78125rem", borderRadius: "var(--radius-2xl)" },
            ".cm-content": {
              fontFamily: codeFontStack(),
              minHeight: "8rem",
            },
            "&.cm-focused": { outline: "none" },
          }),
        ],
      }),
    });
    view.current = v;
    return () => {
      v.destroy();
      view.current = null;
    };
    // Build ONCE per mount (empty deps intentional — `value` is NOT a dep): the
    // effect below reconciles external `value` into the doc, so a parent
    // re-render never rebuilds (and refocuses) the editor mid-edit.
  }, []);

  // Keep accessible-name authority current without rebuilding the editor view.
  useEffect(() => {
    const v = view.current;
    if (!v) return;
    v.dispatch({
      effects: labelCompartment.current.reconfigure(
        EditorView.contentAttributes.of({ "aria-labelledby": labelId }),
      ),
    });
  }, [labelId]);

  // Reconcile external value → doc, dispatch-only-on-diff (see docstring).
  useEffect(() => {
    const v = view.current;
    if (!v) return;
    const current = v.state.doc.toString();
    if (current !== value) {
      v.dispatch({ changes: { from: 0, to: current.length, insert: value } });
    }
  }, [value]);

  return (
    <div
      ref={host}
      data-testid="prompt-field-template"
      className="overflow-hidden rounded-xl border border-border/60 bg-background"
    />
  );
}
