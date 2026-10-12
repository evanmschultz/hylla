/**
 * The info box for one node, in the order a reader decides (DL-471): title,
 * In short, the words used, the options as cards (hover, focus or tap one for
 * what it means, costs, and opens or blocks), the Rec with its Why, your answer
 * so far, what is missing to decide, then the full text, folded. A read-first
 * page is never a choice: it shows its own items instead of options.
 * It opens on a click (graph nodes do nothing on hover, DL-469 item 3).
 * Beside the node on a wide screen, a bottom sheet on a phone, the top panel
 * when pinned. Styled after app/src/features/graph/NodeDetailPanel.tsx.
 */

import { useId, useRef } from "react";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Kbd } from "@/components/ui/kbd";
import { Textarea } from "@/components/ui/textarea";
import { cn } from "@/lib/utils";
import type { ContextItem, PlanNode, WordUsed } from "./api";
import { IntoHylla } from "./IntoHylla";
import { Inline, type Known, Markdown } from "./Markdown";
import { OptionCard } from "./OptionCard";
import { type HeldPicture, holdPicture, PictureAttach, pastedFile } from "./PictureAttach";

export type BoxMode = "beside" | "sheet" | "panel";

const SECTION_HEAD = "text-sm font-semibold text-foreground";

/**
 * What is typed in a box and not yet sent. The page keeps it per node, not the
 * box: the box is drawn in three places (beside, sheet, pinned panel) and a
 * resize or a pin moves it, and each node's words must stay with that node.
 */
export interface Draft {
  text: string;
  picture: HeldPicture | null;
  /** The "This should be in Hylla" note; null while that form is closed. */
  build: string | null;
}

export const EMPTY_DRAFT: Draft = { text: "", picture: null, build: null };

/**
 * What stays in the box once a comment is written: whatever was typed or held
 * while it was sending. Only the words that went out leave; the box stays
 * editable during a send, and anything newer is unsent work.
 */
export function afterSend(now: Draft, sent: { text: string; picture: HeldPicture | null }): Partial<Draft> {
  const text = now.text.startsWith(sent.text) ? now.text.slice(sent.text.length).trimStart() : now.text;
  return { text, picture: now.picture === sent.picture ? null : now.picture };
}

export interface NodeBoxProps {
  node: PlanNode;
  mode: BoxMode;
  up: number;
  down: number;
  preview: string | null;
  pinned: boolean;
  busy: boolean;
  known: Known;
  titleOf: (id: string) => string;
  /** Other md files' names by their key, to say where a touch lands. */
  sourceLabel: (src: string | null) => string;
  onGo: (id: string) => void;
  onPreview: (label: string | null) => void;
  onChoose: (label: string) => void;
  onComment: (text: string) => Promise<boolean>;
  onPin: () => void;
  onUnpin: () => void;
  onFullText: () => void;
  /** The full text is open beside the pinned box. */
  fullTextOpen?: boolean;
  onClose: () => void;
  /** This node's unsent words. */
  draft: Draft;
  /** A change to this node's draft; a function gets the draft as it is when the change lands. */
  onDraft: (change: Partial<Draft> | ((now: Draft) => Partial<Draft>)) => void;
  /** What this node waits on (blocked by) and what waits on it; null when the file has no waits. */
  waits: { on: string[]; by: string[] } | null;
  /** "This should be in Hylla" for this item. */
  onBuild: (note: string) => Promise<boolean>;
  /** Moving up or down from this node (DL-468 item 4): the same as the arrow keys, for a phone or a pointer. */
  nav: {
    /** The arrow that goes up and the one that goes down, as the flow runs (DL-470 item 3). */
    keys: readonly [string, string];
    /** Immediate neighbours each way. */
    up: number;
    down: number;
    onUp: () => void;
    onDown: () => void;
  };
  /** The decisions this one shapes, immediately: answering it unblocks them. */
  shapes: readonly string[];
  /** Saves a held picture beside the md; resolves to its path, or null when refused (the page says why). */
  onPicture: (pic: HeldPicture) => Promise<string | null>;
  /** A picture refused before it was sent: the page says why. */
  onRefuse: (why: string) => void;
}

/**
 * Moving one step: the same as the arrow keys. The buttons count only the
 * NEXT boxes each way; the line above them counts the whole chain, and says so.
 * Each name starts with the words on the button, so speaking them works.
 */
function NavButtons({ nav, about }: { nav: NodeBoxProps["nav"]; about: string }): React.ReactElement {
  const [upKey, downKey] = nav.keys;
  const upWords = `Up: ${nav.up} next`;
  const downWords = `Down: ${nav.down} next`;
  return (
    <div role="group" aria-label={`Move one step from ${about}`} className="flex flex-wrap gap-1" data-testid="box-nav">
      <Button
        size="sm"
        variant="outline"
        inactive={nav.up === 0}
        onClick={nav.onUp}
        aria-label={`${upWords}, from ${about}`}
        aria-keyshortcuts={upKey === "←" ? "ArrowLeft" : "ArrowUp"}
      >
        <span aria-hidden="true">{upKey}</span> {upWords}
      </Button>
      <Button
        size="sm"
        variant="outline"
        inactive={nav.down === 0}
        onClick={nav.onDown}
        aria-label={`${downWords}, from ${about}`}
        aria-keyshortcuts={downKey === "→" ? "ArrowRight" : "ArrowDown"}
      >
        {downWords} <span aria-hidden="true">{downKey}</span>
      </Button>
    </div>
  );
}

function WaitList({
  label,
  ids,
  titleOf,
  onGo,
}: {
  label: string;
  ids: readonly string[];
  titleOf: (id: string) => string;
  onGo: (id: string) => void;
}): React.ReactElement {
  return (
    <div role="group" aria-label={label} className="flex flex-wrap items-baseline gap-1">
      <span aria-hidden="true" className="font-medium">
        {label}:
      </span>
      {ids.length === 0 ? (
        <span className="text-muted-foreground">none</span>
      ) : (
        ids.map((id) => (
          <button
            key={id}
            type="button"
            onClick={() => onGo(id)}
            className="rounded-lg border-2 border-dotted border-wait px-1.5 py-0.5 text-left leading-snug hover:bg-muted focus-visible:outline-2 focus-visible:outline-ring"
          >
            {titleOf(id)}
          </button>
        ))
      )}
    </div>
  );
}

/** Nodes in another md this one meets: a button each, in the touch colour, when the page can show that md. */
function TouchList({
  label,
  items,
  known,
  onGo,
}: {
  label: string;
  items: readonly { key: string; name: string; title: string | null }[];
  known: Known;
  onGo: (id: string) => void;
}): React.ReactElement {
  return (
    <div role="group" aria-label={label} className="mt-1 flex flex-wrap items-baseline gap-1">
      <span aria-hidden="true" className="font-medium">
        {label}:
      </span>
      {items.map((t) =>
        known.has(t.key) ? (
          <button
            key={t.key}
            type="button"
            title={t.title ?? t.key}
            onClick={() => onGo(t.key)}
            className="rounded-lg border-2 border-touch px-1.5 py-0.5 text-left leading-snug hover:bg-muted focus-visible:outline-2 focus-visible:outline-ring"
          >
            {t.name}
          </button>
        ) : (
          <span key={t.key} title={t.key} className="px-1 font-medium">
            {t.name}
          </span>
        ),
      )}
    </div>
  );
}

/** The small glossary: each insider word, in one plain line. */
function Words({ words, onGo, known }: { words: readonly WordUsed[]; onGo?: (id: string) => void; known: Known }) {
  return (
    <dl className="mt-1 flex flex-col gap-1 text-sm leading-snug">
      {words.map((w) => (
        <div key={w.term}>
          <dt className="inline font-semibold">{w.term}: </dt>
          <dd className="inline">
            <Inline text={w.text} onGo={onGo} known={known} />
          </dd>
        </div>
      ))}
    </dl>
  );
}

function Item({ item, onGo, known }: { item: ContextItem; onGo?: (id: string) => void; known: Known }) {
  return (
    <details className="rounded-xl border p-2">
      <summary className="cursor-pointer rounded leading-snug font-medium focus-visible:outline-2 focus-visible:outline-ring">
        <Inline text={item.title} />
      </summary>
      <div className="mt-2 flex flex-col gap-2">
        {item.inShort.length > 0 && <Markdown lines={item.inShort} onGo={onGo} known={known} />}
        {item.words.length > 0 && (
          <div>
            <p className="text-xs font-semibold text-muted-foreground">Words used</p>
            <Words words={item.words} onGo={onGo} known={known} />
          </div>
        )}
        {item.why && (
          <p className="leading-relaxed">
            <span className="font-semibold">Why: </span>
            <Inline text={item.why} onGo={onGo} known={known} />
          </p>
        )}
        {item.answerSoFar.length > 0 && (
          <div>
            <p className="font-semibold">Your answer so far</p>
            <Markdown lines={item.answerSoFar} onGo={onGo} known={known} />
          </div>
        )}
        {item.missing.length > 0 && (
          <div>
            <p className="font-semibold">Missing to decide</p>
            <Markdown lines={item.missing} onGo={onGo} known={known} />
          </div>
        )}
      </div>
    </details>
  );
}

export function NodeBox(props: NodeBoxProps): React.ReactElement {
  const { node, mode, up, down, preview, pinned, busy, known, titleOf, onGo } = props;
  const headingId = useId();
  const commentId = useId();
  const { text: draft, picture } = props.draft;
  const setDraft = (text: string) => props.onDraft({ text });
  const setPicture = (pic: HeldPicture | null) => props.onDraft({ picture: pic });
  const sendingRef = useRef(false);
  const cannotAdd = busy || (draft.trim() === "" && picture === null);
  const context = node.kind === "context";
  const about = node.ident ?? node.title;
  const groups = [...new Set(node.items.map((i) => i.group ?? ""))];

  return (
    <section
      aria-labelledby={headingId}
      data-testid={`node-box-${mode}`}
      className={cn(
        "flex flex-col gap-4 text-base text-popover-foreground",
        mode === "panel" ? "" : "rounded-2xl border bg-popover p-4 shadow-xl",
        mode === "sheet" && "rounded-b-none border-b-0",
      )}
    >
      <div className="flex flex-col gap-2">
        <div className="min-w-0">
          <div className="mb-1 flex flex-wrap gap-1">
            <Badge variant="outline">{context ? "Read first" : node.kind === "group" ? "Section" : "Decision"}</Badge>
            {/* The copied badge's destructive tint measures 3.98:1 (axe), under
                AA; the solid pair the app's Button uses clears it. */}
            {node.needsYou && (
              <Badge className="bg-destructive text-destructive-foreground">Needs you</Badge>
            )}
            {node.answer.length > 0 && <Badge variant="secondary">Answered</Badge>}
            {pinned && <Badge>Pinned</Badge>}
          </div>
          <h2 id={headingId} className="text-lg leading-snug font-semibold">
            {node.title}
          </h2>
          <p className="mt-1 text-muted-foreground" data-testid="box-counts">
            Whole chain: {up} up · {down} down
          </p>
          {!pinned && (
            <p className="text-muted-foreground">Click the node again to pin it.</p>
          )}
        </div>
        <div className="flex flex-wrap gap-1">
          {pinned ? (
            <Button size="sm" variant="outline" onClick={props.onUnpin}>
              Unpin
            </Button>
          ) : (
            <Button size="sm" variant="outline" onClick={props.onPin} aria-keyshortcuts="P">
              Pin <Kbd>P</Kbd>
            </Button>
          )}
          <Button size="sm" variant="outline" onClick={props.onFullText} aria-expanded={mode === "panel" ? !!props.fullTextOpen : undefined}>
            {props.fullTextOpen ? "Hide full text" : "Open full text"}
          </Button>
          {!pinned && (
            <Button size="sm" variant="ghost" onClick={props.onClose} aria-label="Close the box">
              Close
            </Button>
          )}
          <IntoHylla
            about={about}
            busy={busy}
            onWrite={props.onBuild}
            note={props.draft.build}
            onNote={(change) =>
              props.onDraft(typeof change === "function" ? (now) => ({ build: change(now.build) }) : { build: change })
            }
          />
        </div>
        <NavButtons nav={props.nav} about={about} />
      </div>

      {node.inShort.length > 0 ? (
        <div data-testid="box-in-short">
          <h3 className={SECTION_HEAD}>In short</h3>
          <Markdown lines={node.inShort} onGo={onGo} known={known} />
        </div>
      ) : node.question ? (
        <div>
          <h3 className={SECTION_HEAD}>{node.questionFromMap ? "Question (from the Map)" : "Question"}</h3>
          <p className="leading-relaxed">
            <Inline text={node.question} onGo={onGo} known={known} />
          </p>
        </div>
      ) : (
        node.short &&
        node.kind !== "decision" && (
          <div data-testid="box-in-short">
            <h3 className={SECTION_HEAD}>In short</h3>
            <p className="leading-relaxed">
              <Inline text={node.short} onGo={onGo} known={known} />
            </p>
          </div>
        )
      )}

      {!context && (node.kind === "decision" || node.unblocks.length > 0 || node.needsYou) && (
        <div data-testid="box-unblocks" className="rounded-xl border-2 border-chain/50 p-2">
          <h3 className={SECTION_HEAD}>Answering this unblocks</h3>
          {node.unblocks.length > 0 && <Markdown lines={node.unblocks} onGo={onGo} known={known} />}
          {props.shapes.length > 0 ? (
            <div className="mt-1">
              <p className="text-sm text-muted-foreground">
                {props.shapes.length === 1 ? "The box it shapes:" : `The ${props.shapes.length} boxes it shapes:`}
              </p>
              <ul className="flex flex-col gap-0.5">
                {props.shapes.map((id) => (
                  <li key={id}>
                    <button
                      type="button"
                      onClick={() => onGo(id)}
                      className="rounded text-left leading-snug font-medium text-chain underline underline-offset-2 hover:no-underline focus-visible:outline-2 focus-visible:outline-ring"
                    >
                      {titleOf(id)}
                    </button>
                  </li>
                ))}
              </ul>
            </div>
          ) : (
            node.unblocks.length === 0 && <p className="text-muted-foreground">No other box here waits on this answer.</p>
          )}
        </div>
      )}

      {node.words.length > 0 && (
        <div data-testid="box-words">
          <h3 className={SECTION_HEAD}>Words used</h3>
          <Words words={node.words} onGo={onGo} known={known} />
        </div>
      )}

      {!context && node.options.length > 0 && (
        <div data-testid="box-options">
          <h3 className={SECTION_HEAD}>Options</h3>
          <p className="text-sm text-muted-foreground">
            {mode === "sheet"
              ? "Tap or click an option: what it means, costs and opens. Once more hides it."
              : "Point at an option, or Tab to it: what it means, costs and opens. Click it to see what it would change."}
          </p>
          <ul className="mt-1 flex flex-col gap-1.5">
            {node.options.map((o) => (
              <OptionCard
                key={o.label}
                option={o}
                inline={mode === "sheet"}
                previewing={preview === o.label}
                busy={busy}
                about={about}
                known={known}
                titleOf={titleOf}
                onGo={onGo}
                onPreview={props.onPreview}
                onChoose={props.onChoose}
              />
            ))}
          </ul>
          {node.optionsLeftOut.length > 0 && (
            <p className="mt-1 text-sm text-muted-foreground">
              Also on the Options line, in other words, with no explanation of their own:{" "}
              {node.optionsLeftOut.join(" · ")}
            </p>
          )}
        </div>
      )}

      {!context && (node.recShown.length > 0 || node.why || node.recMore.length > 0 || node.recFallback) && (
        <div data-testid="box-rec" data-rec-from={node.recFrom ?? "none"}>
          <h3 className={SECTION_HEAD}>Recommended</h3>
          {node.recFrom === "map" ? (
            <p className="leading-relaxed">
              <span className="font-semibold">The Map's Rec: </span>
              <Inline text={node.recShown[0]} onGo={onGo} known={known} />
            </p>
          ) : (
            node.recShown.length > 0 && <Markdown lines={node.recShown} onGo={onGo} known={known} />
          )}
          {node.recFallback && node.recShown.length === 0 && (
            <p className="text-muted-foreground" data-testid="box-rec-missing">
              The file's Rec line is not a full sentence. See Full text.
            </p>
          )}
          {node.why && (
            <p className="mt-1 leading-relaxed">
              <span className="font-semibold">Why: </span>
              <Inline text={node.why} onGo={onGo} known={known} />
            </p>
          )}
          {node.recMore.length > 0 && (
            <div className="mt-1">
              <Markdown lines={node.recMore} onGo={onGo} known={known} />
            </div>
          )}
        </div>
      )}

      {context && node.why && (
        <div data-testid="box-rec">
          <h3 className={SECTION_HEAD}>Why it is here</h3>
          <p className="leading-relaxed">
            <Inline text={node.why} onGo={onGo} known={known} />
          </p>
        </div>
      )}

      {(node.answerSoFar.length > 0 || node.answer.length > 0 || node.answerPrompt) && (
        <div data-testid="box-answer">
          <h3 className={SECTION_HEAD}>Your answer so far</h3>
          {node.answerSoFar.length > 0 && <Markdown lines={node.answerSoFar} onGo={onGo} known={known} />}
          {node.answer.length > 0 ? (
            <div className="mt-1">
              <p className="text-sm text-muted-foreground">In YOUR ANSWERS:</p>
              {node.answer.map((a, i) => (
                <p key={i} className="leading-relaxed">
                  <Inline text={a} />
                </p>
              ))}
            </div>
          ) : (
            node.answerSoFar.length === 0 && <p className="text-muted-foreground">None yet.</p>
          )}
          {node.rec.length > 0 && !context && (
            <Button className="mt-1" size="sm" variant="outline" inactive={busy} onClick={() => props.onChoose("ok")}>
              Accept the Rec (writes “ok”)
            </Button>
          )}
        </div>
      )}

      {node.missing.length > 0 && (
        <div data-testid="box-missing" className="rounded-xl border-2 border-dashed border-muted-foreground/50 p-2">
          <h3 className={SECTION_HEAD}>Missing to decide</h3>
          <Markdown lines={node.missing} onGo={onGo} known={known} />
        </div>
      )}

      {context && node.items.length > 0 && (
        <div data-testid="box-items">
          <h3 className={SECTION_HEAD}>What it lists ({node.items.length})</h3>
          {groups.map((g) => (
            <div key={g} className="mt-1 flex flex-col gap-1">
              {g && <p className="text-sm font-semibold text-muted-foreground">{g}</p>}
              {node.items
                .filter((i) => (i.group ?? "") === g)
                .map((item, k) => (
                  <Item key={k} item={item} onGo={onGo} known={known} />
                ))}
            </div>
          ))}
        </div>
      )}

      {props.waits && (
        <div data-testid="box-waits">
          <h3 className={SECTION_HEAD}>Waits (blocked by: not a dependency)</h3>
          <div className="mt-1 flex flex-col gap-1">
            <WaitList label="Waits on" ids={props.waits.on} titleOf={titleOf} onGo={onGo} />
            <WaitList label="Waited on by" ids={props.waits.by} titleOf={titleOf} onGo={onGo} />
          </div>
        </div>
      )}

      {(node.touches.length > 0 || node.touchedBy.length > 0) && (
        <div data-testid="box-touches">
          <h3 className={SECTION_HEAD}>Where it touches another file</h3>
          {node.touches.length > 0 && (
            <TouchList
              label={`Same question in ${props.sourceLabel(node.touches[0].src) || node.touches[0].file}`}
              items={node.touches.map((t) => ({ key: `${t.file}#${t.id}`, name: t.label, title: t.title }))}
              known={known}
              onGo={onGo}
            />
          )}
          {node.touchedBy.length > 0 && (
            <TouchList
              label={`Asked again in ${props.sourceLabel(node.touchedBy[0].src) || node.touchedBy[0].file}`}
              items={node.touchedBy.map((t) => ({ key: `${t.file}#${t.id}`, name: t.label, title: t.title }))}
              known={known}
              onGo={onGo}
            />
          )}
          <p className="mt-1 text-sm text-muted-foreground">Answer once, and say which place counts.</p>
        </div>
      )}

      {mode !== "panel" && node.body.length > 0 && (
        <details data-testid="box-full-text">
          <summary className={cn(SECTION_HEAD, "cursor-pointer rounded focus-visible:outline-2 focus-visible:outline-ring")}>
            Full text
          </summary>
          <div className="mt-2">
            <Markdown lines={node.body} onGo={onGo} known={known} />
          </div>
        </details>
      )}

      {node.comments.length > 0 && (
        <div>
          <h3 className={SECTION_HEAD}>Comments ({node.comments.length})</h3>
          <ul className="flex flex-col gap-1">
            {node.comments.map((c, i) => (
              <li key={i} className="border-l-4 border-chain/60 pl-2 leading-relaxed">
                <span className="text-xs text-muted-foreground">
                  {c.author}, {c.time}
                </span>
                <Markdown lines={c.text.split("\n")} onGo={onGo} known={known} />
              </li>
            ))}
          </ul>
        </div>
      )}

      <form
        className="flex flex-col gap-2"
        onSubmit={(e) => {
          e.preventDefault();
          // Two submits in one tick (a fast double click) see the same state; the ref sees the first.
          if (cannotAdd || sendingRef.current) return;
          sendingRef.current = true;
          const sent = { text: draft, picture };
          void (async () => {
            try {
              let text = draft.trim();
              if (picture) {
                const path = await props.onPicture(picture);
                if (path === null) return;
                text = `${text}${text ? "\n" : ""}![Screenshot](${path})`;
              }
              // `props` is this submit's: the node it was typed for, even if another is open by now.
              if (await props.onComment(text)) props.onDraft((now) => afterSend(now, sent));
            } finally {
              sendingRef.current = false;
            }
          })();
        }}
      >
        <label htmlFor={commentId} className={SECTION_HEAD}>
          Comment on {about}
        </label>
        <Textarea
          id={commentId}
          value={draft}
          onChange={(e) => setDraft(e.target.value)}
          onPaste={(e) => {
            const f = pastedFile(e);
            if (!f) return;
            e.preventDefault();
            holdPicture(f).then(setPicture, (err: unknown) => props.onRefuse(err instanceof Error ? err.message : String(err)));
          }}
          placeholder={`Written under this node in ${node.file || "the md"}. Paste a screenshot here too.`}
          className="border-muted-foreground/50"
        />
        <div className="flex flex-wrap items-center gap-2">
          <Button type="submit" size="sm" inactive={cannotAdd}>
            Add comment
          </Button>
          <PictureAttach
            held={picture}
            busy={busy}
            onHold={setPicture}
            onRefuse={props.onRefuse}
            onDrop={() => setPicture(null)}
            where="the comment"
          />
        </div>
      </form>
    </section>
  );
}
