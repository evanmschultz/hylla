/**
 * FE4c — prompt-templates settings section. Lists / edits / deletes the
 * `settings.db` prompt registry (SPEC §14.3) over the {@link HyllaClient} seam
 * (HTTP D2 in the browser, Tauri `invoke` in the desktop shell — one surface).
 *
 * FAIL-LOUD, NO GENERIC FALLBACK (HYLLA.md §1): templates are keyed strictly by
 * node-TYPE × ACTION; there is NO "default" template and this UI offers NO
 * fallback affordance — an unregistered key is a hard miss the enrichment/LLM
 * path errors on, never a silently-substituted default. The empty state says so
 * out loud (acceptance-2) so a user knows a missing key must be created, not
 * inherited. Client-side validation rejects an empty key BEFORE any write fires.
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
import type { PromptTemplate } from "@/lib/hylla";
import { createHyllaClient, HyllaClientError } from "@/lib/hylla";
import { defaultKeymap, history, historyKeymap } from "@codemirror/commands";
import { Compartment, EditorState } from "@codemirror/state";
import { EditorView, keymap, lineNumbers, placeholder } from "@codemirror/view";
import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { SectionHeader } from "../components/SectionHeader";

/** The mutable draft — key parts + body; `key` half is immutable once editing. */
interface Draft {
  node_type: string;
  action: string;
  template: string;
}

const BLANK: Draft = { node_type: "", action: "", template: "" };

/**
 * Pure fail-loud validator — FIRST human-facing error or `null`. Mirrors the
 * backend `(node_type, action)` NOT-NULL key guard so an invalid draft is
 * rejected client-side before any request (acceptance-2), never round-tripped.
 * An empty template body is allowed (a registered-but-blank template is a valid
 * explicit choice — distinct from an UNREGISTERED key, which stays a hard miss).
 */
function validate(d: Draft): string | null {
  if (!d.node_type.trim()) return "Node type is required.";
  if (!d.action.trim()) return "Action is required.";
  return null;
}

/** Collision-proof structural identity for the compound registry key. */
function identityOf(node_type: string, action: string): string {
  return JSON.stringify([node_type, action]);
}

/** Selector-safe, deterministic projection of the structural registry key. */
function testIdOf(node_type: string, action: string): string {
  return encodeURIComponent(identityOf(node_type, action));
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
    // Collision guard: a NEW draft whose (node_type, action) already exists would
    // silently clobber the stored row (backend upserts by key). Refuse loudly and
    // steer the user to Edit — no accidental overwrite of a registered template.
    if (isNew) {
      const nt = draft.node_type.trim();
      const act = draft.action.trim();
      if (templates?.some((t) => t.node_type === nt && t.action === act)) {
        setFormError(
          `Template “${nt} × ${act}” already exists — edit it instead.`,
        );
        return;
      }
    }
    setBusy(true);
    try {
      await client.promptUpsert(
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

  async function remove(node_type: string, action: string): Promise<void> {
    setBusy(true);
    try {
      await client.promptDelete(node_type, action);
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
          description="Per node-TYPE × ACTION templates for enrichment/summary (SPEC §14.3). There is NO generic fallback — a missing key fails loud; register one explicitly."
        />
        <Button
          variant="outline"
          size="sm"
          data-testid="prompt-new"
          onClick={() => {
            setNewDraftLifetime((lifetime) => lifetime + 1);
            setDraft({ ...BLANK });
            setIsNew(true);
            setFormError(null);
          }}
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
          // Explicit fail-loud empty state — NO fallback affordance (acceptance-2):
          // an absent key is a hard miss the LLM path errors on, never defaulted.
          <li>
            <Alert data-testid="prompt-empty" className="border-border/60">
              <AlertTitle>No templates registered</AlertTitle>
              <AlertDescription>
                Enrichment resolves prompts strictly by node type × action with
                no generic fallback — an unregistered key fails loud at run
                time. Add one to enable it.
              </AlertDescription>
            </Alert>
          </li>
        ) : null}
        {templates?.map((t) => {
          const identity = identityOf(t.node_type, t.action);
          const testId = testIdOf(t.node_type, t.action);
          return (
            <li
              key={identity}
              data-testid={`prompt-row-${testId}`}
              className="flex items-center justify-between gap-3 rounded-2xl border border-border/60 bg-card/40 px-4 py-3"
            >
              <div className="flex min-w-0 flex-col gap-1">
                <span className="text-sm font-medium">
                  {t.node_type} <span className="text-muted-foreground">×</span>{" "}
                  {t.action}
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
                  variant="destructive"
                  size="xs"
                  disabled={busy}
                  data-testid={`prompt-delete-${testId}`}
                  onClick={() => void remove(t.node_type, t.action)}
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
              : `Edit “${draft.node_type} × ${draft.action}”`}
          </h2>

          {formError ? (
            <Alert
              variant="destructive"
              data-tone="error"
              data-testid="prompt-error"
            >
              <AlertDescription>{formError}</AlertDescription>
            </Alert>
          ) : null}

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
                  : `existing:${identityOf(draft.node_type, draft.action)}`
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
 * Minimal CodeMirror 6 editor for a template body — reuses terax's already-bundled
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
            "Template body — resolved verbatim per node type × action…",
          ),
          EditorView.updateListener.of((u) => {
            if (u.docChanged) onChangeRef.current(u.state.doc.toString());
          }),
          EditorView.theme({
            "&": { fontSize: "12.5px", borderRadius: "0.75rem" },
            ".cm-content": {
              fontFamily: "var(--font-mono, monospace)",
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
