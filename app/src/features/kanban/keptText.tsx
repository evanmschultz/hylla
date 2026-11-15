import { Button } from "@/components/ui/button";
import { Textarea } from "@/components/ui/textarea";
import {
  fieldDraftKey,
  installedDeviceDrafts,
  readFieldDraftsUnder,
  warnNotKept,
} from "@/lib/fieldDraft";
import type { KanbanEntry, KanbanQuestion, LinkRequest } from "@/lib/hylla";
import {
  type Aside,
  type AsideFrom,
  asidesOf,
  discardAside,
  setAsideKept,
} from "@/lib/setAside";
import { plainWords } from "@/modules/markdown/plainWords";
import { type ReactElement, useMemo, useSyncExternalStore } from "react";
import { AsideLinks, linkTarget } from "./AsideLinks";
import { questionText } from "./board";
import { CopyText } from "./CopyText";
import type { DetailCard } from "./KanbanCardDetail";

/** The surface every kept answer is named under, then its card and question. */
const ANSWER_SURFACE = "board-answer";

/** One open question's answer, kept until it is sent (`fieldDraft.ts`). */
export function answerDraftKey(cardId: string, questionId: string): string {
  return fieldDraftKey(ANSWER_SURFACE, cardId, questionId);
}

/**
 * Whether `text`, kept for `question`, is stranded on it: the question has
 * answers and none of them is this text. An answer of the same words is the
 * text having landed, as a slow send can.
 */
export function strandedOn(question: KanbanQuestion, text: string): boolean {
  if (question.answers.length === 0 || text.trim() === "") return false;
  // A decision's words are the person's comment, under the board's own line.
  return !question.answers.some(
    (a) => (a.settings_decision?.comment ?? a.body).trim() === text.trim(),
  );
}

/**
 * Before a box's words are cleared for `answer`, recorded on `question`:
 * words other than the answer's, as another device's decision has, are set
 * aside under the card and on disk first.
 *
 * @returns whether the box may be cleared: `false` when its words could not
 *   be kept, which is said
 */
export async function asideUnlike(
  cardId: string,
  question: KanbanQuestion,
  answer: KanbanEntry,
  text: string,
): Promise<boolean> {
  if (!strandedOn({ ...question, answers: [answer] }, text)) return true;
  try {
    await setAsideKept(installedDeviceDrafts(), cardId, text, "box-text");
    return true;
  } catch (e) {
    warnNotKept(e);
    return false;
  }
}

/**
 * Text typed for a question and still kept. `headline` is the question's, or
 * `null` when the card no longer holds the question the text was typed for.
 * Whether it reached the desktop is not held: a send that got no reply may
 * have landed, and a question that is gone may have taken an answer first, so
 * nothing shown from this may say the text was not sent.
 */
interface KeptText {
  questionId: string;
  headline: string | null;
  text: string;
  /** Whom the text was sent to, said on a line under it. */
  to?: readonly string[];
  /** What the text linked, said on a line under it. */
  links?: readonly LinkRequest[];
  /** Throws this text away; absent for the list's own `onDiscard` to. */
  discard?: () => void;
}

/** Recipients and links, as the plain lines "Copy my text" copies. */
function asideLines(a: Pick<KeptText, "to" | "links">): string[] {
  return [
    ...(a.to?.length ? [`To: ${a.to.join(", ")}`] : []),
    ...(a.links?.length
      ? [`Links: ${a.links.map(linkTarget).join(", ")}`]
      : []),
  ];
}

/** Where each set-aside text came from, said above it. */
const ASIDE_FROM: Record<AsideFrom, string> = {
  "board-version":
    "The version that was saved on the board, set aside when you kept the text in the box.",
  "box-text":
    "The text that was in the box, set aside when you took the other version.",
  "kept-before-typing":
    "Text kept from before, set aside when you typed here while your drafts were still opening.",
};

function asideLine(from: string): string {
  const known: readonly string[] = Object.keys(ASIDE_FROM);
  return ASIDE_FROM[(known.includes(from) ? from : "box-text") as AsideFrom];
}

const NO_SUBSCRIPTION = () => () => {};

/**
 * Every text set aside from the card `cardId`'s boxes (`setAside.ts`), oldest
 * first, kept up to date as one is set aside or discarded. Empty while the
 * store cannot be read: nothing can be shown then.
 */
export function useAsidesOf(cardId: string | null): KeptText[] {
  const drafts = installedDeviceDrafts();
  const subscribe = useMemo(
    () =>
      drafts === null
        ? NO_SUBSCRIPTION
        : (onChange: () => void) => drafts.subscribeAll(onChange),
    [drafts],
  );
  // A string, so an unchanged list is the same snapshot.
  const listed = useSyncExternalStore(subscribe, () =>
    cardId === null ? "[]" : JSON.stringify(asidesOf(drafts, cardId) ?? []),
  );
  return useMemo(
    () =>
      (JSON.parse(listed) as Aside[]).map((a) => ({
        questionId: a.key,
        headline: asideLine(a.from),
        text: a.text,
        to: a.to,
        links: a.links,
        discard: () => {
          try {
            discardAside(drafts, a.key);
          } catch (e) {
            warnNotKept(e);
          }
        },
      })),
    [drafts, listed],
  );
}

/**
 * Every text kept for a card that its questions do not show as answered:
 * what was typed for an open question, what was left stranded on one that
 * closed with other words, and what was typed for a question the card no
 * longer holds.
 * Read from the device's store, not from the card's questions: a card read
 * while it was being deleted holds no questions, and the text typed for them
 * is kept all the same.
 *
 * @returns `null` when the store could not be read, which is not "nothing
 *   kept"
 */
export function keptOn(card: DetailCard): KeptText[] | null {
  const drafts = readFieldDraftsUnder(fieldDraftKey(ANSWER_SURFACE, card.id));
  if (drafts === null) return null;
  const stored = new Map(
    drafts
      .filter((d) => d.ids.length === 1 && d.text.trim() !== "")
      .map((d) => [d.ids[0], d.text]),
  );
  const asked: KeptText[] = [];
  for (const question of card.questions) {
    const text = stored.get(question.id);
    stored.delete(question.id);
    if (
      text !== undefined &&
      (question.answers.length === 0 || strandedOn(question, text))
    )
      asked.push({
        questionId: question.id,
        // Shown as plain words, never rendered, so a link is its label.
        headline: plainWords(questionText(question).headline),
        text,
      });
  }
  return [
    ...asked,
    ...[...stored].map(([questionId, text]) => ({
      questionId,
      headline: null,
      text,
    })),
  ];
}

/**
 * Kept text no box shows: text whose question the card no longer holds, and
 * text left on a question that closed with other words, unless the pinned
 * box is replying to that question. Text typed for an open question waits in
 * its own draft until that question's Reply brings it back. Empty when the
 * store could not be read: there is then no text to show.
 */
export function keptOutsideTheBox(
  card: DetailCard,
  replyingTo: string | null,
): KeptText[] {
  const closed = new Set(
    card.questions.filter((q) => q.answers.length > 0).map((q) => q.id),
  );
  return (
    keptOn(card)?.filter(
      (k) =>
        k.questionId !== replyingTo &&
        (k.headline === null || closed.has(k.questionId)),
    ) ?? []
  );
}

/**
 * Kept text, each in a box that is read-only and never disabled, so it can
 * be selected and copied by hand where the clipboard refuses.
 *
 * @param onDiscard throws text away, where the text has no `discard` of its
 *   own; without either the list only shows and copies it
 */
export function KeptList({
  kept,
  onDiscard,
}: {
  kept: KeptText[];
  onDiscard?: (questionId: string) => void;
}): ReactElement {
  const orphans = kept.filter((k) => k.headline === null);
  return (
    <ul className="flex flex-col gap-3">
      {kept.map((k) => {
        const lines = asideLines(k);
        return (
          <li key={k.questionId} className="flex flex-col gap-1.5">
            <p className="text-body break-words">
              {k.headline ?? "Its question is no longer shown."}
            </p>
            {/* Links with no words show their lines alone, no empty box. */}
            {(k.text !== "" || lines.length === 0) && (
              <Textarea
                readOnly
                value={k.text}
                aria-label={
                  k.headline !== null
                    ? `Your text for: ${k.headline}`
                    : orphans.length === 1
                      ? "Your kept text"
                      : `Your kept text, ${orphans.indexOf(k) + 1} of ${orphans.length}`
                }
              />
            )}
            {k.to?.length ? (
              <p className="text-body break-words">{lines[0]}</p>
            ) : null}
            {k.links?.length ? <AsideLinks links={k.links} /> : null}
            <div className="flex flex-wrap items-center gap-x-3 gap-y-1">
              <CopyText
                text={[k.text, ...lines].filter((t) => t !== "").join("\n")}
              />
              {(k.discard !== undefined || onDiscard !== undefined) && (
                <Button
                  type="button"
                  variant="ghost"
                  size="touch"
                  onClick={() =>
                    k.discard !== undefined
                      ? k.discard()
                      : onDiscard?.(k.questionId)
                  }
                >
                  Discard my text
                </Button>
              )}
            </div>
          </li>
        );
      })}
    </ul>
  );
}
