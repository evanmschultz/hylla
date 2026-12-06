import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import { Fold } from "@/components/ui/fold-bar";
import { Input } from "@/components/ui/input";
import { Textarea } from "@/components/ui/textarea";
import {
  type ArtifactRef,
  createHyllaClient,
  type HyllaClient,
  HyllaClientError,
  type IngestChoices,
  type NotRead,
  type NotReadGroup,
  type NotReadReason,
  type PlainTextReport,
  type PromptSetChoice,
  type ServerWithoutReadySignal,
  type WireErrorBody,
} from "@/lib/hylla";
import * as React from "react";
import { barBoxId, InHost, useGraphBar, useGraphLayout } from "./graphLayout";

/** A run of refusal detail lines: an optional heading, then its items. */
export interface RefusalSection {
  heading: string | null;
  items: string[];
}

/**
 * A refusal as a headline and its detail sections. A `- ` line is an item;
 * any other line heads the items after it. An HTTP error carries the server's
 * JSON body; only its `error` text is for the reader.
 */
export function splitRefusal(message: string): {
  headline: string;
  sections: RefusalSection[];
  lineCount: number;
} {
  let text = message;
  const http = /^\d{3} \/[^:]*: ([\s\S]*)$/.exec(message);
  if (http) {
    try {
      const body = JSON.parse(http[1]) as { error?: unknown };
      if (typeof body.error === "string") text = body.error;
    } catch {
      // Not JSON: the body text is the refusal.
      text = http[1];
    }
  }
  const [headline = "", ...rest] = text.split("\n");
  const sections: RefusalSection[] = [];
  let lineCount = 0;
  for (const line of rest) {
    if (!line) continue;
    lineCount += 1;
    if (line.startsWith("- ")) {
      const last = sections[sections.length - 1];
      if (last) last.items.push(line.slice(2));
      else sections.push({ heading: null, items: [line.slice(2)] });
    } else {
      sections.push({ heading: line, items: [] });
    }
  }
  return { headline, sections, lineCount };
}

/**
 * Each section's heading as a line of its own, its items as a list. A line
 * with no items under it heads nothing, so it reads as a plain sentence.
 */
function RefusalSections({
  sections,
}: {
  sections: RefusalSection[];
}): React.ReactElement {
  return (
    <>
      {sections.map((s, i) => (
        // biome-ignore lint/suspicious/noArrayIndexKey: sections are positional and never reordered.
        <div key={i} className="mt-2">
          {s.heading && s.items.length === 0 && (
            <div data-testid="ingest-error-line">{withCode(s.heading)}</div>
          )}
          {s.heading && s.items.length > 0 && (
            // A div: the alert's `p` spacing would part a heading from its items.
            <div data-testid="ingest-error-heading">{withCode(s.heading)}</div>
          )}
          {s.items.length > 0 && (
            <ul className="list-disc pl-4">
              {s.items.map((line) => (
                <li key={line}>{withCode(line)}</li>
              ))}
            </ul>
          )}
        </div>
      ))}
    </>
  );
}

/** `text` with each backtick span shown as code, so a pattern reads as one. */
function withCode(text: string): React.ReactNode[] {
  return text.split("`").map((part, i) =>
    i % 2 === 1 ? (
      // biome-ignore lint/suspicious/noArrayIndexKey: the split is positional and never reordered.
      <code key={i} className="font-mono">
        {part}
      </code>
    ) : (
      part
    ),
  );
}

/** The sets serving `type`, by name. */
function servingSets(
  choices: IngestChoices | null,
  type: string,
): PromptSetChoice[] {
  return (choices?.prompt_sets ?? []).filter((s) => s.serves.includes(type));
}

/**
 * The set a type's field starts on: the user's saved choice when it still
 * serves the type, otherwise nothing — never a set the app picked.
 */
function prefill(choices: IngestChoices | null, type: string): string {
  const saved = choices?.artifact_types.find(
    (t) => t.name === type,
  )?.default_prompt_set;
  if (saved && servingSets(choices, type).some((s) => s.name === saved)) {
    return saved;
  }
  return "";
}

/** More than this many detail lines fold behind "Show all". */
const DETAIL_LINES_SHOWN = 3;

const NOT_READ_LABEL: Record<NotReadReason, string> = {
  never_ingested: "Never ingested (may hold secrets)",
  key_or_certificate: "Private key or certificate, never read",
  skip_list: "On the skip list",
  hidden: "Dot paths",
  not_text: "Not text",
  over_size_limit: "Over the plain-text size limit",
  build_surface: "As a build surface",
  dependency_data: "As dependency data",
};

/** Reasons whose files another reader ingests. */
const READ_ANOTHER_WAY: ReadonlySet<NotReadReason> = new Set<NotReadReason>([
  "build_surface",
  "dependency_data",
]);

/** `1 file` / `3 files`. */
function files(n: number): string {
  return n === 1 ? "1 file" : `${n} files`;
}

/** One line per reason: its label, then each group with its count. */
function notReadLines(groups: NotReadGroup[]): string[] {
  const byReason = new Map<NotReadReason, NotReadGroup[]>();
  for (const g of groups) {
    byReason.set(g.reason, [...(byReason.get(g.reason) ?? []), g]);
  }
  return [...byReason].map(
    ([reason, groups]) =>
      `${NOT_READ_LABEL[reason]}: ${groups
        .map((g) =>
          g.files.length === 1 ? g.files[0] : `${g.group} (${g.files.length})`,
        )
        .join(", ")}`,
  );
}

/** A folded count of left-out files, one line per reason when opened. */
function LeftOut({
  heading,
  groups,
  testId,
}: {
  heading: string;
  groups: NotReadGroup[];
  testId: string;
}): React.ReactElement | null {
  if (groups.length === 0) return null;
  return (
    <Fold
      title={`${heading}: ${files(groups.reduce((n, g) => n + g.files.length, 0))}`}
      className="mt-1"
      testId={testId}
    >
      <ul className="mt-1 list-disc pl-4">
        {notReadLines(groups).map((line) => (
          <li key={line}>{line}</li>
        ))}
      </ul>
    </Fold>
  );
}

/** `45 s`, `12 min`, `1 h 30 min` — whole units, largest first. */
export function spokenDuration(ms: number): string {
  const total = Math.max(0, Math.round(ms / 1000));
  const h = Math.floor(total / 3600);
  const m = Math.floor((total % 3600) / 60);
  const s = total % 60;
  const parts = [
    h > 0 ? `${h} h` : "",
    m > 0 ? `${m} min` : "",
    s > 0 && h === 0 ? `${s} s` : "",
  ].filter(Boolean);
  return parts.length > 0 ? parts.join(" ") : "0 s";
}

/** Longest wait a browser timer holds; the backend refuses above it. */
export const MAX_WAIT_MS = 2_147_483_647;

/** The CLI line that raises the wait, never past the ceiling; null at it. */
export function raiseWaitCommand(waitMs: number): string | null {
  if (waitMs >= MAX_WAIT_MS) return null;
  const next = Math.min(waitMs * 2, MAX_WAIT_MS);
  return `hylla settings set ingest.wait '{"timeout_ms": ${next}}'`;
}

/** The typed refusals the ignore list can fix. */
function ignoreFixes(body: WireErrorBody | undefined): boolean {
  return Boolean(body?.unparseable || body?.type_does_not_cover);
}

/**
 * The ingest form. A path, the artifact TYPE and the PROMPT SET — both
 * required, both start empty, the set filled only from the user's saved
 * choice for the chosen type — and an optional ignore list for this call.
 *
 * No trust gate: ingest assumes its input is trusted, and the form SAYS so,
 * because the warning is the only control at the point of use. A refusal
 * renders as a short alert: its first line, then the detail lines, folded
 * when long.
 *
 * In the wide band's docked column it rests as its path row only; the rest of
 * the form opens while the reader is in it or has typed a path. In the narrow
 * and phone bands it is a box behind its bar button, whole, and that button
 * shows a running ingest, so the run is never hidden by a closed box.
 */
export function IngestLauncher({
  client: injected,
}: {
  client?: HyllaClient;
} = {}): React.ReactNode {
  const clientRef = React.useRef<HyllaClient | null>(injected ?? null);
  clientRef.current ??= createHyllaClient();
  const client = clientRef.current;

  const [repo, setRepo] = React.useState("");
  const [choices, setChoices] = React.useState<IngestChoices | null>(null);
  const [type, setType] = React.useState("");
  const [promptSet, setPromptSet] = React.useState("");
  const [ignore, setIgnore] = React.useState("");
  const [name, setName] = React.useState("");
  const [ignoreOpen, setIgnoreOpen] = React.useState(false);
  const [setChosen, setSetChosen] = React.useState(false);
  const [error, setError] = React.useState<string | null>(null);
  const [status, setStatus] = React.useState<string | null>(null);
  const [stored, setStored] = React.useState<ArtifactRef | null>(null);
  const [notRead, setNotRead] = React.useState<NotRead | null>(null);
  const [plainText, setPlainText] = React.useState<PlainTextReport | null>(
    null,
  );
  const [unsignalled, setUnsignalled] = React.useState<
    ServerWithoutReadySignal[]
  >([]);
  const [busy, setBusy] = React.useState(false);
  const [startedAt, setStartedAt] = React.useState(0);
  const [now, setNow] = React.useState(0);
  const [gaveUpAfter, setGaveUpAfter] = React.useState<number | null>(null);

  // The backend reports no phases, so elapsed time is the honest progress.
  React.useEffect(() => {
    if (!busy) return;
    const tick = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(tick);
  }, [busy]);
  const ignoreId = React.useId();
  const nameId = React.useId();
  const nameHintId = React.useId();
  const ignoreHintId = React.useId();

  const loadChoices = React.useCallback(
    async (keepType?: string, isCurrent: () => boolean = () => true) => {
      try {
        const loaded = await client.ingestChoices();
        if (!isCurrent()) return;
        setChoices(loaded);
        const next =
          keepType && loaded.artifact_types.some((t) => t.name === keepType)
            ? keepType
            : "";
        setType(next);
        setPromptSet(prefill(loaded, next));
      } catch (err) {
        if (!isCurrent()) return;
        setError(err instanceof Error ? err.message : String(err));
      }
    },
    [client],
  );

  React.useEffect(() => {
    let ignore = false;
    void loadChoices(undefined, () => !ignore);
    return () => {
      ignore = true;
    };
  }, [loadChoices]);

  const serving = servingSets(choices, type);
  const chosenType = choices?.artifact_types.find((t) => t.name === type);
  const saved = chosenType?.default_prompt_set;
  const typeDescription = chosenType?.description ?? "";

  const saveDefault = React.useCallback(async () => {
    try {
      await client.ingestTypeDefaultSet({
        artifact_type: type,
        prompt_set: promptSet,
      });
      await loadChoices(type);
      setSetChosen(false);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  }, [client, type, promptSet, loadChoices]);

  const submit = React.useCallback(
    async (e: React.FormEvent) => {
      e.preventDefault();
      const path = repo.trim();
      if (!path || !type || !promptSet || !choices) return;
      setError(null);
      setStatus(null);
      setStored(null);
      setNotRead(null);
      setPlainText(null);
      setUnsignalled([]);
      setGaveUpAfter(null);
      const patterns = ignore
        .split("\n")
        .map((line) => line.trim())
        .filter(Boolean);
      const named = name.trim();
      const start = Date.now();
      setStartedAt(start);
      setNow(start);
      setBusy(true);
      try {
        const summary = await client.ingestStart(
          {
            repo: path,
            version: "0.0.0",
            artifact_type: type,
            prompt_profile: promptSet,
            ignore: patterns,
            // Left out, the core names the ingest from its git origin.
            ...(named ? { artifact: { artifact_id: named } } : {}),
          },
          choices.wait_timeout_ms,
        );
        setStatus(`Ingested ${summary.nodes_written} nodes from ${path}.`);
        setName("");
        setStored(summary.artifact);
        setNotRead(summary.not_read);
        setPlainText(summary.plain_text ?? null);
        setUnsignalled(summary.servers_without_ready_signal ?? []);
      } catch (err) {
        if (err instanceof HyllaClientError && err.timeoutMs !== undefined) {
          setGaveUpAfter(err.timeoutMs);
          return;
        }
        const body = err instanceof HyllaClientError ? err.body : undefined;
        if (ignoreFixes(body)) setIgnoreOpen(true);
        setError(
          body?.error ?? (err instanceof Error ? err.message : String(err)),
        );
      } finally {
        setBusy(false);
      }
    },
    [client, repo, type, promptSet, ignore, name, choices],
  );

  const layout = useGraphLayout();
  const bar = useGraphBar();
  const { setIngestRun } = bar;
  // The frame hears only that a run goes on: the clock stays in this box.
  React.useEffect(() => {
    setIngestRun(busy);
  }, [busy, setIngestRun]);
  React.useEffect(() => () => setIngestRun(false), [setIngestRun]);
  const [inside, setInside] = React.useState(false);
  const rootRef = React.useRef<HTMLDivElement | null>(null);
  /** A press inside the form is under way: the blur it causes (WebKit focuses
   * no button on a click) is not focus leaving the form. */
  const pressingRef = React.useRef(false);
  /** A press inside the form left focus on the page's body, so no blur will
   * say when the reader leaves: the next press or focus outside the form
   * does. */
  const leavingRef = React.useRef(false);
  // A press ends at its release, wherever that is.
  React.useEffect(() => {
    const within = (target: EventTarget | null): boolean =>
      target instanceof Node && rootRef.current?.contains(target) === true;
    const release = (): void => {
      if (pressingRef.current && !within(document.activeElement))
        leavingRef.current = true;
      pressingRef.current = false;
    };
    const elsewhere = (event: Event): void => {
      if (!leavingRef.current || within(event.target)) return;
      leavingRef.current = false;
      setInside(false);
    };
    window.addEventListener("pointerup", release, { capture: true });
    window.addEventListener("pointercancel", release, { capture: true });
    document.addEventListener("pointerdown", elsewhere, { capture: true });
    document.addEventListener("focusin", elsewhere, { capture: true });
    return () => {
      window.removeEventListener("pointerup", release, { capture: true });
      window.removeEventListener("pointercancel", release, { capture: true });
      document.removeEventListener("pointerdown", elsewhere, { capture: true });
      document.removeEventListener("focusin", elsewhere, { capture: true });
    };
  }, []);
  const refusal = error ? splitRefusal(error) : null;
  const whole = layout.bar || inside || repo !== "" || busy;
  const selectClass =
    "h-8 w-full min-w-0 rounded-md border border-input bg-background px-2 text-label focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring";

  return (
    <InHost part="ingest">
      <div
        ref={rootRef}
        id={barBoxId("ingest")}
        className="flex flex-col gap-2"
        data-testid="ingest-launcher"
      >
        <form
          onSubmit={submit}
          onPointerDown={() => {
            pressingRef.current = true;
          }}
          onFocus={() => {
            leavingRef.current = false;
            setInside(true);
          }}
          onBlur={(event) => {
            if (pressingRef.current) return;
            const next = event.relatedTarget;
            if (next instanceof Node && rootRef.current?.contains(next)) return;
            setInside(false);
          }}
          className="flex flex-col gap-2"
          aria-label="Ingest a repository"
        >
          <div className="flex gap-2">
            <Input
              value={repo}
              onChange={(e) => {
                setRepo(e.target.value);
                // A name given for one folder never names another.
                setName("");
              }}
              placeholder="/path/to/repo"
              aria-label="Repository path to ingest"
              data-testid="ingest-repo-input"
              disabled={busy}
            />
            <Button
              type="submit"
              disabled={busy || repo.trim() === "" || !type || !promptSet}
              data-testid="ingest-submit"
            >
              Ingest
            </Button>
          </div>
          {/* The rest of the form: hidden while it rests as its path row. */}
          <div
            className={whole ? "contents" : "hidden"}
            data-testid="ingest-more"
          >
            <Fold
              title="Do not ingest untrusted code."
              className="text-body text-amber-700 dark:text-amber-400"
              // A warning to heed: bold, at its role's size.
              labelClassName="font-bold"
              testId="ingest-untrusted-warning"
            >
              <p className="mt-1">
                Ingest starts language servers, and they run code from the repo.
              </p>
            </Fold>
            <div className="flex flex-col gap-1 text-label">
              <label htmlFor={nameId}>Name</label>
              <span id={nameHintId} className="text-muted-foreground">
                Needed when the folder has no git origin. When given, it
                replaces the id read from the git origin.
              </span>
              <Input
                id={nameId}
                value={name}
                onChange={(e) => setName(e.target.value)}
                aria-describedby={nameHintId}
                data-testid="ingest-name"
                disabled={busy}
              />
            </div>
            {/* Name above select, and the pair wraps: in a docked pane a name
            beside its select left the select too narrow to show its value. */}
            <div className="flex flex-wrap gap-2">
              <label className="flex min-w-36 flex-1 flex-col gap-1 text-label">
                <span>Type</span>
                <select
                  value={type}
                  onChange={(e) => {
                    setType(e.target.value);
                    setPromptSet(prefill(choices, e.target.value));
                    setSetChosen(false);
                  }}
                  className={selectClass}
                  data-testid="ingest-type"
                  disabled={busy || !choices}
                  required
                >
                  <option value="" disabled>
                    Choose a type
                  </option>
                  {(choices?.artifact_types ?? []).map((t) => (
                    <option key={t.name} value={t.name}>
                      {t.name}
                    </option>
                  ))}
                </select>
              </label>
              <label className="flex min-w-36 flex-1 flex-col gap-1 text-label">
                <span>Prompt set</span>
                <select
                  value={promptSet}
                  onChange={(e) => {
                    setPromptSet(e.target.value);
                    setSetChosen(true);
                  }}
                  className={selectClass}
                  data-testid="ingest-prompt-set"
                  disabled={busy || serving.length === 0}
                  required
                >
                  <option value="" disabled>
                    {!type
                      ? "Type first"
                      : serving.length === 0
                        ? "None fits"
                        : "Choose one"}
                  </option>
                  {serving.map((s) => (
                    <option key={s.name} value={s.name}>
                      {s.name}
                    </option>
                  ))}
                </select>
              </label>
            </div>
            {/* What the chosen type means, in sight rather than on hover. */}
            {typeDescription && (
              <p
                className="text-small text-muted-foreground"
                data-testid="ingest-type-description"
              >
                {typeDescription}
              </p>
            )}
            {setChosen && promptSet && promptSet !== saved && (
              <Button
                type="button"
                variant="link"
                size="sm"
                className="h-auto self-start p-0"
                onClick={() => void saveDefault()}
                data-testid="ingest-save-default"
              >
                Remember “{promptSet}” for {type}
              </Button>
            )}
            <Fold
              title="Leave files out"
              folded={!ignoreOpen}
              onFoldedChange={(folded) => setIgnoreOpen(!folded)}
              className="text-body"
              labelClassName="text-label"
            >
              <label htmlFor={ignoreId} className="mt-1 flex flex-col gap-1">
                <span id={ignoreHintId} className="text-muted-foreground">
                  One pattern per line, for example <code>*.jl</code>. This
                  ingest only.
                </span>
                <Textarea
                  id={ignoreId}
                  value={ignore}
                  onChange={(e) => setIgnore(e.target.value)}
                  aria-label="Patterns to leave out"
                  aria-describedby={ignoreHintId}
                  data-testid="ingest-ignore"
                  disabled={busy}
                />
              </label>
            </Fold>
          </div>
        </form>
        {busy && choices && (
          <div
            className="rounded-md bg-muted px-2 py-1 text-body"
            data-testid="ingest-progress"
          >
            <p role="status">Ingesting…</p>
            {/* Outside the live region: a per-second count would be read aloud every second. */}
            <p data-testid="ingest-elapsed">
              {spokenDuration(now - startedAt)} so far
            </p>
            <p className="text-muted-foreground">
              Waits up to {spokenDuration(choices.wait_timeout_ms)}.
            </p>
          </div>
        )}
        {gaveUpAfter !== null && (
          <Alert data-tone="warning" data-testid="ingest-timeout">
            <AlertTitle>Stopped waiting</AlertTitle>
            <AlertDescription>
              <p data-testid="ingest-timeout-headline">
                No answer after {spokenDuration(gaveUpAfter)}.
              </p>
              <ul className="list-disc pl-4">
                <li>The ingest may still be running.</li>
                <li>Check the artifact list before you ingest again.</li>
              </ul>
              <Fold title="How to wait longer" className="mt-1">
                {raiseWaitCommand(gaveUpAfter) === null ? (
                  <p className="mt-1">This is already the longest wait.</p>
                ) : (
                  <>
                    <p className="mt-1">
                      The wait is the{" "}
                      <code className="font-mono">ingest.wait</code> setting. To
                      raise it:
                    </p>
                    <code className="block break-words font-mono">
                      {raiseWaitCommand(gaveUpAfter)}
                    </code>
                  </>
                )}
              </Fold>
            </AlertDescription>
          </Alert>
        )}
        {status && (
          <div
            className="rounded-md bg-muted px-2 py-1 text-body"
            role="status"
            data-testid="ingest-status"
          >
            <p>{status}</p>
            {stored && (
              <p data-testid="ingest-stored">
                Stored as {stored.artifact_id}, branch {stored.branch}.
              </p>
            )}
            {notRead && (
              <>
                <LeftOut
                  heading="Not read"
                  groups={notRead.groups.filter(
                    (g) => !READ_ANOTHER_WAY.has(g.reason),
                  )}
                  testId="ingest-not-read"
                />
                <LeftOut
                  heading="Read another way"
                  groups={notRead.groups.filter((g) =>
                    READ_ANOTHER_WAY.has(g.reason),
                  )}
                  testId="ingest-read-another-way"
                />
              </>
            )}
          </div>
        )}
        {plainText && plainText.files.length > 0 && (
          <Alert data-tone="warning" data-testid="ingest-plain-text">
            <AlertDescription>
              <p>{plainText.warning}</p>
              <Fold
                title={`Split as plain text, no parser: ${files(plainText.files.length)}`}
                className="mt-1"
                testId="ingest-plain-text-files"
              >
                <ul className="mt-1 list-disc pl-4">
                  {plainText.files.map((file) => (
                    <li key={file}>{file}</li>
                  ))}
                </ul>
              </Fold>
            </AlertDescription>
          </Alert>
        )}
        {unsignalled.length > 0 && (
          <Alert data-tone="warning" data-testid="ingest-no-ready-signal">
            <AlertTitle>Edges may be missing</AlertTitle>
            <AlertDescription>
              <p>No ready signal declared for:</p>
              <ul className="list-disc pl-4">
                {unsignalled.map((s) => (
                  <li key={s.language}>
                    {s.language} (<code className="font-mono">{s.command}</code>
                    )
                  </li>
                ))}
              </ul>
              <Fold title="What this means" className="mt-1">
                <ul className="mt-1 list-disc pl-4">
                  <li>A server that is still loading answers empty.</li>
                  <li>
                    Its calls and other cross-file edges are then missing.
                  </li>
                  <li>A ready signal makes the ingest wait for the server.</li>
                </ul>
                <p className="mt-1">To declare one:</p>
                <code className="block break-words font-mono">
                  hylla lsp add &lt;language&gt; --ready-signal
                </code>
              </Fold>
            </AlertDescription>
          </Alert>
        )}
        {refusal && (
          <Alert
            variant="destructive"
            data-tone="error"
            data-testid="ingest-error"
          >
            <AlertTitle>Ingest blocked</AlertTitle>
            <AlertDescription>
              <p data-testid="ingest-error-headline">
                {withCode(refusal.headline)}
              </p>
              {refusal.lineCount > 0 &&
                refusal.lineCount <= DETAIL_LINES_SHOWN && (
                  <RefusalSections sections={refusal.sections} />
                )}
              {refusal.lineCount > DETAIL_LINES_SHOWN && (
                <Fold title={`All ${refusal.lineCount} lines`} className="mt-1">
                  <RefusalSections sections={refusal.sections} />
                </Fold>
              )}
            </AlertDescription>
          </Alert>
        )}
      </div>
    </InHost>
  );
}
