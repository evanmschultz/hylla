import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { Textarea } from "@/components/ui/textarea";
import { cn } from "@/lib/utils";
import { AGENT_ICONS } from "@/modules/ai/components/AgentSwitcher";
import {
  type Agent,
  type AgentIconId,
  BUILTIN_AGENTS,
} from "@/modules/ai/lib/agents";
import {
  isValidHandle,
  normalizeHandle,
  type Snippet,
} from "@/modules/ai/lib/snippets";
import {
  newAgentId,
  useAgentsStore,
  type WriteRefusal,
} from "@/modules/ai/store/agentsStore";
import {
  newSnippetId,
  useSnippetsStore,
} from "@/modules/ai/store/snippetsStore";
import { usePreferencesStore } from "@/modules/settings/preferences";
import { setCustomInstructions } from "@/modules/settings/store";
import {
  Add01Icon,
  CheckmarkCircle02Icon,
  Delete02Icon,
  Edit02Icon,
  SparklesIcon,
} from "@hugeicons/core-free-icons";
import { HugeiconsIcon } from "@hugeicons/react";
import { useEffect, useId, useRef, useState } from "react";
import { SectionHeader } from "../components/SectionHeader";

const ICON_OPTIONS: AgentIconId[] = [
  "coder",
  "architect",
  "reviewer",
  "security",
  "designer",
  "spark",
];

/** What a screen reader calls each icon choice. */
const ICON_NAMES: Record<AgentIconId, string> = {
  coder: "Coder",
  architect: "Architect",
  reviewer: "Reviewer",
  security: "Security",
  designer: "Designer",
  spark: "Spark",
};

export function AgentsSection() {
  const customInstructions = usePreferencesStore((s) => s.customInstructions);
  const customAgents = useAgentsStore((s) => s.customAgents);
  const activeAgentId = useAgentsStore((s) => s.activeId);
  const setActiveAgentId = useAgentsStore((s) => s.setActiveId);
  const upsertAgent = useAgentsStore((s) => s.upsert);
  const removeAgent = useAgentsStore((s) => s.remove);
  const hydrateAgents = useAgentsStore((s) => s.hydrate);
  const agentsLoaded = useAgentsStore((s) => s.hydrated);
  const agentsError = useAgentsStore((s) => s.error);
  const agentsSaveError = useAgentsStore((s) => s.saveError);

  const snippets = useSnippetsStore((s) => s.snippets);
  const upsertSnippet = useSnippetsStore((s) => s.upsert);
  const removeSnippet = useSnippetsStore((s) => s.remove);
  const hydrateSnippets = useSnippetsStore((s) => s.hydrate);
  const snippetsLoaded = useSnippetsStore((s) => s.hydrated);
  const snippetsError = useSnippetsStore((s) => s.error);
  const snippetsSaveError = useSnippetsStore((s) => s.saveError);

  useEffect(() => {
    void hydrateAgents();
    void hydrateSnippets();
  }, [hydrateAgents, hydrateSnippets]);

  const [editingAgent, setEditingAgent] = useState<Agent | null>(null);
  const [editingSnippet, setEditingSnippet] = useState<Snippet | null>(null);

  return (
    <div className="flex flex-col gap-7">
      <SectionHeader
        title="Agents"
        description="Personas and snippets for the AI."
      />

      <CustomInstructionsBlock value={customInstructions} />

      <section className="flex flex-col gap-2">
        <div className="flex items-center justify-between">
          <Label>Agents</Label>
          <Button
            size="sm"
            variant="outline"
            className="h-7 gap-1.5 px-2 text-label"
            disabled={!agentsLoaded}
            onClick={() =>
              setEditingAgent({
                id: newAgentId(),
                name: "New agent",
                description: "",
                instructions: "",
                icon: "spark",
                builtIn: false,
              })
            }
          >
            <HugeiconsIcon icon={Add01Icon} size={12} strokeWidth={1.75} />
            New agent
          </Button>
        </div>
        {agentsError ? (
          <LoadError
            what="agents"
            reason={agentsError}
            testId="agents-load-error"
            onRetry={() => void hydrateAgents()}
          />
        ) : null}
        {agentsSaveError ? (
          <SaveError reason={agentsSaveError} testId="agents-save-error" />
        ) : null}
        <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
          {[...BUILTIN_AGENTS, ...customAgents].map((a) => (
            <AgentCard
              key={a.id}
              agent={a}
              disabled={!agentsLoaded}
              active={a.id === activeAgentId}
              onActivate={() => setActiveAgentId(a.id)}
              onEdit={a.builtIn ? null : () => setEditingAgent(a)}
              onDelete={a.builtIn ? null : () => removeAgent(a.id)}
            />
          ))}
        </div>
      </section>

      <section className="flex flex-col gap-2">
        <div className="flex items-center justify-between">
          <div className="flex flex-col">
            <Label>Snippets</Label>
            <span className="text-small text-muted-foreground">
              Reusable instructions you can drop into any prompt with{" "}
              <code className="rounded-sm bg-muted/50 px-1 font-mono">
                #handle
              </code>
              .
            </span>
          </div>
          <Button
            size="sm"
            variant="outline"
            className="h-7 gap-1.5 px-2 text-label"
            disabled={!snippetsLoaded}
            onClick={() =>
              setEditingSnippet({
                id: newSnippetId(),
                handle: "",
                name: "",
                description: "",
                content: "",
              })
            }
          >
            <HugeiconsIcon icon={Add01Icon} size={12} strokeWidth={1.75} />
            New snippet
          </Button>
        </div>

        {snippetsError ? (
          <LoadError
            what="snippets"
            reason={snippetsError}
            testId="snippets-load-error"
            onRetry={() => void hydrateSnippets()}
          />
        ) : null}
        {snippetsSaveError ? (
          <SaveError reason={snippetsSaveError} testId="snippets-save-error" />
        ) : null}

        {/* An unloaded list is not an empty one: say "none yet" only once
            the stored list is in. */}
        {snippets.length === 0 ? (
          snippetsLoaded ? (
            <div
              data-testid="snippets-empty"
              className="rounded-lg border border-dashed border-border/60 bg-card/30 px-4 py-6 text-center text-small text-muted-foreground"
            >
              No snippets yet. Create one and insert it with{" "}
              <code className="font-mono">#handle</code> in the AI input.
            </div>
          ) : null
        ) : (
          <ul className="flex flex-col gap-1.5">
            {snippets.map((s) => (
              <li
                key={s.id}
                className="flex items-center gap-2 rounded-lg border border-border/60 bg-card/60 px-3 py-2"
              >
                <code className="rounded-sm bg-muted/50 px-1.5 py-0.5 font-mono text-small text-muted-foreground">
                  #{s.handle}
                </code>
                <div className="flex min-w-0 flex-1 flex-col">
                  <span className="truncate text-body">{s.name}</span>
                  {s.description ? (
                    <span className="truncate text-small text-muted-foreground">
                      {s.description}
                    </span>
                  ) : null}
                </div>
                <Button
                  size="icon"
                  variant="ghost"
                  className="size-7"
                  disabled={!snippetsLoaded}
                  onClick={() => setEditingSnippet(s)}
                  title="Edit"
                  aria-label={`Edit snippet ${s.name}`}
                >
                  <HugeiconsIcon
                    icon={Edit02Icon}
                    size={12}
                    strokeWidth={1.75}
                  />
                </Button>
                <Button
                  size="icon"
                  variant="ghost"
                  className="size-7 text-muted-foreground hover:text-destructive"
                  disabled={!snippetsLoaded}
                  onClick={() => removeSnippet(s.id)}
                  title="Delete"
                  aria-label={`Delete snippet ${s.name}`}
                >
                  <HugeiconsIcon
                    icon={Delete02Icon}
                    size={12}
                    strokeWidth={1.75}
                  />
                </Button>
              </li>
            ))}
          </ul>
        )}
      </section>

      <AgentEditorDialog
        agent={editingAgent}
        existing={customAgents}
        onClose={() => setEditingAgent(null)}
        onSave={async (a) => {
          // A refused or failed save keeps the dialog open, so the typed
          // text stays.
          const refusal = await upsertAgent(a);
          if (refusal === undefined) setEditingAgent(null);
          return refusal;
        }}
      />
      <SnippetEditorDialog
        snippet={editingSnippet}
        existing={snippets}
        onClose={() => setEditingSnippet(null)}
        onSave={async (s) => {
          const refusal = await upsertSnippet(s);
          if (refusal === undefined) setEditingSnippet(null);
          return refusal;
        }}
      />
    </div>
  );
}

/**
 * A save the desktop did not keep. The list on screen is back to what is
 * stored, so the person must know their change is gone.
 */
function SaveError({ reason, testId }: { reason: string; testId: string }) {
  return (
    <Alert variant="destructive" data-tone="error" data-testid={testId}>
      <AlertTitle>Not saved</AlertTitle>
      <AlertDescription>
        <span className="text-small opacity-90">{reason}</span>
      </AlertDescription>
    </Alert>
  );
}

/**
 * Runs a dialog's save and keeps why it failed. The dialog shows the reason
 * itself: an alert behind a modal dialog is hidden from the person.
 */
function useDialogSave<T>(
  item: T | null,
  onSave: (value: T) => Promise<WriteRefusal>,
) {
  const [error, setError] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  // A newly opened item starts clean: an old failure is not about it.
  const [shownFor, setShownFor] = useState(item);
  if (shownFor !== item) {
    setShownFor(item);
    setError(null);
    setSaving(false);
  }
  const save = async (value: T) => {
    setSaving(true);
    const refusal = await onSave(value);
    setSaving(false);
    setError(refusal ?? null);
  };
  return { error, saving, save };
}

/**
 * A list that did not load. Its edits stay off until it does: the list is
 * stored whole, and a save built from nothing would replace it.
 */
function LoadError({
  what,
  reason,
  testId,
  onRetry,
}: {
  what: "agents" | "snippets";
  reason: string;
  testId: string;
  onRetry: () => void;
}) {
  return (
    <Alert variant="destructive" data-tone="error" data-testid={testId}>
      <AlertTitle>Could not load your {what}</AlertTitle>
      <AlertDescription className="flex flex-col items-start gap-2">
        <span>Editing is off until they load.</span>
        <span className="text-small opacity-90">{reason}</span>
        <Button
          variant="outline"
          size="sm"
          data-testid={`${testId}-retry`}
          onClick={onRetry}
        >
          Try again
        </Button>
      </AlertDescription>
    </Alert>
  );
}

function AgentCard({
  agent,
  active,
  disabled,
  onActivate,
  onEdit,
  onDelete,
}: {
  agent: Agent;
  active: boolean;
  disabled: boolean;
  onActivate: () => void;
  onEdit: (() => void) | null;
  onDelete: (() => void) | null;
}) {
  const Icon = AGENT_ICONS[agent.icon] ?? SparklesIcon;
  return (
    <div
      className={cn(
        "group relative flex flex-col gap-1.5 rounded-lg border bg-card/60 px-3 py-2.5 transition-colors",
        active
          ? "border-foreground/30 ring-1 ring-foreground/10"
          : "border-border/60 hover:border-border",
      )}
    >
      <div className="flex items-start gap-2">
        <div className="flex size-7 shrink-0 items-center justify-center rounded-md bg-muted/40">
          <HugeiconsIcon icon={Icon} size={14} strokeWidth={1.5} />
        </div>
        <div className="flex min-w-0 flex-1 flex-col">
          <span className="flex items-center gap-1.5 text-body">
            {agent.name}
            {agent.builtIn ? (
              <span className="rounded-sm bg-muted/50 px-1 py-0.5 text-small tracking-wide text-muted-foreground uppercase">
                Built-in
              </span>
            ) : null}
          </span>
          <span className="line-clamp-2 text-small leading-relaxed text-muted-foreground">
            {agent.description}
          </span>
        </div>
      </div>
      <div className="mt-0.5 flex items-center justify-between gap-1">
        <Button
          size="sm"
          variant={active ? "default" : "outline"}
          disabled={disabled}
          onClick={onActivate}
          className="h-6 gap-1 px-2 text-label"
        >
          {active ? (
            <>
              <HugeiconsIcon
                icon={CheckmarkCircle02Icon}
                size={10}
                strokeWidth={2}
              />
              Active
            </>
          ) : (
            "Use agent"
          )}
        </Button>
        {/* Shown on hover and on keyboard focus, so a keyboard user sees
            the button they are on. */}
        <div className="flex gap-0.5 opacity-0 transition-opacity group-focus-within:opacity-100 group-hover:opacity-100">
          {onEdit ? (
            <Button
              size="icon"
              variant="ghost"
              className="size-6"
              disabled={disabled}
              onClick={onEdit}
              title="Edit"
              aria-label={`Edit agent ${agent.name}`}
            >
              <HugeiconsIcon icon={Edit02Icon} size={11} strokeWidth={1.75} />
            </Button>
          ) : null}
          {onDelete ? (
            <Button
              size="icon"
              variant="ghost"
              className="size-6 text-muted-foreground hover:text-destructive"
              disabled={disabled}
              onClick={onDelete}
              title="Delete"
              aria-label={`Delete agent ${agent.name}`}
            >
              <HugeiconsIcon icon={Delete02Icon} size={11} strokeWidth={1.75} />
            </Button>
          ) : null}
        </div>
      </div>
    </div>
  );
}

function AgentEditorDialog({
  agent,
  existing,
  onClose,
  onSave,
}: {
  agent: Agent | null;
  existing: Agent[];
  onClose: () => void;
  onSave: (a: Agent) => Promise<WriteRefusal>;
}) {
  const [draft, setDraft] = useState<Agent | null>(agent);
  useEffect(() => setDraft(agent), [agent]);
  const { error, saving, save } = useDialogSave(agent, onSave);
  const ids = useId();
  if (!draft) return null;

  const isNew = !existing.some((a) => a.id === draft.id);
  const canSave =
    draft.name.trim().length > 0 && draft.instructions.trim().length > 0;

  return (
    <Dialog open={!!agent} onOpenChange={(o) => !o && onClose()}>
      <DialogContent className="max-w-lg">
        <DialogHeader>
          <DialogTitle>{isNew ? "New agent" : "Edit agent"}</DialogTitle>
          <DialogDescription>
            A persona the AI takes on. Pick it from the input bar.
          </DialogDescription>
        </DialogHeader>
        <div className="-mx-2 max-h-[calc(100vh-14rem)] overflow-y-auto px-2 flex flex-col gap-3">
          <div className="flex gap-2">
            <fieldset className="flex min-w-0 flex-col gap-1">
              <legend className={cn(LABEL_CLASS, "mb-1")}>Icon</legend>
              <div className="flex flex-wrap gap-1">
                {ICON_OPTIONS.map((id) => {
                  const Icon = AGENT_ICONS[id] ?? SparklesIcon;
                  const active = draft.icon === id;
                  return (
                    <button
                      key={id}
                      type="button"
                      aria-label={ICON_NAMES[id]}
                      aria-pressed={active}
                      onClick={() => setDraft({ ...draft, icon: id })}
                      className={cn(
                        "flex size-7 items-center justify-center rounded-md border transition-colors",
                        active
                          ? "border-foreground/40 bg-accent"
                          : "border-border/60 hover:bg-accent/40",
                      )}
                    >
                      <HugeiconsIcon icon={Icon} size={13} strokeWidth={1.75} />
                    </button>
                  );
                })}
              </div>
            </fieldset>
            <div className="flex flex-1 flex-col gap-1">
              <Label htmlFor={`${ids}-name`}>Name</Label>
              <Input
                id={`${ids}-name`}
                value={draft.name}
                onChange={(e) => setDraft({ ...draft, name: e.target.value })}
                className="h-8 text-label"
                placeholder="e.g. Test Engineer"
              />
            </div>
          </div>
          <div className="flex flex-col gap-1">
            <Label htmlFor={`${ids}-description`}>Description</Label>
            <Input
              id={`${ids}-description`}
              value={draft.description}
              onChange={(e) =>
                setDraft({ ...draft, description: e.target.value })
              }
              placeholder="One line — shown in the agent picker"
              className="h-8 text-label"
            />
          </div>
          <div className="flex flex-col gap-1">
            <Label htmlFor={`${ids}-instructions`}>Instructions</Label>
            <Textarea
              id={`${ids}-instructions`}
              value={draft.instructions}
              onChange={(e) =>
                setDraft({ ...draft, instructions: e.target.value })
              }
              placeholder="Persona & rules. Appended to Hylla's core system prompt."
              className="text-body leading-relaxed"
            />
          </div>
        </div>
        {error ? <SaveError reason={error} testId="agent-save-error" /> : null}
        <DialogFooter>
          <Button variant="ghost" size="sm" onClick={onClose}>
            Cancel
          </Button>
          <Button
            size="sm"
            disabled={!canSave || saving}
            onClick={() => void save({ ...draft, builtIn: false })}
          >
            Save
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}

function SnippetEditorDialog({
  snippet,
  existing,
  onClose,
  onSave,
}: {
  snippet: Snippet | null;
  existing: Snippet[];
  onClose: () => void;
  onSave: (s: Snippet) => Promise<WriteRefusal>;
}) {
  const [draft, setDraft] = useState<Snippet | null>(snippet);
  useEffect(() => setDraft(snippet), [snippet]);
  const { error, saving, save } = useDialogSave(snippet, onSave);
  const ids = useId();
  if (!draft) return null;

  const handleErr = !draft.handle
    ? "Required."
    : !isValidHandle(draft.handle)
      ? "Lowercase letters, digits, and dashes only."
      : existing.some((s) => s.id !== draft.id && s.handle === draft.handle)
        ? "Already in use."
        : null;
  const canSave =
    !handleErr &&
    draft.name.trim().length > 0 &&
    draft.content.trim().length > 0;

  return (
    <Dialog open={!!snippet} onOpenChange={(o) => !o && onClose()}>
      <DialogContent className="max-w-lg">
        <DialogHeader>
          <DialogTitle>
            {existing.some((s) => s.id === draft.id)
              ? "Edit snippet"
              : "New snippet"}
          </DialogTitle>
          <DialogDescription>
            Text you drop into any prompt by typing its #handle.
          </DialogDescription>
        </DialogHeader>
        <div className="-mx-2 max-h-[calc(100vh-14rem)] overflow-y-auto px-2 flex flex-col gap-3">
          <div className="flex gap-2">
            <div className="flex w-32 flex-col gap-1">
              <Label htmlFor={`${ids}-handle`}>Handle</Label>
              <div className="relative">
                <span
                  aria-hidden="true"
                  className="absolute top-1/2 left-2 -translate-y-1/2 font-mono text-body text-muted-foreground"
                >
                  #
                </span>
                <Input
                  id={`${ids}-handle`}
                  aria-invalid={handleErr ? true : undefined}
                  aria-describedby={
                    handleErr ? `${ids}-handle-error` : undefined
                  }
                  value={draft.handle}
                  onChange={(e) =>
                    setDraft({
                      ...draft,
                      handle: normalizeHandle(e.target.value),
                    })
                  }
                  placeholder="review"
                  className="h-8 pl-5 font-mono text-label"
                />
              </div>
              {handleErr ? (
                <span
                  id={`${ids}-handle-error`}
                  className="text-small text-destructive"
                >
                  {handleErr}
                </span>
              ) : null}
            </div>
            <div className="flex flex-1 flex-col gap-1">
              <Label htmlFor={`${ids}-name`}>Name</Label>
              <Input
                id={`${ids}-name`}
                value={draft.name}
                onChange={(e) => setDraft({ ...draft, name: e.target.value })}
                placeholder="e.g. Pre-merge review checklist"
                className="h-8 text-label"
              />
            </div>
          </div>
          <div className="flex flex-col gap-1">
            <Label htmlFor={`${ids}-description`}>Description</Label>
            <Input
              id={`${ids}-description`}
              value={draft.description}
              onChange={(e) =>
                setDraft({ ...draft, description: e.target.value })
              }
              placeholder="One line — shown in the # picker"
              className="h-8 text-label"
            />
          </div>
          <div className="flex flex-col gap-1">
            <Label htmlFor={`${ids}-content`}>Content</Label>
            <Textarea
              id={`${ids}-content`}
              value={draft.content}
              onChange={(e) => setDraft({ ...draft, content: e.target.value })}
              placeholder="Inserted into the prompt as a <snippet> block when you use #handle."
              className="font-mono text-body leading-relaxed"
            />
          </div>
        </div>
        {error ? (
          <SaveError reason={error} testId="snippet-save-error" />
        ) : null}
        <DialogFooter>
          <Button variant="ghost" size="sm" onClick={onClose}>
            Cancel
          </Button>
          <Button
            size="sm"
            disabled={!canSave || saving}
            onClick={() => void save(draft)}
          >
            Save
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}

function CustomInstructionsBlock({ value }: { value: string }) {
  const [draft, setDraft] = useState(value);
  const hadFirstSync = useRef(false);
  const id = useId();

  useEffect(() => {
    if (!hadFirstSync.current) {
      hadFirstSync.current = true;
      setDraft(value);
    }
  }, [value]);

  return (
    <div className="flex flex-col gap-2">
      <div className="flex items-center justify-between">
        <Label htmlFor={id}>Custom instructions</Label>
        {/* {savedTick > 0 ? (
          <span className="text-small text-muted-foreground">Saved</span>
        ) : null} */}
        {draft && (
          <Button size="xs" onClick={() => void setCustomInstructions(draft)}>
            Save
          </Button>
        )}
      </div>
      <Textarea
        id={id}
        value={draft}
        onChange={(e) => setDraft(e.target.value)}
        placeholder="e.g. Always reply in concise bullet points. Prefer pnpm over npm. My machine is an M-series Mac."
        className="bg-card/60 font-sans text-body leading-relaxed border border-border"
      />
    </div>
  );
}

const LABEL_CLASS = "text-section tracking-tight text-muted-foreground";

/**
 * A field's visible name. Given `htmlFor` it is a real `<label>`, so the field
 * keeps its name once typing hides the placeholder; without it, a caption.
 */
function Label({
  children,
  htmlFor,
}: {
  children: React.ReactNode;
  htmlFor?: string;
}) {
  return htmlFor ? (
    <label htmlFor={htmlFor} className={LABEL_CLASS}>
      {children}
    </label>
  ) : (
    <span className={LABEL_CLASS}>{children}</span>
  );
}
