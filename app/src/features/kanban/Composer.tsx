/**
 * The one box the person writes on the board with (DL-540 item 3): an
 * answer to a question, a comment on a card, and a new card's Details. Each
 * has the same text box, the same Write and Preview and Markdown keys on the
 * bar above the phone's keyboard (DL-497), the same "+" for files (DL-532),
 * the same list of files waiting to go, the same "To" row of who it goes to
 * (DL-554), and the same Send. What each one sends, and what it says about
 * the send, is its caller's.
 *
 * A box starts as one line, grows with its text to `maxLines`, then scrolls
 * inside. Plain Enter keeps its newline; Ctrl+Enter or ⌘+Enter sends.
 *
 * Pinned under a card's thread it folds away from its label line (DL-564),
 * leaving that line, so the thread gets the room.
 */

import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import {
  DropdownMenu,
  DropdownMenuCheckboxItem,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { FoldBar } from "@/components/ui/fold-bar";
import { More } from "@/components/ui/fold-more";
import { Label } from "@/components/ui/label";
import { RemovableChip } from "@/components/ui/removable-chip";
import { GROW_SHARE, Textarea } from "@/components/ui/textarea";
import { AddFiles } from "@/features/attachments/AddFiles";
import {
  alreadySavedAs,
  type HyllaClient,
  HyllaClientError,
  type KanbanLink,
  type LinkRequest,
  type LinkRequestTarget,
  type SavedAttachment,
} from "@/lib/hylla";
import { useWorkingFolder } from "@/lib/workingFolder";
import { isLinkFailure, neverSent } from "@/mobile/ipc/routes";
import { KEYBOARD_BAR, useKeyboardKeys } from "@/mobile/KeyboardKeysBar";
import type { HeadingLevel } from "@/modules/markdown/MarkdownText";
import { applyMark, type MarkdownMark } from "@/modules/markdown/markdownMarks";
import { PHONE_TAB_BAR } from "@/modules/phoneNav/PhoneTabBar";
import { isPhoneBuild } from "@/modules/settings/settingsSheet";
import { useTap } from "@/modules/terminal/lib/useTap";
import {
  ArrowDown01Icon,
  Cancel01Icon,
  CheckListIcon,
  HeadingIcon,
  LeftToRightListBulletIcon,
  Link01Icon,
  QuoteDownIcon,
  SourceCodeIcon,
  TextBoldIcon,
  TextItalicIcon,
  UserAdd01Icon,
} from "@hugeicons/core-free-icons";
import { HugeiconsIcon, type IconSvgElement } from "@hugeicons/react";
import {
  type ComponentProps,
  type CSSProperties,
  type Dispatch,
  type FormEvent,
  type KeyboardEvent,
  type MouseEvent,
  type ReactElement,
  type ReactNode,
  type Ref,
  type RefObject,
  type SetStateAction,
  useCallback,
  useEffect,
  useId,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import { createPortal, flushSync } from "react-dom";
import { formatSize, LinkMark } from "./Attachments";
import { useBoardNames, useBoardSessions } from "./boardNames";
import { CardText, ShownAsSwitch } from "./CardText";
import { HELD_SEND } from "./heldSend";
import {
  type ComposerLinking,
  LinkPicker,
  linkMarkdown,
  linksInText,
  nextKey,
  opensPicker,
  putInBox,
} from "./LinkPicker";
import { MentionMirror } from "./MentionMirror";
import {
  MentionList,
  mentionMatches,
  mentionOptionId,
  mentionQuery,
  opensMention,
} from "./MentionPicker";
import {
  fromShown,
  mentionWords,
  putMention,
  relinkRestored,
  viewMentions,
} from "./mentionView";

/** Marks every composer, so the card treats typing in any of them alike. */
export const COMPOSER = "[data-composer]";

/**
 * The most lines a comment or reply box grows to; past them its text scrolls
 * inside. Any taller and the box takes the thread it sits under.
 */
export const COMPOSER_MAX_LINES = 6;

/**
 * The least the `[[` picker's list is cut to in a pinned area, px: about two
 * of a phone's rows, so a list squeezed by a short strip still shows that it
 * holds rows and scrolls.
 */
const LINK_LIST_LEAST = 96;

/**
 * What is held at the top of a pinned box's area covers the box scrolled
 * under it, its focus ring too: the ring is drawn outside the box, and a
 * cover only as wide as the box left its sides showing beside the held
 * lines. Its shadow covers the area's top padding (`pt-1` in
 * `KanbanCardDetail`) over it, where a stuck line stops and what scrolls
 * under it showed through.
 */
const HELD_COVERS =
  "-mx-1 bg-card px-1 shadow-[0_-0.25rem_0_var(--color-card)]";

/**
 * A capped refusal's edge: the alert's own border and the room inside it,
 * drawn by a box that does not scroll and clips what does. Its padding keeps
 * the scrolled words clear of the border: scrolled by a box drawing the
 * border itself, they ran on to it, and on the phone past it, every way up.
 * Its focus ring is the scrolling box's, drawn outside the edge, where the
 * clip leaves it whole.
 */
const CAPPED_EDGE =
  "isolate flex shrink-0 flex-col overflow-hidden rounded-2xl border bg-card py-3 has-[[data-composer-alerts]:focus-visible]:outline-2 has-[[data-composer-alerts]:focus-visible]:outline-solid has-[[data-composer-alerts]:focus-visible]:outline-ring";

/**
 * What scrolls inside `CAPPED_EDGE`. The alerts in it give up their edge and
 * the room inside it, which the edge now draws: kept, they drew a second
 * border inside, and their room scrolled away with the words.
 */
const CAPPED_SCROLL =
  "min-h-0 overflow-y-auto overscroll-contain focus-visible:outline-none *:data-[slot=alert]:rounded-none *:data-[slot=alert]:border-0 *:data-[slot=alert]:py-0";

/** A length a computed style gives, px; 0 where it gives none. */
function px(value: string): number {
  return Number.parseFloat(value) || 0;
}

/**
 * What an element's border and padding take on one side, px. A border with
 * no style draws nothing, whatever width is computed for it.
 */
function edgeAt(el: Element | null, side: "Top" | "Bottom"): number {
  if (el === null) return 0;
  const style = getComputedStyle(el);
  const border = ["", "none", "hidden"].includes(style[`border${side}Style`])
    ? 0
    : px(style[`border${side}Width`]);
  return border + px(style[`padding${side}`]);
}

/**
 * How much of `area`'s foot the phone's tab bar is drawn over, px. Where the
 * card runs on under the bar, the area's own height counts room nobody can
 * see, and Send went under the bar. Measured: the bar's height varies with
 * the text size, and it steps aside while a keyboard is up.
 */
export function coveredFoot(area: HTMLElement): number {
  const bar = document.querySelector<HTMLElement>(PHONE_TAB_BAR);
  if (bar === null || bar.offsetHeight === 0) return 0;
  const foot =
    area.getBoundingClientRect().top + area.clientTop + area.clientHeight;
  const covered = foot - bar.getBoundingClientRect().top;
  return Math.max(0, Math.min(covered, area.clientHeight));
}

/**
 * The scroller laid out just before `area`, as the card's thread is before
 * its pinned area, or `null`. A parent drawn as `contents`, as the fieldset
 * that switches the area off, is looked through.
 */
function scrollerBefore(area: HTMLElement): HTMLElement | null {
  let at: Element = area;
  while (
    at.previousElementSibling === null &&
    at.parentElement !== null &&
    getComputedStyle(at.parentElement).display === "contents"
  )
    at = at.parentElement;
  const before = at.previousElementSibling;
  if (!(before instanceof HTMLElement)) return null;
  return ["auto", "scroll"].includes(getComputedStyle(before).overflowY)
    ? before
    : null;
}

/**
 * A `min-height` as resolved for `el`: px, a % of its parent, or `min()`.
 * Its own by default; `value` is one read from it earlier, as the thread's
 * least before it gave way, resolved against its parent as it is now.
 */
function leastHeight(
  el: HTMLElement,
  value: string = getComputedStyle(el).minHeight,
): number {
  const of = (part: string): number => {
    const value = part.trim();
    if (value.endsWith("%"))
      return ((el.parentElement?.clientHeight ?? 0) * px(value)) / 100;
    return px(value);
  };
  const min = /^min\((.*)\)$/.exec(value);
  if (min === null) return of(value);
  return Math.min(...min[1].split(",").map(of));
}

/**
 * How much more height a pinned `area` can take from the thread over it, px:
 * the thread gives way down to its least. The area is as tall as what it
 * holds, so its own height alone says nothing of the room a growing box can
 * have: capped at it, the box could not grow.
 */
export function roomAbove(area: HTMLElement): number {
  const thread = scrollerBefore(area);
  if (thread === null) return 0;
  return Math.max(0, thread.clientHeight - leastHeight(thread));
}

/**
 * Whether a pinned `area` whose thread gave way would still have `need` px
 * once the thread takes its least back: the area keeps what it has and what
 * the thread holds now, less the thread's least (`floor`, its `min-height`
 * read before it gave way). Unknown, it is tried: the thread comes back, and
 * gives way again only if it must.
 */
export function fitsWithThread(
  area: HTMLElement,
  need: number | null,
  floor: string | null,
): boolean {
  const thread = scrollerBefore(area);
  if (need === null || floor === null || thread === null) return true;
  const room =
    area.clientHeight -
    (Number.parseFloat(getComputedStyle(area).paddingTop) || 0) -
    coveredFoot(area);
  return room + thread.clientHeight - leastHeight(thread, floor) >= need;
}

/**
 * The Send row of a pinned box is not drawn while the card leaves the box
 * too little room (`data-card-tight`, `markTightPanel`), nothing in the box
 * has focus and nothing is written in it, as in a short window with the
 * card's header open: there the card's foot cut Send in half. The label,
 * who it goes to and the box show whole. Moving into the box, or to anything
 * in it, brings the row back, and the header folds for the writing where it
 * must (`useCardHeader`). Only an empty box's: its Send cannot be pressed,
 * so the row never goes from under a press, as WebKit moving focus to the
 * card on a press of Send would make it. A menu opened from the box's area,
 * as who it goes to opens, takes focus into the menu but keeps the row: gone,
 * it moved the menu's button and the menu under the press that opened it,
 * and the release picked a name.
 *
 * Decided by the stylesheet, so `markTightPanel` measures with the row in
 * place and the row comes back in the frame focus moves.
 *
 * Never on a phone, known by its tab bar: there the "To" row folds into the
 * label line to leave Send its room (DL-641), and that fold is decided with
 * Send's row drawn. Taken away from an empty box only, the row unfolded and
 * the box looked one way empty and another written in.
 */
const SEND_ROW_AWAY_AT_REST =
  "[html:not(:has([data-phone-tab-bar]))_[data-card-tight]_[data-card-dock]:not(:focus-within):not(:has([aria-haspopup=menu][aria-expanded=true]))_[data-composer-empty]_&]:hidden";

/** The bar's Markdown keys over a composer, in the order they show. */
const MARKDOWN_KEYS: readonly {
  mark: MarkdownMark;
  label: string;
  icon: IconSvgElement;
}[] = [
  { mark: "bold", label: "Bold", icon: TextBoldIcon },
  { mark: "italic", label: "Italic", icon: TextItalicIcon },
  { mark: "heading", label: "Heading", icon: HeadingIcon },
  { mark: "list", label: "List", icon: LeftToRightListBulletIcon },
  { mark: "checkbox", label: "Checkbox", icon: CheckListIcon },
  { mark: "code", label: "Code", icon: SourceCodeIcon },
  { mark: "link", label: "Link", icon: Link01Icon },
  { mark: "quote", label: "Quote", icon: QuoteDownIcon },
];

function setRef<T>(ref: Ref<T> | undefined, value: T | null): void {
  if (typeof ref === "function") ref(value);
  else if (ref != null) (ref as { current: T | null }).current = value;
}

/**
 * Where what is held at the top of a pinned box's area ends, on screen: the
 * label line and the "To" row as drawn now.
 */
export function heldFoot(box: HTMLElement, area: HTMLElement): number {
  const areaTop = area.getBoundingClientRect().top + area.clientTop;
  let foot = areaTop;
  for (const el of box
    .closest(COMPOSER)
    ?.querySelectorAll<HTMLElement>("[data-composer-held]") ?? [])
    if (el.offsetHeight > 0)
      foot = Math.max(foot, el.getBoundingClientRect().bottom);
  return foot;
}

/**
 * Where what is held at the top of a pinned box's area ends once the area
 * scrolls down under it: stuck at the area's top, inside its top padding as
 * the browser keeps a sticky box. Drawn lower now, as a "To" row is under a
 * label line that scrolls away, it rises as the area scrolls, and so does
 * the line under it: the room the line has is counted from where the row
 * stops, not from where it is drawn.
 */
export function stuckHeldFoot(box: HTMLElement, area: HTMLElement): number {
  const areaTop = area.getBoundingClientRect().top + area.clientTop;
  const stuckAt = areaTop + px(getComputedStyle(area).paddingTop);
  let foot = areaTop;
  for (const el of box
    .closest(COMPOSER)
    ?.querySelectorAll<HTMLElement>("[data-composer-held]") ?? [])
    if (el.offsetHeight > 0)
      foot = Math.max(
        foot,
        Math.min(el.getBoundingClientRect().bottom, stuckAt + el.offsetHeight),
      );
  return foot;
}

/**
 * Scrolls `area`, and only `area`, so the box's last line, where the caret
 * is as text is typed, shows clear of what is held over the area's top, and
 * `send` shows under it, moving the area as little as it can. Where both do
 * not fit, the typed line wins.
 *
 * `scrollIntoView` scrolls every box around it as well, and WebKit scrolled
 * the card's thread with it: the thread jumped under the person typing.
 */
export function revealTyping(
  box: HTMLElement,
  send: HTMLElement | null,
  area: HTMLElement,
): void {
  if (box.closest("[data-phone-send-warning]") !== null) return;
  const style = getComputedStyle(box);
  const r = box.getBoundingClientRect();
  const lineHeight = Number.parseFloat(style.lineHeight) || 0;
  const oneLine = lineHeight + edgeAt(box, "Top") + edgeAt(box, "Bottom");
  // A one-line editor needs its whole target, not only its painted caret line.
  const wholeTarget = r.bottom - r.top <= oneLine + 1;
  const lineTop = wholeTarget
    ? r.top
    : r.bottom - (Number.parseFloat(style.paddingBottom) || 0) - lineHeight;
  const foot = Math.max(r.bottom, send?.getBoundingClientRect().bottom ?? 0);
  const top = heldFoot(box, area);
  const bottom =
    area.getBoundingClientRect().top +
    area.clientTop +
    area.clientHeight -
    coveredFoot(area);
  // Down far enough for the foot, never so far the typed line goes under
  // what is held at the top, where it stops as the area scrolls.
  if (foot > bottom)
    area.scrollTop += Math.min(
      foot - bottom,
      lineTop -
        (wholeTarget
          ? Math.max(top, stuckHeldFoot(box, area))
          : stuckHeldFoot(box, area)),
    );
  else if (lineTop < top) area.scrollTop -= top - lineTop;
}

/**
 * Scrolls `area`, and only `area`, so a refusal said over the box, the box it
 * is about and `send` under it all show: the refusal pushes the box down, in
 * a narrow pane past the area's foot. Where they do not all fit, the
 * refusal's words win, the box being right under them, unless the box is
 * being typed in. The refusal shows from its top, with its Dismiss, never
 * under what is held at the area's top.
 *
 * `whole`: the refusal has just come, so its words win even while the box
 * is typed in: they say why nothing went. Yielding to the typed line there
 * can leave the words' top edge under the "To" row.
 */
export function revealRefusal(
  box: HTMLElement,
  said: HTMLElement,
  area: HTMLElement,
  send: HTMLElement | null = null,
  whole = false,
): void {
  // Where what is held ends once it is stuck, as it is after the scroll, not
  // where it is drawn before it. Stuck, it sits inside the area's top
  // padding: the browser keeps a sticky box clear of its scroller's padding.
  const areaTop = area.getBoundingClientRect().top + area.clientTop;
  const stuckAt =
    areaTop + (Number.parseFloat(getComputedStyle(area).paddingTop) || 0);
  const form = box.closest<HTMLElement>(COMPOSER);
  // The form's own gap stays between what is held and the words.
  const gap =
    form === null ? 0 : Number.parseFloat(getComputedStyle(form).rowGap) || 0;
  let top = areaTop;
  for (const el of form?.querySelectorAll<HTMLElement>(
    "[data-composer-held]",
  ) ?? [])
    if (el.offsetHeight > 0)
      top = Math.max(top, stuckAt + el.offsetHeight + gap);
  const bottom = areaTop + area.clientHeight - coveredFoot(area);
  const foot = Math.max(
    box.getBoundingClientRect().bottom,
    send !== null && send.offsetHeight > 0
      ? send.getBoundingClientRect().bottom
      : 0,
  );
  const saidTop = said.getBoundingClientRect().top;
  // While the box is typed in, the line being typed wins instead
  // (`revealTyping`): the words come back only as far as it stays.
  if (saidTop < top)
    area.scrollTop -=
      document.activeElement === box && !whole
        ? Math.max(0, Math.min(top - saidTop, bottom - foot))
        : top - saidTop;
  else if (foot > bottom)
    area.scrollTop += Math.min(foot - bottom, saidTop - top);
  // A revealed editor keeps its whole target clear when Send leaves room.
  const boxRect = box.getBoundingClientRect();
  const clearance = heldFoot(box, area) - boxRect.top;
  const shownFoot = Math.max(
    boxRect.bottom,
    send !== null && send.offsetHeight > 0
      ? send.getBoundingClientRect().bottom
      : 0,
  );
  const oneLine =
    px(getComputedStyle(box).lineHeight) +
    edgeAt(box, "Top") +
    edgeAt(box, "Bottom");
  if (
    boxRect.height <= oneLine + 1 &&
    boxRect.bottom > heldFoot(box, area) &&
    clearance > 0 &&
    bottom > shownFoot
  )
    area.scrollTop -= Math.min(clearance, bottom - shownFoot);
}

/**
 * What each part of a pinned box takes, px, laid out as now. `head` and `row`
 * count the gap under them; `send` is from the box's foot to Send's.
 */
export interface PinnedParts {
  /** The area's height, less its top padding. */
  room: number;
  gap: number;
  /** The label line. */
  head: number;
  /** The "To" row; 0 where it is not shown. */
  row: number;
  /** The refusal's words, whole. */
  said: number;
  /** Its title and Dismiss. */
  saidLeast: number;
  /** The box as tall as its text asks, up to its most lines. */
  box: number;
  /** The box at one line. */
  boxLeast: number;
  send: number;
  /**
   * The area's own padding under its last part. Counted only where all is
   * to show unscrolled: left out there, the area scrolled by it, and the
   * held "To" row covered the top of what is said.
   */
  foot?: number;
}

export interface PinnedFit {
  /** `line`: the "To" row folded into the label line, which is held. */
  held: "both" | "row" | "line" | "none";
  /** The most the refusal's words may take; null where they show whole. */
  saidMax: number | null;
  /** The most the box may take; null where it is as tall as its text asks. */
  boxMax: number | null;
  /** Not even the least of each part fits: the thread above gives way. */
  squeeze: boolean;
}

/**
 * The least of what is said over a pinned box that may show. Something the
 * person must read whole to choose (`whole`, as the draft clash) takes all
 * of its room, so the thread gives way rather than it scrolling in a small
 * box. A refusal keeps its title and Dismiss with a little of what follows,
 * which says what went wrong and that there is more; unmeasured, as much as
 * the "To" row takes.
 */
export function saidLeastOf(m: {
  whole: boolean;
  said: number;
  titleFoot: number;
  edgeTop: number;
  gap: number;
  lastBottom: number;
  edgeBottom: number;
  whoRoom: number;
}): number {
  if (m.whole) return Math.ceil(m.said);
  return Math.ceil(
    m.titleFoot > 0
      ? m.edgeTop + m.titleFoot + m.gap + m.lastBottom + m.edgeBottom
      : m.whoRoom,
  );
}

/** Optional detail yields room to the kept text and send controls first. */
export function detailRoom(p: {
  room: number;
  reserved: number;
  essential: number;
  detail: number;
  least: number;
}): number {
  return Math.min(
    p.detail,
    Math.max(p.least, p.room - p.reserved - p.essential),
  );
}

/**
 * Where a refusal shows in a pinned box, what is held at the area's top, and
 * how much of the refusal and the box shows, so the "To" row, the words, the
 * kept text and Send are all in sight at once.
 *
 * Where they do not all fit whole, the words scroll inside their own box and
 * the box scrolls its text, each kept at least to its least (`saidLeast`,
 * `boxLeast`), the room past that shared between them. Where not even that
 * fits, the thread gives way (`squeeze`), and in an area still too short the
 * "To" row and the words come first: they say who it was for and why nothing
 * went, and the kept text and Send are right under them, a scroll away and
 * brought into view as the box takes focus.
 */
export function fitPinned(p: PinnedParts): PinnedFit {
  const whole = p.row + p.said + p.gap + p.box + p.send + (p.foot ?? 0);
  if (p.room >= p.head + whole)
    return { held: "both", saidMax: null, boxMax: null, squeeze: false };
  if (p.room >= whole)
    return { held: "row", saidMax: null, boxMax: null, squeeze: false };
  const left = p.room - p.row - p.gap - p.send - (p.foot ?? 0);
  if (p.room >= leastUnsqueezed(p)) {
    const extra = left - p.saidLeast - p.boxLeast;
    let box = Math.min(p.box, p.boxLeast + Math.floor(extra / 2));
    const said = Math.min(p.said, left - box);
    box = Math.min(p.box, left - said);
    return {
      held: "row",
      saidMax: said < p.said ? Math.floor(said) : null,
      boxMax: box < p.box ? Math.floor(box) : null,
      squeeze: false,
    };
  }
  if (p.room >= p.row + p.saidLeast) {
    const said = Math.min(p.said, p.room - p.row);
    return {
      held: "row",
      saidMax: said < p.said ? Math.floor(said) : null,
      boxMax: p.boxLeast < p.box ? Math.floor(p.boxLeast) : null,
      squeeze: true,
    };
  }
  return { held: "none", saidMax: null, boxMax: null, squeeze: true };
}

/**
 * The least room in which `fitPinned` asks nothing of the thread: the "To"
 * row, the least of the words and of the box, and Send under them.
 */
export function leastUnsqueezed(p: PinnedParts): number {
  return p.row + p.gap + p.send + (p.foot ?? 0) + p.saidLeast + p.boxLeast;
}

/** The editor's share after the held controls and all following content. */
export function pinnedBoxRoom(p: {
  room: number;
  held: number;
  gap: number;
  foot: number;
  send: number;
  boxLeast: number;
}): number {
  return Math.max(
    p.boxLeast,
    Math.floor(p.room - p.held - p.gap - p.send - p.foot),
  );
}

/** How long a window keeps one size before it counts as resized. */
const RESIZE_SETTLE_MS = 200;

/**
 * From the foot of a form's box to the foot of the last part laid out under
 * it: what lies between, as files waiting to go, the row Send is on, and
 * what is said under Send, as why it is held. All of it must show under the
 * box with a refusal over it: left out, the area scrolled to show it, and
 * the held "To" row covered the refusal. The row, not Send alone: where
 * files go wraps to two lines beside Send on a phone, and its second went
 * under the tab bar. A part taken out of the flow, as words kept for a
 * screen reader alone, takes no room. 0 where Send is not drawn.
 */
function sendFoot(form: HTMLElement, gap: number): number {
  const body = form.querySelector<HTMLElement>("[data-composer-body]");
  const send = body?.querySelector<HTMLElement>('button[type="submit"]');
  if (body == null || send == null || send.offsetHeight === 0) return 0;
  let foot = 0;
  let past = false;
  let sendIn = false;
  for (const part of body.children) {
    if (!(part instanceof HTMLElement)) continue;
    if (part.matches("[data-composer-box]")) {
      past = true;
      continue;
    }
    if (!past || part.offsetHeight === 0) continue;
    if (part.contains(send)) sendIn = true;
    else if (OUT_OF_FLOW.has(getComputedStyle(part).position)) continue;
    foot += gap + part.offsetHeight;
  }
  return sendIn ? foot : 0;
}

/** Positions that take a part out of the flow, so it takes no room. */
const OUT_OF_FLOW = new Set(["absolute", "fixed"]);

/**
 * How far the foot of the row Send is on lies below `shown`'s, the box or
 * its preview, as drawn now, px; 0 where either is not drawn. Measured, not
 * summed: sideways over a phone's keyboard Send stands beside the box
 * (`phoneInputs.css`) and takes nothing under it.
 */
export function sendBelow(
  shown: HTMLElement | null,
  form: HTMLElement,
): number {
  const send = form.querySelector<HTMLElement>(
    '[data-composer-body] button[type="submit"]',
  );
  if (shown == null || send == null) return 0;
  if (shown.offsetHeight === 0 || send.offsetHeight === 0) return 0;
  const row = send.closest<HTMLElement>("[data-composer-send-row]") ?? send;
  return Math.max(
    0,
    Math.max(
      row.getBoundingClientRect().bottom,
      form
        .querySelector<HTMLElement>("[data-composer-body]")
        ?.getBoundingClientRect().bottom ?? 0,
    ) - shown.getBoundingClientRect().bottom,
  );
}

/**
 * Focus a text box with the caret after its text: a kept draft is carried on
 * from where it stopped, and WebKit would put the caret before its first word.
 */
export function focusComposerBox(box: HTMLTextAreaElement): void {
  box.focus();
  const end = box.value.length;
  box.setSelectionRange(end, end);
}

/**
 * A key for one card or comment a composer sends, kept until it is saved:
 * the desktop refuses the same key twice, so a send that got no reply can be
 * sent again and is never saved twice.
 */
export function newKey(): string {
  const b = new Uint8Array(16);
  crypto.getRandomValues(b);
  // A version 4 UUID, the shape every other card key has.
  b[6] = (b[6] & 0x0f) | 0x40;
  b[8] = (b[8] & 0x3f) | 0x80;
  const h = Array.from(b, (x) => x.toString(16).padStart(2, "0")).join("");
  return `${h.slice(0, 8)}-${h.slice(8, 12)}-${h.slice(12, 16)}-${h.slice(16, 20)}-${h.slice(20)}`;
}

/** Why a send did not land, or that nobody can tell. */
export interface SendFailure {
  /** The desktop's words, or what went wrong on the way. */
  message: string;
  /** The full text behind "More". */
  detail?: string;
  /** No reply came, so it may have been saved. */
  unsure: boolean;
  /**
   * The desktop refused the key because it already holds this node. Whether
   * that means this content was saved only the sender can tell.
   */
  savedAs?: string;
  retryRefused?: string;
}

export function sendFailure(err: unknown): SendFailure {
  if (err instanceof HyllaClientError) {
    const detail = err.body?.detail;
    const unsure =
      err.beforeSend !== true &&
      !neverSent(err.cause) &&
      (err.timeoutMs !== undefined ||
        err.kind === "network" ||
        err.kind === "decode" ||
        isLinkFailure(err.cause));
    const savedAs = alreadySavedAs(err);
    return {
      message: err.message,
      ...(typeof detail === "string" ? { detail } : {}),
      unsure,
      ...(savedAs !== null ? { savedAs } : {}),
    };
  }
  return {
    message: err instanceof Error ? err.message : String(err),
    unsure: false,
  };
}

/**
 * A send that did not land, over the box whose text is kept. `what` names
 * what was sent: "Comment", "Card". `kept` says what is still there to send
 * again, where more than the text is.
 */
export function scrollSafetyLine(e: KeyboardEvent<HTMLElement>): void {
  const region = e.currentTarget;
  if (
    e.target !== region ||
    e.defaultPrevented ||
    e.nativeEvent.isComposing ||
    e.altKey ||
    e.ctrlKey ||
    e.metaKey ||
    e.shiftKey ||
    (e.key !== "ArrowDown" && e.key !== "ArrowUp") ||
    region.scrollHeight <= region.clientHeight
  )
    return;
  const line = px(getComputedStyle(region).lineHeight);
  if (line <= 0) return;
  e.preventDefault();
  region.scrollTop = Math.max(
    0,
    Math.min(
      region.scrollHeight - region.clientHeight,
      region.scrollTop + (e.key === "ArrowDown" ? line : -line),
    ),
  );
}

export function SendRefused({
  what,
  failure,
  onDismiss,
  kept = "Your text is kept.",
}: {
  what: string;
  failure: SendFailure;
  onDismiss: () => void;
  kept?: string;
}): ReactElement {
  const more = failure.unsure
    ? [...new Set([failure.message, failure.detail].filter(Boolean))].join(
        "\n",
      ) || undefined
    : failure.detail;
  const dismissTap = useTap(onDismiss);
  return (
    <Alert
      variant="destructive"
      data-tone="error"
      data-composer-whole={failure.unsure ? "" : undefined}
      data-composer-uncertain={failure.unsure ? "" : undefined}
      className="flex flex-col gap-0.5"
    >
      {/* Dismiss beside the title only, so the words below take the alert's
          whole width rather than a narrow column beside the button. */}
      <div className="flex items-center gap-2">
        <AlertTitle className="flex-1">
          {failure.unsure ? "No reply yet" : `${what} not saved`}
        </AlertTitle>
        <Button
          type="button"
          variant="ghost"
          size="icon-touch"
          aria-label="Dismiss this error"
          className="-my-2 -mr-2 shrink-0"
          // As the refused file's does (`AddFiles`): the press keeps focus in
          // the box being typed in, so the phone's keyboard stays, and a tap
          // iOS ends with no click still dismisses it, once.
          onMouseDown={(e) => e.preventDefault()}
          {...dismissTap}
        >
          <HugeiconsIcon icon={Cancel01Icon} strokeWidth={2} />
        </Button>
      </div>
      <section
        data-composer-safety={failure.unsure ? "" : undefined}
        aria-label={
          failure.unsure ? "Send safety guidance; scroll for more" : undefined
        }
        // biome-ignore lint/a11y/noNoninteractiveTabindex: a scrolling region must take keyboard focus to scroll
        tabIndex={failure.unsure ? 0 : undefined}
        onKeyDown={failure.unsure ? scrollSafetyLine : undefined}
        style={
          failure.unsure
            ? { maxHeight: "var(--composer-safety-room)" }
            : undefined
        }
        className={
          failure.unsure
            ? "min-h-0 min-w-0 overflow-y-auto overscroll-contain border-b border-dashed border-current focus-visible:outline-2 focus-visible:outline-ring"
            : "min-w-0"
        }
      >
        <AlertDescription>
          {failure.unsure ? (
            <>
              {failure.retryRefused !== undefined ? (
                <>
                  <span
                    data-composer-first-safety=""
                    data-composer-long-reason=""
                  >
                    Retry refused: {failure.retryRefused}
                  </span>
                  <br />
                  Earlier try may be saved. Check before editing.
                </>
              ) : (
                <>
                  <span data-composer-first-safety="">
                    Edit first: both may be saved.
                  </span>
                  <br />
                  Retry unchanged: saved once.
                </>
              )}
            </>
          ) : (
            <>
              {failure.message}
              <br />
              {kept}
            </>
          )}
          {more !== undefined && (
            <More title="More">
              {failure.unsure ? (
                <section
                  aria-label="Send confirmation details"
                  data-composer-detail=""
                  // biome-ignore lint/a11y/noNoninteractiveTabindex: a scrolling region must take keyboard focus to scroll
                  tabIndex={0}
                  className="max-h-24 overflow-y-auto overscroll-contain focus-visible:outline-2 focus-visible:outline-ring"
                >
                  {kept}
                  <br />
                  {more}
                </section>
              ) : (
                more
              )}
            </More>
          )}
        </AlertDescription>
      </section>
      {failure.unsure && (
        <span
          data-composer-scroll-cue=""
          hidden
          className="text-small text-muted-foreground"
        >
          Scroll for more
        </span>
      )}
    </Alert>
  );
}

/**
 * Who a composer's text goes to (DL-554, DL-681): picked in the "To" row, or
 * with "@" in the box. Nothing is read out of the text.
 */
export interface ComposerRecipients {
  /** Who it goes to now, in the order picked. */
  picked: readonly string[];
  /** Everyone who may be picked, in the order offered. */
  choices: readonly string[];
  onChange: (picked: string[]) => void;
  /**
   * Send does not wait for a pick: a private draft is the author's own and
   * may be made or continued addressed to no one (DL-738 item 4).
   */
  optional?: boolean;
  /**
   * Said under the "To" row: where what is picked does not decide who gets
   * it, as in a private column, whose card reaches no one until moved out.
   */
  note?: string;
}

/** A composer with no "To" row still calls the picker's hooks. */
const NO_RECIPIENTS: ComposerRecipients = {
  picked: [],
  choices: [],
  onChange: () => {},
};

const NO_NAMES: readonly string[] = [];

/** A draft's mentions, as its preview draws them. */
function draftMentions(linking: ComposerLinking | undefined): KanbanLink[] {
  return (linking?.links ?? []).flatMap((l): KanbanLink[] =>
    l.target.kind === "person"
      ? [
          {
            key: l.key,
            target: {
              kind: "person",
              id: l.target.id ?? "",
              name: l.target.name,
            },
          },
        ]
      : [],
  );
}

/**
 * `text` with each mention `links` holds of a name in `names` back to plain
 * words, and the links that are left: a name taken off "To" is no longer
 * mentioned, so no highlight stands for someone it does not go to.
 */
export function unmention(
  text: string,
  links: readonly LinkRequest[],
  names: readonly string[],
): { text: string; links: LinkRequest[] } {
  let out = text;
  const kept: LinkRequest[] = [];
  for (const link of links) {
    const t = link.target;
    if (t.kind !== "person" || !names.includes(t.name)) {
      kept.push(link);
      continue;
    }
    const end = `](./ref/${link.key})`;
    const at = out.indexOf(end);
    const open = at < 0 ? -1 : out.lastIndexOf("[", at);
    if (open >= 0)
      out =
        out.slice(0, open) +
        out.slice(open + 1, at) +
        out.slice(at + end.length);
  }
  return { text: out, links: kept };
}

/**
 * Says, beside the "To" row, why Send waits when no one is picked, and the
 * other way to pick (DL-681 item 1).
 */
export const PICK_RECIPIENT = "Pick who gets this, or type @ to pick a name.";

/** Every name, in words: "a", "a and b", "a, b and c". */
export function namesInWords(names: readonly string[]): string {
  if (names.length < 2) return names.join("");
  return `${names.slice(0, -1).join(", ")} and ${names[names.length - 1]}`;
}

/** Who a composer's text goes to, every name, in one sentence. */
function toWords(picked: readonly string[]): string {
  return picked.length === 0 ? PICK_RECIPIENT : `To ${namesInWords(picked)}`;
}

/** What follows the first name where the rest are behind one press. */
export function andMore(picked: readonly string[]): string {
  return picked.length < 2 ? "" : ` and ${picked.length - 1} more`;
}

/**
 * Whether a row's items run onto a second line: an item starts below the
 * first one's bottom. Items of a line can differ in height, so their tops
 * alone cannot say.
 */
export function wrapsLines(items: readonly HTMLElement[]): boolean {
  const first = items[0];
  // Not laid out, as while hidden: nothing can be said to wrap.
  if (first === undefined || first.offsetHeight === 0) return false;
  const firstBottom = first.offsetTop + first.offsetHeight;
  return items.some((el) => el !== first && el.offsetTop >= firstBottom);
}

/** How long the rest of a press may still come: past WebKit's double-tap wait. */
const PRESS_REST_MS = 1000;

/** What ends a press's rest: the next press or key. */
const ENDS = ["pointerdown", "keydown"] as const;

/**
 * Keeps the rest of a press already stopped as it went down, its lift and
 * the click after, from everything on the page: the press shut a list, and
 * what lies under it must not act. `onLift` runs as a finger lifts, where iOS
 * still lets focus raise the keyboard. Ends at the click, at the next press
 * or key, at a cancelled press, as a scroll is, or once no click can still
 * come: a key's click, or a later press's, is never taken.
 */
function swallowPress(finger: boolean, onLift: () => void): void {
  const stop = (e: Event): void => {
    e.stopPropagation();
    if (e.cancelable) e.preventDefault();
  };
  const lift = (e: Event): void => {
    stop(e);
    if (finger) onLift();
  };
  const click = (e: Event): void => {
    stop(e);
    end();
  };
  const kinds: [string, (e: Event) => void][] = [
    ["pointerup", stop],
    ["mousedown", stop],
    ["mouseup", stop],
    ["touchend", lift],
    ["click", click],
  ];
  let next = 0;
  const end = (): void => {
    window.clearTimeout(timer);
    window.clearTimeout(next);
    for (const [kind, on] of kinds)
      document.removeEventListener(kind, on, true);
    for (const kind of ENDS) document.removeEventListener(kind, end, true);
    document.removeEventListener("pointercancel", end, true);
  };
  for (const [kind, on] of kinds) document.addEventListener(kind, on, true);
  // Added once this press is over, so only the next one ends it.
  next = window.setTimeout(() => {
    for (const kind of ENDS) document.addEventListener(kind, end, true);
  }, 0);
  document.addEventListener("pointercancel", end, true);
  const timer = window.setTimeout(end, PRESS_REST_MS);
}

/**
 * A menu a press outside only shuts: what is under the press never hears
 * it, its lift or its click, so a tap meant to shut the list never acts on
 * the page beneath, as it folded the card's thread on the phone. Heard
 * before the page's own handlers, while the list is open. Each opens and
 * shuts on its own, as a second one drawn hidden for a narrower layout must
 * not open with it.
 */
function OutsideOnlyShuts({
  trigger,
  onOpenChange,
  onPressOutside,
  contentRef,
  children,
  ...content
}: {
  trigger: ReactElement;
  onOpenChange: (open: boolean) => void;
  /** A press outside shut it; `touch` where a finger or pen made it. */
  onPressOutside: (touch: boolean) => void;
  contentRef: RefObject<HTMLDivElement | null>;
} & Omit<ComponentProps<typeof DropdownMenuContent>, "ref">): ReactElement {
  const [open, setOpen] = useState(false);
  const list = useRef<HTMLDivElement | null>(null);
  const change = (next: boolean): void => {
    setOpen(next);
    onOpenChange(next);
  };
  const latest = useRef({ change, onPressOutside });
  latest.current = { change, onPressOutside };
  useEffect(() => {
    if (!open) return;
    const onDown = (e: PointerEvent): void => {
      const at = e.target;
      const shown = list.current;
      if (!(at instanceof Node) || shown === null || shown.contains(at)) return;
      // Its own button opens and shuts it as it always does.
      if (
        at instanceof Element &&
        shown.id !== "" &&
        at.closest(`[aria-controls="${CSS.escape(shown.id)}"]`) !== null
      )
        return;
      e.stopPropagation();
      if (e.cancelable) e.preventDefault();
      latest.current.onPressOutside(
        e.pointerType === "touch" || e.pointerType === "pen",
      );
      latest.current.change(false);
    };
    document.addEventListener("pointerdown", onDown, true);
    return () => document.removeEventListener("pointerdown", onDown, true);
  }, [open]);
  return (
    <DropdownMenu modal={false} open={open} onOpenChange={change}>
      <DropdownMenuTrigger asChild>{trigger}</DropdownMenuTrigger>
      <DropdownMenuContent
        ref={(el) => {
          // Cleared only where it still names this list, not another's.
          if (el !== null || contentRef.current === list.current)
            contentRef.current = el;
          list.current = el;
        }}
        {...content}
      >
        {children}
      </DropdownMenuContent>
    </DropdownMenu>
  );
}

/**
 * The list of who gets it, opened from the "To" row or from the box's label
 * line where that row is folded into it (DL-641): one list, so the label
 * line keeps every action the row has. `menu` wraps the button that opens
 * it, the list lined up with the button's `edge` that stays put as the names
 * on it change; `said` is what taking a session off the list said, shown
 * under the row or the line.
 */
interface ToPicker {
  menu: (trigger: ReactElement, edge?: "start" | "end") => ReactElement;
  said: ReactNode;
  /** The list is open: the box's area is measured again as it opens or shuts. */
  open: boolean;
}

function useToPicker(
  recipients: ComposerRecipients,
  box: RefObject<HTMLTextAreaElement | null>,
): ToPicker {
  const { picked, choices, onChange } = recipients;
  // The list was opened from writing in the box: shut, by Escape or a press
  // outside it, focus goes back there, and the text goes on from where it
  // stopped. Opened from its button by a key, it goes back to the button.
  const fromBox = useRef(false);
  // What outside the list shut it: a finger's tap, any other press or focus
  // moving out, or nothing, as Escape. After either press Radix gives its
  // button no focus: focus is where the press put it, or the box's.
  const outside = useRef<"none" | "press" | "touch">("none");
  const content = useRef<HTMLDivElement | null>(null);
  // Who was picked as the list opened.
  const [pickedAtOpen, setPickedAtOpen] = useState<readonly string[]>([]);
  // A name picked by a button stays offered, so it can be taken off here too,
  // and stays until the list shuts once it is: gone from under the press, a
  // keyboard's focus would go with it, and a slip could not be put back.
  const offered = [
    ...choices,
    ...[...pickedAtOpen, ...picked].filter(
      (n, i, all) => !choices.includes(n) && all.indexOf(n) === i,
    ),
  ];
  const board = useBoardSessions();
  // Only a session can be taken off the list: the person, the defaults and
  // the card's writers are no session to forget.
  const removable =
    board === null ? [] : offered.filter((n) => board.sessions.includes(n));
  const [said, setSaid] = useState<{ error: boolean; text: string } | null>(
    null,
  );
  const takeOff = (name: string): void => {
    if (board === null) return;
    setSaid(null);
    board.remove(name).then(
      () =>
        setSaid({
          error: false,
          text: `Took ${name} off the list. It comes back when it connects again.`,
        }),
      // The desktop's own words name the session and say what to do.
      (e: unknown) =>
        setSaid({
          error: true,
          text:
            e instanceof HyllaClientError && e.body !== undefined
              ? e.body.error
              : e instanceof Error
                ? e.message
                : String(e),
        }),
    );
  };

  // The same list turns to the sessions to take off, in place: a second list
  // beside it would run off a phone's screen.
  const [removing, setRemoving] = useState(false);
  const [open, setOpen] = useState(false);
  const firstSession = useRef<HTMLDivElement | null>(null);
  const removeEntry = useRef<HTMLDivElement | null>(null);
  const [turned, setTurned] = useState(0);
  // Focus follows the turn, so a keyboard keeps its place in the list.
  // biome-ignore lint/correctness/useExhaustiveDependencies: runs on each turn of the list.
  useEffect(() => {
    if (turned === 0) return;
    (removing ? firstSession : removeEntry).current?.focus();
  }, [turned]);
  const turn = (to: boolean) => {
    setRemoving(to);
    setTurned((n) => n + 1);
  };
  const onOpenChange = (next: boolean): void => {
    // A press opens the list before it could move focus: the box still has
    // it here when the list is opened from writing.
    if (next) {
      fromBox.current =
        box.current !== null && document.activeElement === box.current;
      outside.current = "none";
    }
    setOpen(next);
    setPickedAtOpen(next ? picked : []);
    if (!next) setRemoving(false);
  };
  // Focus is in no place of its own: on the page, or in the list going away.
  const nowhere = (): boolean => {
    const at = document.activeElement;
    return (
      at === null ||
      at === document.body ||
      !at.isConnected ||
      content.current?.contains(at) === true
    );
  };
  // Given back while the key or the finger that shut the list is still being
  // handled where it can be: iOS raises the keyboard only for focus given
  // then, and a box given focus later drew its ring with no keyboard and
  // took no typing.
  const giveBack = (): void => {
    const b = box.current;
    if (b?.isConnected && !b.hidden && nowhere()) focusComposerBox(b);
  };
  const backToBox = (): void => {
    if (fromBox.current) giveBack();
  };
  // A press outside the list: it shuts, and the finger's lift gives focus
  // back to the box where the list was opened from writing.
  const pressedOutside = (touch: boolean): void => {
    outside.current = touch ? "touch" : "press";
    swallowPress(touch && fromBox.current, giveBack);
  };
  const menu = (trigger: ReactElement, edge: "start" | "end" = "start") => (
    <OutsideOnlyShuts
      onOpenChange={onOpenChange}
      onPressOutside={pressedOutside}
      trigger={trigger}
      contentRef={content}
      align={edge}
      className="w-auto"
      onEscapeKeyDown={backToBox}
      onInteractOutside={() => {
        if (outside.current === "none") outside.current = "press";
      }}
      onCloseAutoFocus={(e) => {
        const how = outside.current;
        const back = fromBox.current;
        fromBox.current = false;
        outside.current = "none";
        // Never to the list's button after a press outside: focus is where
        // the press left it, or the box's. Nor from writing at all: shut
        // from inside, as by Escape, it goes back to the box.
        if (how !== "none" || back) e.preventDefault();
        // A finger's tap gives it back as it lifts, not now: iOS would
        // draw the box focused with no keyboard.
        if (back && how !== "touch") giveBack();
      }}
    >
      {removing ? (
        <>
          <DropdownMenuLabel>Take off the list</DropdownMenuLabel>
          {removable.map((name, i) => (
            <DropdownMenuItem
              key={name}
              ref={i === 0 ? firstSession : undefined}
              data-session-remove={name}
              aria-label={`Take ${name} off the list`}
              onSelect={() => takeOff(name)}
            >
              {name}
            </DropdownMenuItem>
          ))}
          <DropdownMenuSeparator />
          <DropdownMenuItem
            data-session-remove-back=""
            onSelect={(e) => {
              e.preventDefault();
              turn(false);
            }}
          >
            Back to who gets this
          </DropdownMenuItem>
        </>
      ) : (
        <>
          {offered.map((name) => (
            <DropdownMenuCheckboxItem
              key={name}
              checked={picked.includes(name)}
              // Stays open, so several can be picked in one go.
              onSelect={(e) => e.preventDefault()}
              onCheckedChange={(on) =>
                onChange(
                  on === true
                    ? [...picked.filter((n) => n !== name), name]
                    : picked.filter((n) => n !== name),
                )
              }
            >
              {name}
            </DropdownMenuCheckboxItem>
          ))}
          {/* One entry the sessions wait behind, so each name is listed
                once however many sessions there are. */}
          {removable.length > 0 && (
            <>
              <DropdownMenuSeparator />
              <DropdownMenuItem
                ref={removeEntry}
                data-session-remove-open=""
                onSelect={(e) => {
                  e.preventDefault();
                  turn(true);
                }}
              >
                Take a session off the list…
              </DropdownMenuItem>
            </>
          )}
        </>
      )}
    </OutsideOnlyShuts>
  );

  return {
    menu,
    open,
    said:
      said === null ? null : said.error ? (
        <p
          role="alert"
          data-tone="error"
          data-testid="composer-session-said"
          className="text-body text-destructive"
        >
          {said.text}
        </p>
      ) : (
        <p
          role="status"
          data-testid="composer-session-said"
          className="text-body text-muted-foreground"
        >
          {said.text}
        </p>
      ),
  };
}

/**
 * The "To" row: each recipient a chip that takes them off, and "Add", which
 * offers everyone who may be picked with a tick by each one picked.
 *
 * A pinned row that cannot fit its chips keeps the whole names in a scrolling
 * region, so recipients never take the editor's and Send's protected room.
 */
function ToRow({
  recipients,
  picker,
  disabled,
  oneLine,
  summaryOwns = false,
  namesMax,
}: {
  recipients: ComposerRecipients;
  picker: ToPicker;
  disabled: boolean;
  oneLine: boolean;
  summaryOwns?: boolean;
  /**
   * The room the pinned fit leaves the folded names: `null`, all of them;
   * omitted, one line until it is measured. Never under one line.
   */
  namesMax?: number | null;
}): ReactElement {
  const toId = useId();
  const noteId = useId();
  const { picked, onChange, note } = recipients;
  const { menu } = picker;

  // Folded for this set of names only: a new set is tried in full first.
  const names = picked.join("\n");
  const [foldedFor, setFoldedFor] = useState<string | null>(null);
  const folded = oneLine && picked.length > 0 && foldedFor === names;
  const row = useRef<HTMLFieldSetElement | null>(null);
  const label = useRef<HTMLSpanElement | null>(null);
  const [labelHeight, setLabelHeight] = useState<number | null>(null);
  useLayoutEffect(() => {
    const el = label.current;
    if (el === null) return;
    const measure = () =>
      setLabelHeight(el.offsetHeight > 0 ? el.offsetHeight : null);
    measure();
    if (typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(measure);
    observer.observe(el);
    return () => observer.disconnect();
  }, []);
  const items = useRef<HTMLDivElement | null>(null);
  // The row's width the chips took on one line, when they last did not fit.
  const needs = useRef(0);
  const [, remeasure] = useState(0);
  // Every render, before paint: a fold or unfold never shows for a frame.
  useLayoutEffect(() => {
    if (!oneLine || folded || picked.length === 0) return;
    const r = row.current;
    const l = label.current;
    const list = items.current;
    if (r === null || l === null || list === null) return;
    const shown = [...list.children] as HTMLElement[];
    if (!wrapsLines(shown)) return;
    const gap = (el: Element) =>
      Number.parseFloat(getComputedStyle(el).columnGap) || 0;
    const width =
      l.offsetWidth +
      gap(r) +
      shown.reduce((sum, el) => sum + el.offsetWidth, 0) +
      gap(list) * (shown.length - 1);
    // It did not fit at this width, whatever the sum says: never unfold back
    // into a row that wraps again.
    needs.current = Math.max(Math.ceil(width), r.clientWidth + 1);
    setFoldedFor(names);
  });
  useLayoutEffect(() => {
    const r = row.current;
    if (!oneLine || r === null || typeof ResizeObserver === "undefined") return;
    // Only a new visible width can change whether these names fit. A row
    // hidden for the picker must not render the composer inside its resize.
    let width = r.clientWidth;
    const observer = new ResizeObserver(() => {
      const nextWidth = r.clientWidth;
      if (nextWidth === 0 || nextWidth === width) return;
      width = nextWidth;
      if (r.dataset.composerToFolded === undefined) remeasure((n) => n + 1);
      else if (r.clientWidth >= needs.current) setFoldedFor(null);
    });
    observer.observe(r);
    return () => observer.disconnect();
  }, [oneLine]);

  return (
    <>
      {/* Named by its visible "To" rather than a legend, which a flex row
        cannot lay out beside the chips. Every name is on the row itself,
        shown or folded, for whoever needs to read who it goes to. */}
      <fieldset
        ref={row}
        aria-labelledby={toId}
        aria-describedby={note === undefined ? undefined : noteId}
        data-composer-to=""
        data-composer-to-folded={folded ? "" : undefined}
        data-recipients={JSON.stringify(picked)}
        data-testid="composer-to"
        className="m-0 flex min-w-0 items-start gap-2 border-0 p-0"
      >
        {/* The height of a chip, so "To" sits level with the first one. */}
        <span
          ref={label}
          id={toId}
          className="flex h-(--touch-target) shrink-0 items-center text-label"
        >
          To
        </span>
        {summaryOwns ? null : folded ? (
          <ToLine
            recipients={recipients}
            picker={picker}
            disabled={disabled}
            maxHeight={
              namesMax === undefined
                ? labelHeight
                : namesMax === null
                  ? null
                  : Math.max(labelHeight ?? 0, namesMax)
            }
          />
        ) : (
          // Its own wrapping list beside "To", so a second line starts under
          // the first chip, never under "To".
          <div
            ref={items}
            className="flex min-w-0 flex-1 flex-wrap items-center gap-2"
          >
            {/* In the list's own flow, so "Add" follows the last chip rather
              than taking a line of its own on a phone. */}
            {picked.map((name) => (
              <RemovableChip
                key={name}
                data-recipient={name}
                removeLabel={`Remove ${name}`}
                disabled={disabled}
                onRemove={() => onChange(picked.filter((n) => n !== name))}
              >
                {name}
              </RemovableChip>
            ))}
            {menu(
              <Button
                type="button"
                variant="outline"
                size="touch"
                disabled={disabled}
                aria-label="Add recipient"
                data-testid="composer-to-add"
              >
                <HugeiconsIcon icon={UserAdd01Icon} aria-hidden="true" />
                Add
              </Button>,
            )}
            {picked.length === 0 && (
              <p data-testid="composer-to-none" className="text-body">
                {PICK_RECIPIENT}
              </p>
            )}
          </div>
        )}
      </fieldset>
      {note !== undefined && (
        <p
          id={noteId}
          data-testid="composer-to-note"
          className="text-small text-muted-foreground"
        >
          {note}
        </p>
      )}
      {picker.said}
    </>
  );
}

/**
 * The most letters of the first name a folded "To" keeps in sight, however
 * narrow the line: enough to tell one name from another, and few enough that
 * "To:", they and "+n" fit the line of the smallest window, 420 px wide with
 * the sidebar open. A shorter name keeps all of it.
 */
export const FIRST_NAME_LEAST = 6;

/**
 * How the first name on a folded "To" gives way to a narrow line. A name of
 * `FIRST_NAME_LEAST` letters or fewer never does: a least wider than the name
 * would leave a gap after it. A longer one is cut short, never narrower than
 * that many letters, in `ch`, with half a `ch` over for letters wider than
 * the digit a `ch` is: with no least, the button's other words keep their
 * width and the name alone gives way, down to nothing, "To: … +1".
 */
function firstNameFit(name: string): {
  className: string;
  style?: CSSProperties;
} {
  if ([...name].length <= FIRST_NAME_LEAST)
    return { className: "shrink-0 whitespace-pre" };
  return {
    // A button centres its words: cut short, they start where the name does.
    className: "truncate text-left",
    style: { minWidth: `${FIRST_NAME_LEAST + 0.5}ch` },
  };
}

/**
 * Whether a first name held to its least (`firstNameFit`) is drawn no wider
 * than that least, so the least, not the name, decides its width and leaves a
 * gap before "+n". `scrollWidth` is the name's whole width, cut short or not,
 * and never less than the least it is drawn at; whole pixels; 0 where nothing
 * is laid out, as while it is hidden.
 */
function drawnNoWiderThanLeast(el: HTMLElement): boolean {
  const least = px(getComputedStyle(el).minWidth);
  return least > 0 && el.scrollWidth > 0 && el.scrollWidth <= Math.ceil(least);
}

/**
 * What a folded "To" says: the first name and how many more, "orch +1".
 * `said` puts "To: " before them, where no "To" is drawn beside it.
 */
function ToNames({
  picked,
  said,
}: {
  picked: readonly string[];
  said: boolean;
}): ReactElement {
  const first = picked[0] ?? "";
  // A name of more letters than the least that is still drawn no wider than
  // it, as narrow letters are, "planner": a least in `ch`, the width of a
  // digit, stood wider than the name and left a gap before "+n". Measured,
  // since only the font knows; such a name never gives way, as a short one.
  const [narrow, setNarrow] = useState<string | null>(null);
  const firstRef = useRef<HTMLSpanElement>(null);
  // Every render: drawn hidden at first, a name has no width to measure
  // until it shows.
  useLayoutEffect(() => {
    const el = firstRef.current;
    if (el !== null && narrow !== first && drawnNoWiderThanLeast(el))
      setNarrow(first);
  });
  // And whenever it is laid out again with no render of its own: a line a
  // phone's keyboard shows by a style alone (`phoneInputs.css`), and a font
  // that loads late. Rendered at once, inside the observer's turn, so the
  // frame it shows in is painted without the gap; that render lets the
  // observer go before the name's new width can be observed.
  useLayoutEffect(() => {
    const el = firstRef.current;
    if (
      el === null ||
      narrow === first ||
      typeof ResizeObserver === "undefined"
    )
      return;
    const observer = new ResizeObserver(() => {
      if (!drawnNoWiderThanLeast(el)) return;
      flushSync(() => setNarrow(first));
    });
    observer.observe(el);
    return () => observer.disconnect();
  }, [first, narrow]);
  const fit =
    narrow === first
      ? { className: "shrink-0 whitespace-pre" }
      : firstNameFit(first);
  return (
    <span className="flex min-w-0">
      {picked.length === 0 ? (
        <span className="min-w-0 truncate">To: no one yet</span>
      ) : (
        <>
          {said && <span className="shrink-0 whitespace-pre">To: </span>}
          <span data-composer-to-first="" ref={firstRef} {...fit}>
            {picked[0]}
          </span>
          {picked.length > 1 && (
            <span className="shrink-0 whitespace-pre">
              {` +${picked.length - 1}`}
            </span>
          )}
        </>
      )}
    </span>
  );
}

/**
 * The compact recipient control keeps every name available while the
 * editor and Send keep their own room.
 */
function ToLine({
  recipients,
  picker,
  disabled,
  maxHeight,
}: {
  recipients: ComposerRecipients;
  picker: ToPicker;
  disabled: boolean;
  maxHeight: number | null;
}): ReactElement {
  const { picked } = recipients;
  const button = useRef<HTMLButtonElement>(null);
  // A sideways phone's send warning owns the short strip: whole names would
  // push the warning and Send out of sight, so the line says "To: first +n".
  const [warning, setWarning] = useState(false);
  useLayoutEffect(() => {
    const form = button.current?.closest("form");
    if (form === null || form === undefined) return;
    const read = () => setWarning(form.hasAttribute("data-phone-send-warning"));
    const observer = new MutationObserver(read);
    observer.observe(form, {
      attributes: true,
      attributeFilter: ["data-phone-send-warning"],
    });
    read();
    return () => observer.disconnect();
  }, []);
  const trigger = picker.menu(
    <Button
      ref={button}
      type="button"
      variant="outline"
      size="touch"
      disabled={disabled}
      aria-label={
        picked.length === 0
          ? `To: no one yet. ${PICK_RECIPIENT}`
          : `${toWords(picked)}. Change who gets this`
      }
      data-testid="composer-to-line"
      data-recipients={JSON.stringify(picked)}
      // Every name for a pointer resting on it too.
      title={picked.length === 0 ? undefined : namesInWords(picked)}
      className="h-auto min-h-(--touch-target) min-w-0 max-w-full shrink justify-start gap-1 px-2 py-1 whitespace-normal"
    >
      <span
        data-composer-to-words=""
        className="min-w-0 flex-1 text-left [overflow-wrap:anywhere]"
      >
        {picked.length === 0 ? (
          "To: no one yet"
        ) : warning ? (
          <ToNames picked={picked} said />
        ) : (
          toWords(picked)
        )}
      </span>
      <HugeiconsIcon
        icon={ArrowDown01Icon}
        aria-hidden="true"
        className="shrink-0"
      />
    </Button>,
    // At the line's end, after the label: its left edge moves as names are
    // picked in the open list, and a list lined up with it moved each time,
    // a frame late ("ResizeObserver loop").
    "end",
  );
  return (
    <div className="relative flex w-full min-w-0 max-w-full">
      <fieldset
        data-composer-recipient-scroll=""
        aria-label="Recipients"
        tabIndex={maxHeight === null ? undefined : 0}
        style={maxHeight === null ? undefined : { maxHeight }}
        onKeyDown={(event) => {
          if (
            maxHeight === null ||
            event.target !== event.currentTarget ||
            event.defaultPrevented ||
            event.altKey ||
            event.ctrlKey ||
            event.metaKey ||
            event.shiftKey ||
            (event.key !== "ArrowDown" && event.key !== "ArrowUp")
          )
            return;
          const region = event.currentTarget;
          const words = region.querySelector("[data-composer-to-words]");
          if (words === null) return;
          const line = Number.parseFloat(getComputedStyle(words).lineHeight);
          if (!Number.isFinite(line) || line <= 0) return;
          const next = Math.max(
            0,
            Math.min(
              region.scrollHeight - region.clientHeight,
              region.scrollTop + (event.key === "ArrowDown" ? line : -line),
            ),
          );
          // Native arrow steps can skip whole wrapped lines in a short region.
          event.preventDefault();
          if (next === region.scrollTop) return;
          region.scrollTo({ top: next, behavior: "instant" });
        }}
        className={
          maxHeight === null
            ? "contents m-0 border-0 p-0"
            : "m-0 block w-full min-h-0 min-w-0 overflow-y-scroll overscroll-contain rounded-md border-0 p-0 pr-4 focus:ring-2 focus:ring-inset focus:ring-ring"
        }
      >
        {trigger}
      </fieldset>
      {maxHeight !== null && (
        <span
          aria-hidden="true"
          className="pointer-events-none absolute right-0 bottom-0 bg-card text-small"
        >
          ↓
        </span>
      )}
    </div>
  );
}

/**
 * A file waiting to go with what is being written, and the way to leave it
 * out. Pressed while the phone's keyboard is up, the press keeps focus in the
 * box and acts on the finger's lift: focus leaving the box drops the keyboard
 * and moves the button from under the finger before its click, so the first
 * press only closed the keyboard.
 */
function WaitingFile({
  file,
  disabled,
  onRemove,
}: {
  file: SavedAttachment;
  disabled: boolean;
  onRemove: () => void;
}): ReactElement {
  const tap = useTap(onRemove);
  return (
    <li className="flex min-h-11 max-w-full items-center gap-2 rounded-md border pl-3 text-body">
      <LinkMark size={16} />
      <span className="truncate">{file.file_name}</span>
      <span className="shrink-0 text-small text-muted-foreground">
        {formatSize(file.size)}
      </span>
      <Button
        type="button"
        variant="ghost"
        size="icon-touch"
        aria-label={`Do not send ${file.file_name}`}
        disabled={disabled}
        onMouseDown={(e) => e.preventDefault()}
        {...tap}
      >
        <HugeiconsIcon icon={Cancel01Icon} strokeWidth={2} />
      </Button>
    </li>
  );
}

export interface ComposerProps {
  client: HyllaClient;
  /** The form's test id. */
  testId: string;
  /** The box's visible label, on one line. */
  label: ReactNode;
  /** Controls on the label's line, after it, such as "Comment instead". */
  labelExtra?: ReactNode;
  /**
   * Heard after `lead` as the box's name, in place of `label`: the words of
   * the element with this id, as a reply's box is named by its question.
   */
  namedBy?: { lead: string; id: string };
  /**
   * The label's whole line folds the box, for a box pinned under a thread:
   * folded, only that line shows. `what` names the box in the fold's name.
   */
  fold?: { folded: boolean; onToggle: () => void; what: string };
  /** Fields above the box, such as a new card's title and column. */
  fields?: ReactNode;
  /**
   * Who it goes to, as a "To" row above the box. Send waits while no one is
   * picked, unless `optional`: an item addressed to no one reaches no one.
   */
  recipients?: ComposerRecipients;
  text: string;
  setText: (text: string) => void;
  files: SavedAttachment[];
  setFiles: Dispatch<SetStateAction<SavedAttachment[]>>;
  /** The list of files waiting to go: its name and test id. */
  filesLabel: string;
  filesTestId: string;
  /** A send is on its way: the box and its files are held. */
  sending: boolean;
  /** Whether Send may be pressed now. */
  sendable: boolean;
  /** Send's words, which say a send is on its way. */
  sendLabel: string;
  /**
   * Send's words where the "To" row is folded into the label line (DL-641):
   * there the Rendered / Raw switch shares Send's row, and beside "Send
   * comment" it runs past the row's end. Send is still named `sendLabel`.
   */
  sendLabelShort?: string;
  onSend: () => void;
  /**
   * Send was pressed while it cannot send, nothing being on its way: the
   * caller may say why, so the press is never met by silence.
   */
  onHeldSend?: () => void;
  /** Send's look; the default is the page's main action. */
  sendVariant?: "default" | "outline";
  /**
   * Another action of the same send, before Send on its row, such as Approve
   * beside Deny. It is its own button: Ctrl+Enter never presses it.
   */
  beforeSend?: ReactNode;
  /** The box carries no files: no "+", and nothing dropped joins it. */
  withoutFiles?: boolean;
  /** The line saying what Ctrl+Enter does, in place of "… sends." */
  shortcutLine?: string;
  /**
   * The box holds text that can no longer be sent: no keys, no files, and
   * `footer` in place of Send.
   */
  closed?: boolean;
  /** What the caller says about a send, under Send. */
  notices?: ReactNode;
  /**
   * Why Send cannot send, whatever is typed, such as nowhere to save what
   * goes with it: said under Send and read with it. Send is held meanwhile.
   */
  heldWhy?: string;
  /**
   * Why the last send did not land, said over the box with its text, where a
   * refused file is said: under Send, a pinned box's area left it below its
   * foot, out of sight.
   */
  refused?: ReactNode;
  /**
   * Counts each refusal said in `refused`, the same words again included.
   * Each one that comes is brought into view whole once, even while the box
   * is typed in; the next key typed gives the typed line back.
   */
  refusals?: number;
  /** In place of the row with Send. */
  footer?: ReactNode;
  /** What the preview is of, as "Preview of {previewOf}". */
  previewOf: string;
  /** The heading level the box's text is shown under once sent. */
  previewUnder: HeadingLevel;
  maxLines: number;
  /**
   * The "+" in full, on its own line above Send: its words, where files are
   * saved and the way to change that, for the composer that is the card's
   * own way to add a file. Compact, it is the button alone beside Send, for
   * a box under a question that needs its room.
   */
  filesInFull?: boolean;
  /**
   * Where files dropped from Finder join the files waiting to go, such as
   * the whole card a box is pinned under. The box itself when not given.
   */
  dropRegion?: HTMLElement | null;
  formRef?: Ref<HTMLFormElement>;
  boxRef?: Ref<HTMLTextAreaElement>;
  className?: string;
  /**
   * The key this box's files are saved for, which its first send goes under:
   * one taken out before sending is removed from the project once that send
   * lands, or once its keep has passed. Stays the same while the person types.
   */
  sendKey?: string;
  /**
   * Typing `[[` in the box opens the link picker; what it links joins
   * `linking.links`, sent with the item. Absent, `[[` is only text.
   */
  linking?: ComposerLinking;
}

export function Composer({
  client,
  testId,
  label,
  labelExtra,
  namedBy,
  fold,
  fields,
  recipients,
  text,
  setText,
  files,
  setFiles,
  filesLabel,
  filesTestId,
  sending,
  sendable: callerSendable,
  sendLabel,
  sendLabelShort,
  onSend,
  onHeldSend,
  sendVariant = "default",
  beforeSend,
  withoutFiles = false,
  shortcutLine = "Ctrl+Enter or ⌘+Enter sends.",
  closed = false,
  notices,
  heldWhy,
  refused,
  refusals = 0,
  footer,
  previewOf,
  previewUnder,
  maxLines,
  filesInFull = false,
  dropRegion,
  formRef,
  boxRef,
  className = "",
  sendKey,
  linking,
}: ComposerProps): ReactElement {
  const boxId = useId();
  // Only who is picked is sent to: nothing is read out of the text (DL-681
  // item 2). Never while a send is on its way: Send stays pressable then
  // (`aria-disabled`), and a second press must send nothing.
  const sendable =
    callerSendable &&
    heldWhy === undefined &&
    !sending &&
    (recipients === undefined ||
      recipients.optional === true ||
      recipients.picked.length > 0);
  const workingFolder = useWorkingFolder((s) => s.folder);
  const box = useRef<HTMLTextAreaElement | null>(null);
  const phone = isPhoneBuild();
  // A keyboard shortcut is no use where there is no keyboard to press it on.
  const shortcutHint = !phone && heldWhy === undefined;
  const attachBox = useCallback(
    (el: HTMLTextAreaElement | null) => {
      box.current = el;
      setRef(boxRef, el);
    },
    [boxRef],
  );
  const [formEl, setFormEl] = useState<HTMLFormElement | null>(null);
  const attachForm = useCallback(
    (el: HTMLFormElement | null) => {
      setFormEl(el);
      setRef(formRef, el);
    },
    [formRef],
  );

  const press = (): void => {
    if (closed) return;
    if (sendable) onSend();
    else if (!sending) onHeldSend?.();
  };
  const onSubmit = (e: FormEvent): void => {
    e.preventDefault();
    press();
  };
  // On a finger's lift, not on the click after it: iOS WebKit can hold that
  // click back or never send it, and by then the press has moved focus off
  // the box, which takes the keyboard and the bar above it away under the
  // finger. A mouse, a key or a screen reader still sends with the click.
  const tap = useTap(press);
  const onSendClick = (e: MouseEvent<HTMLButtonElement>): void => {
    // The submit the click would also start is this same send.
    e.preventDefault();
    tap.onClick(e);
  };
  const onKeyDown = (e: KeyboardEvent<HTMLTextAreaElement>): void => {
    if (mentionKey(e)) return;
    if (e.key === "Enter" && (e.ctrlKey || e.metaKey)) {
      e.preventDefault();
      press();
    }
  };

  // The bar above the phone's keyboard, and on the desktop a switch on the
  // label's line, show the text as the card will. Neither sends: the form's
  // own Send is the one Send, and it sends the text as written, to whoever
  // is picked, whichever way the text is shown.
  const [previewing, setPreviewing] = useState(false);
  const preview = useRef<HTMLElement | null>(null);
  // Where focus goes once the render that shows it has landed.
  const focusNext = useRef<"preview" | "box" | null>(null);
  useLayoutEffect(() => {
    const next = focusNext.current;
    focusNext.current = null;
    if (next === "preview") preview.current?.focus();
    else if (next === "box" && box.current !== null)
      focusComposerBox(box.current);
  });
  // The bar's keys take focus with the switch: the bar stands only while
  // focus is in the box or its preview. The desktop's switch keeps it, as
  // the switch on a posted item does, so a keyboard switches back and forth
  // in place.
  const switchTo = (next: "write" | "preview", moveFocus = true): void => {
    focusNext.current = !moveFocus
      ? null
      : next === "preview"
        ? "preview"
        : "box";
    setPreviewing(next === "preview");
  };
  // A send that landed empties the box: what comes next is written, not
  // previewed. On the desktop focus the preview held goes to the box. On the
  // phone it goes nowhere: iOS raises no keyboard for focus given outside a
  // press, so a box focused here drew its ring with no keyboard, took no
  // typing, and held the bar over the keyboard in the tab bar's place. The
  // preview is blurred before it goes, so the bar hears focus leave: an
  // element taken off the page lets its focus go with no event. One that did
  // not land keeps the text, and the preview with it.
  const wasSending = useRef(sending);
  useEffect(() => {
    if (wasSending.current && !sending && text === "") {
      const held = document.activeElement;
      if (held instanceof HTMLElement && preview.current?.contains(held)) {
        if (phone) held.blur();
        else focusNext.current = "box";
      }
      setPreviewing(false);
    }
    wasSending.current = sending;
  }, [sending, text, phone]);
  // The box shows each picked mention as its name; `text` keeps its link
  // (`mentionView.ts`). Every place in the box is a place in `view.shown`.
  const linkList = linking?.links;
  const view = useMemo(
    () => viewMentions(text, linkList ?? []),
    [text, linkList],
  );
  const fromBox = (value: string): string => fromShown(text, view, value);
  // The names' highlight lies under the box, so the box goes clear.
  const highlighted = view.spans.length > 0 && !previewing;
  const mark = (m: MarkdownMark) => (): void => {
    if (box.current !== null) setText(fromBox(applyMark(box.current, m)));
  };
  // Where the `[[` that opened the picker starts, while it is open.
  const [linkAt, setLinkAt] = useState<number | null>(null);
  const linkOpen = linkAt !== null;
  // An input method's text is never a typed `[`: held until the input that
  // commits it has passed, which WebKit sends after `compositionend`.
  const composing = useRef(false);
  // The "@" picker (DL-681): where its "@" is and where the caret was last,
  // while it is open, and which of its names is chosen.
  const [mention, setMention] = useState<{ at: number; caret: number } | null>(
    null,
  );
  const [mentionActive, setMentionActive] = useState(0);
  // The names a pick put on "To" that were not on it before: a mention of
  // one edited into plain words takes it off again, while a name on "To" by
  // default or by hand stays (DL-681).
  const pickAdded = useRef(new Set<string>());
  const mentionChoices = recipients?.choices ?? NO_NAMES;
  // Older names find the one they lead to, as the "To" list's names do.
  const mentionAliases = useBoardNames().aliases;
  const mentionQueryNow =
    mention === null
      ? null
      : mentionQuery(view.shown, mention.at, mention.caret);
  const mentionNames =
    mentionQueryNow === null
      ? NO_NAMES
      : mentionMatches(mentionChoices, mentionAliases, mentionQueryNow);
  const mentionOpen =
    mention !== null && mentionNames.length > 0 && !closed && !previewing;
  const mentionListId = `${boxId}-mention`;
  const mentionChosen = Math.min(mentionActive, mentionNames.length - 1);
  // Follows the caret: the list is the "@" word's, and goes once the caret
  // leaves it, or once what is typed there matches no one. It never takes
  // the key that does that: the box already has it.
  const followMention = (value: string, caret: number): void => {
    if (mention === null) return;
    const q = mentionQuery(value, mention.at, caret);
    if (
      q === null ||
      mentionMatches(mentionChoices, mentionAliases, q).length === 0
    ) {
      setMention(null);
      return;
    }
    if (q !== mentionQueryNow) setMentionActive(0);
    setMention({ at: mention.at, caret });
  };
  const onBoxChange = (e: {
    target: HTMLTextAreaElement;
    nativeEvent: Event;
  }) => {
    if (sending) return;
    const next = e.target.value;
    const caret = e.target.selectionStart;
    const typedKey =
      !closed &&
      !composing.current &&
      (e.nativeEvent as Partial<InputEvent>).isComposing !== true;
    if (
      linking !== undefined &&
      linkAt === null &&
      typedKey &&
      opensPicker(view.shown, next, caret)
    ) {
      setMention(null);
      setLinkAt(caret - 2);
    } else if (
      linking !== undefined &&
      recipients !== undefined &&
      linkAt === null &&
      typedKey &&
      opensMention(view.shown, next, caret) &&
      mentionChoices.length > 0
    ) {
      setMention({ at: caret - 1, caret });
      setMentionActive(0);
    } else {
      followMention(next, caret);
    }
    // An Undo or Redo that writes a pick's name back brings its link back
    // with it (DL-681 item 6); typing the same name is typed text.
    const step = (e.nativeEvent as Partial<InputEvent>).inputType;
    const { text: nextText, names: back } =
      linking !== undefined &&
      (step === "historyUndo" || step === "historyRedo")
        ? relinkRestored(fromBox(next), linking.links, view.shown, next)
        : { text: fromBox(next), names: NO_NAMES };
    setText(nextText);
    dropUnmentioned(nextText, back);
  };
  // Each name a pick added whose every mention `nextText` no longer holds
  // comes off "To". One whose pick is gone from the links, sent or
  // discarded, is forgotten: "To" may hold it again by hand. Each name in
  // `back`, linked again by an Undo or Redo, is on "To" again: one not on
  // it lost its place only to the edit the step took back.
  const dropUnmentioned = (
    nextText: string,
    back: readonly string[] = NO_NAMES,
  ): void => {
    if (recipients === undefined || linking === undefined) return;
    const named = (held: readonly LinkRequest[]) =>
      new Set(
        held.flatMap((l) =>
          l.target.kind === "person" ? [l.target.name] : [],
        ),
      );
    const picked = named(linking.links);
    const still = named(linksInText(nextText, linking.links));
    const gone: string[] = [];
    for (const name of pickAdded.current) {
      if (still.has(name)) continue;
      pickAdded.current.delete(name);
      if (picked.has(name)) gone.push(name);
    }
    const next = recipients.picked.filter((n) => !gone.includes(n));
    let changed = next.length !== recipients.picked.length;
    for (const name of back) {
      if (next.includes(name)) continue;
      pickAdded.current.add(name);
      next.push(name);
      changed = true;
    }
    if (changed) recipients.onChange(next);
  };
  const onBoxSelect = (e: { currentTarget: HTMLTextAreaElement }): void => {
    const b = e.currentTarget;
    if (mention !== null && b.selectionStart !== mention.caret)
      followMention(b.value, b.selectionStart);
  };
  const pickMention = (name: string): void => {
    const b = box.current;
    if (b === null || mention === null || linking === undefined) return;
    const from = mention.at;
    const to = Math.max(from + 1, mention.caret);
    setMention(null);
    const key = nextKey(linking.links, text);
    const spaced = /\s/.test(b.value[to] ?? "") ? "" : " ";
    const words = mentionWords(name);
    b.focus();
    // The box takes the name as one typed edit, so one Undo takes it out;
    // the text keeps the link the name stands for.
    putInBox(b, from, to, `${words}${spaced}`);
    setText(putMention(text, view, from, to, linkMarkdown(words, key), spaced));
    linking.setLinks((was) => [
      ...was,
      { key, target: { kind: "person", name } },
    ]);
    if (recipients !== undefined && !recipients.picked.includes(name)) {
      pickAdded.current.add(name);
      recipients.onChange([...recipients.picked, name]);
    }
  };
  // The keys the "@" list uses while it is open; any other goes to the box.
  // Answers whether the key was the list's.
  const mentionKey = (e: KeyboardEvent<HTMLTextAreaElement>): boolean => {
    if (!mentionOpen || e.nativeEvent.isComposing) return false;
    const step = (by: number) => {
      e.preventDefault();
      setMentionActive(
        (mentionChosen + by + mentionNames.length) % mentionNames.length,
      );
    };
    switch (e.key) {
      case "ArrowDown":
        step(1);
        return true;
      case "ArrowUp":
        step(-1);
        return true;
      case "Enter":
      case "Tab": {
        if (e.ctrlKey || e.metaKey || e.altKey || e.shiftKey) return false;
        e.preventDefault();
        const name = mentionNames[mentionChosen];
        if (name !== undefined) pickMention(name);
        return true;
      }
      case "Escape":
        // The card closes on Escape too; this one is the list's.
        e.preventDefault();
        e.stopPropagation();
        setMention(null);
        return true;
      default:
        return false;
    }
  };
  // The `[[` still where it was, or the box's end when the text moved under
  // the picker.
  const linkSpan = (b: HTMLTextAreaElement, at: number): [number, number] =>
    b.value.slice(at, at + 2) === "[["
      ? [at, at + 2]
      : [b.value.length, b.value.length];
  const pickLink = (label: string, target: LinkRequestTarget): void => {
    const b = box.current;
    if (b === null || linking === undefined || linkAt === null) return;
    const key = nextKey(linking.links, text);
    const [from, to] = linkSpan(b, linkAt);
    // Where the `[[` went, the link starts a word of its own: run on to the
    // text before it, its label read as part of that word.
    const apart = from > 0 && from === to && !/\s/.test(b.value[from - 1]);
    const lead = apart ? " " : "";
    setLinkAt(null);
    b.focus();
    // The box takes the link's words as one typed edit, so one Undo takes
    // them out; the text keeps the link they stand for (`mentionView.ts`).
    putInBox(b, from, to, `${lead}${label}`);
    setText(
      putMention(
        text,
        view,
        from,
        to,
        `${lead}${linkMarkdown(label, key)}`,
        "",
      ),
    );
    linking.setLinks((was) => [...was, { key, target }]);
  };
  const closeLinks = (query: string): void => {
    const b = box.current;
    const at = linkAt;
    setLinkAt(null);
    if (b === null || at === null) return;
    b.focus();
    const [, after] = linkSpan(b, at);
    if (query === "") b.setSelectionRange(after, after);
    else setText(fromBox(putInBox(b, after, after, query)));
  };
  // Declared on the box and its preview only: a field beside them, such as a
  // new card's title, is plain text and gets no Markdown keys.
  const declareKeys = useKeyboardKeys(
    closed
      ? []
      : [
          {
            id: "write",
            label: "Write",
            pressed: !previewing,
            run: () => switchTo("write"),
          },
          {
            id: "preview",
            label: "Preview",
            title: `Preview ${previewOf} as the card will show it`,
            pressed: previewing,
            disabled: sending,
            run: () => switchTo("preview"),
          },
          ...MARKDOWN_KEYS.map(({ mark: m, label: name, icon }) => ({
            id: m,
            label: name,
            icon,
            disabled: previewing || sending,
            run: mark(m),
          })),
        ],
  );

  // The one "+" (DL-532). Compact, it sits beside Send on a line the form
  // already has, so the text keeps its room above a raised keyboard. What it
  // refuses is said above the box: under Send, a box pinned over the phone's
  // keyboard puts it out of sight.
  const [alerts, setAlerts] = useState<HTMLDivElement | null>(null);
  // A compact "+" says on the line under Send where files go and how to
  // change it, or why it is held back, never squeezed to a word a line.
  const [note, setNote] = useState<HTMLDivElement | null>(null);
  const [detailHelp, setDetailHelp] = useState<HTMLElement | null>(null);
  useLayoutEffect(() => {
    setDetailHelp(
      alerts?.querySelector<HTMLElement>("[data-composer-detail]") ?? null,
    );
  }, [alerts, refused]);
  const addFiles = withoutFiles ? null : (
    <AddFiles
      client={client}
      dir={workingFolder}
      pasteFrom={box}
      disabled={sending}
      compact={!filesInFull}
      alertsIn={alerts}
      noteIn={note}
      helpIn={detailHelp}
      dropRegion={dropRegion === undefined ? formEl : dropRegion}
      dropSays={`Drop files to send with ${previewOf}`}
      send={sendKey}
      whySaid={heldWhy !== undefined}
      // The same file added twice for one send is the one file saved for it.
      onSaved={(saved) =>
        setFiles((was) =>
          was.some((f) => f.path === saved.path) ? was : [...was, saved],
        )
      }
    />
  );

  const pinned = fold !== undefined;
  // A name taken off "To" is mentioned no more: its mentions go back to
  // plain words, so a highlight never stands for someone it does not go to.
  const toRecipients: ComposerRecipients | undefined =
    recipients === undefined
      ? undefined
      : {
          ...recipients,
          onChange: (next) => {
            const gone = recipients.picked.filter((n) => !next.includes(n));
            // Taken off by hand: put back, it is on "To" by hand.
            for (const n of gone) pickAdded.current.delete(n);
            if (gone.length > 0 && linking !== undefined) {
              const left = unmention(text, linking.links, gone);
              if (left.links.length !== linking.links.length) {
                setText(left.text);
                linking.setLinks(left.links);
              }
            }
            recipients.onChange(next);
          },
        };
  const picker = useToPicker(toRecipients ?? NO_RECIPIENTS, box);
  const [rowHidden, setRowHidden] = useState(false);
  // The most height the folded row's names may take before they scroll, as
  // the pinned fit last found it: null, they all show; unmeasured, one line.
  const [rowNamesMax, setRowNamesMax] = useState<number | null | undefined>(
    undefined,
  );
  const toRow = toRecipients !== undefined && !closed && (
    <ToRow
      recipients={toRecipients}
      picker={picker}
      disabled={sending}
      oneLine={pinned}
      summaryOwns={rowHidden}
      namesMax={rowNamesMax}
    />
  );
  // Pinned, the label line and the "To" row stay at the top of the pinned
  // area while what is under them scrolls, so who it goes to is always in
  // sight. The box keeps clear of them when focus brings it into view.
  //
  // Held there only while the box's first line still shows under them. Where
  // both leave it no room, as in a short desktop window, the "To" row alone
  // is held and the label's line scrolls away: who it goes to matters more
  // than the box's name. Where even the row leaves it none, the row folds
  // into the label line (`line`, DL-641), which is held: who it goes to, the
  // line being typed and Send all stay in sight, the thread giving way while
  // the box is written in (`KanbanCardDetail`). Nothing is held only where
  // there is no "To" row to fold, or the label line already says who and
  // still leaves no room, as on a sideways phone's strip.
  const [top, setTop] = useState<HTMLDivElement | null>(null);
  const [heldHeight, setHeldHeight] = useState(0);
  // Laid out in full until measured otherwise, as it is where nothing is laid
  // out to measure.
  const [held, setHeld] = useState<"both" | "row" | "line" | "none">("both");
  // As last laid out, and whether there is a "To" row to fold, for the
  // measure that decides the next.
  const heldNow = useRef(held);
  heldNow.current = held;
  const hasTo = useRef(false);
  hasTo.current = recipients !== undefined && !closed;
  // Focus is in the form: the box, or anything beside it, is being used.
  const [writing, setWriting] = useState(false);
  // The "To" row's height and the gap above it, as last laid out: 0 while the
  // phone's keyboard hides it (`phoneInputs.css`); kept while the box is
  // folded, which takes the row away.
  const rowRoom = useRef(0);
  // The box at its shortest, one line: a box that grows as text is typed
  // must not move the "To" about under the person's eyes.
  const boxRoom = useRef(Number.POSITIVE_INFINITY);
  // While a refusal shows and the "To" row, it, the box and Send do not all
  // fit (`fitPinned`): the most height the words may take, scrolling the rest
  // inside their own box, and the box, scrolling its text. Null: no cap.
  const [saidMax, setSaidMax] = useState<number | null>(null);
  const [boxMax, setBoxMax] = useState<number | null>(null);
  const [recipientsMax, setRecipientsMax] = useState<number | null>(null);
  const [recipientSqueezed, setRecipientSqueezed] = useState(false);
  const boxCap = useRef<number | null>(null);
  // The box's height as its text asks, last seen short of a cap.
  const boxTall = useRef(0);
  // The thread above gives way while a refusal shows where not even the
  // least of each part fits (`fitPinned`).
  const [squeezed, setSqueezed] = useState(false);
  // The least room in which a refusal asks nothing of the thread, as last
  // fitted (null: none shows), and the thread's least as read before it gave
  // way: a settled window gives the thread back only where that room is left
  // (`fitsWithThread`). Given back blindly, the thread took its room and the
  // area asked for it again, a frame or more on, the "To" row let go and held
  // again under the person's eyes, the area scrolled under it.
  const squeezeNeed = useRef<number | null>(null);
  const threadFloor = useRef<string | null>(null);
  const areaOf = useRef<HTMLElement | null>(null);
  // Measured again the moment a refusal shows, before it is drawn: what is
  // held leaves it and the box room, or the first frame puts the box out of
  // sight.
  const refusing = Boolean(refused);
  // Measured again as writing starts or ends and as who it goes to's list
  // opens or shuts: folded into the label line, the row is kept there only
  // while one of them lasts, and its end resizes nothing, so no observer
  // hears it. Unmeasured, a fold made while typing would outlast the writing
  // in a window grown meanwhile.
  const pickerOpen = picker.open;
  // biome-ignore lint/correctness/useExhaustiveDependencies: measured again as a refusal shows or goes, and as writing or the list starts or ends, before it is drawn.
  useLayoutEffect(() => {
    const form = top?.parentElement;
    const area = form?.parentElement;
    if (
      top === null ||
      form === null ||
      form === undefined ||
      area === null ||
      area === undefined ||
      typeof ResizeObserver === "undefined"
    )
      return;
    areaOf.current = area;
    // The thread over the area: what it can give the box changes with it.
    const thread = scrollerBefore(area);
    const place = () => {
      const gap = Number.parseFloat(getComputedStyle(form).rowGap) || 0;
      if (thread !== null && !form.hasAttribute("data-composer-squeezed"))
        threadFloor.current = getComputedStyle(thread).minHeight;
      squeezeNeed.current = null;
      const row = form.querySelector<HTMLElement>("[data-composer-to]");
      // Hidden, as over the phone's keyboard, it takes no room.
      if (row !== null)
        rowRoom.current = row.offsetHeight > 0 ? row.offsetHeight + gap : 0;
      const box = form.querySelector("textarea");
      if (box !== null && box.offsetHeight > 0) {
        // One line from its own line and edges, as well as the least it was
        // seen at: a box first laid out holding text, as a kept draft is
        // when the card opens, was never seen at one line, and a refusal
        // then found no room to take from it.
        const line = px(getComputedStyle(box).lineHeight);
        const oneLine =
          line > 0
            ? Math.ceil(line + edgeAt(box, "Top") + edgeAt(box, "Bottom"))
            : Number.POSITIVE_INFINITY;
        boxRoom.current = Math.max(
          px(getComputedStyle(box).minHeight),
          Math.min(boxRoom.current, box.offsetHeight, oneLine),
        );
        // Short of its cap, it is as tall as its text asks.
        if (boxCap.current === null || box.offsetHeight < boxCap.current)
          boxTall.current = box.offsetHeight;
      }
      // The preview stands in the box's place, and is fitted as the box is:
      // measured as nothing, the box let a refusal's fit go while previewed.
      const shown =
        box !== null && box.offsetHeight > 0
          ? box
          : form.querySelector<HTMLElement>("[data-composer-box] > section");
      const said = form.querySelector<HTMLElement>("[data-composer-alerts]");
      // Empty, it is hidden and takes no room.
      const saying =
        said !== null &&
        said.childElementCount > 0 &&
        said.offsetHeight > 0 &&
        shown !== null &&
        shown.offsetHeight > 0;
      const headLine = top.querySelector<HTMLElement>("[data-composer-head]");
      // Held, a sticky line sits inside the area's top padding. What the
      // phone's tab bar is drawn over is no room.
      const room =
        area.clientHeight -
        (Number.parseFloat(getComputedStyle(area).paddingTop) || 0) -
        coveredFoot(area);
      // Over the phone's keyboard the "To" row is hidden and the label line
      // says who it goes to (`phoneInputs.css`): that line is then what must
      // stay in sight, and is held as the row would be.
      const summary = top.querySelector<HTMLElement>(
        "[data-composer-to-summary]",
      );
      const hiddenRow = row !== null && row.offsetHeight === 0;
      setRowHidden(hiddenRow);
      const lineSaysWho =
        hiddenRow && summary !== null && summary.offsetHeight > 0;
      const headRoom = (headLine?.offsetHeight ?? 0) + gap;
      const whoRoom = lineSaysWho ? headRoom : rowRoom.current;
      const restRoom = lineSaysWho ? 0 : headRoom;
      let fit: PinnedFit;
      if (saying) {
        // Its title and Dismiss, with a little of what follows: the least
        // that says what went wrong and that there is more to scroll to.
        // Unmeasured, as much as the "To" row takes.
        const title = said.querySelector<HTMLElement>(
          '[data-slot="alert-title"]',
        );
        const titleFoot =
          title === null
            ? 0
            : title.getBoundingClientRect().bottom -
              said.getBoundingClientRect().top +
              said.scrollTop;
        // Capped, the edge round the words and the room inside it are drawn
        // by the box holding them (`CAPPED_EDGE`); whole, by the alert in
        // them. Counted alike either way, so capping moves no measure.
        const edgeTop = edgeAt(said.parentElement, "Top");
        const edgeBottom = edgeAt(said.parentElement, "Bottom");
        const lastBottom = edgeAt(said.lastElementChild, "Bottom");
        const detail = said.querySelector<HTMLElement>(
          "[data-composer-detail]",
        );
        if (detail !== null && detail.offsetHeight > 0) {
          const essential =
            said.scrollHeight + edgeTop + edgeBottom - detail.offsetHeight;
          const reserved =
            whoRoom +
            gap +
            (boxRoom.current - gap) +
            sendFoot(form, gap) +
            px(getComputedStyle(area).paddingBottom);
          const least = Math.ceil(px(getComputedStyle(detail).lineHeight));
          const available = detailRoom({
            room,
            reserved,
            essential,
            detail: detail.scrollHeight,
            least,
          });
          detail.style.maxHeight = `${available}px`;
        }
        const safety = said.querySelector<HTMLElement>(
          "[data-composer-safety]",
        );
        if (safety !== null) {
          const first = safety.querySelector<HTMLElement>(
            "[data-composer-first-safety]",
          );
          const firstHeight =
            first === null
              ? 0
              : first.hasAttribute("data-composer-long-reason")
                ? px(getComputedStyle(first).lineHeight)
                : first.getBoundingClientRect().height;
          const cue = said.querySelector<HTMLElement>(
            "[data-composer-scroll-cue]",
          );
          const cueWas = cue !== null && !cue.hidden ? cue.offsetHeight + 2 : 0;
          const chrome =
            said.scrollHeight +
            edgeTop +
            edgeBottom -
            safety.offsetHeight -
            cueWas;
          const reserved =
            whoRoom +
            gap +
            (boxRoom.current - gap) +
            sendFoot(form, gap) +
            px(getComputedStyle(area).paddingBottom);
          let available = Math.max(firstHeight, room - reserved - chrome);
          if (cue !== null) {
            cue.hidden = safety.scrollHeight <= available;
            if (!cue.hidden)
              available = Math.max(
                firstHeight,
                available - cue.offsetHeight - 2,
              );
          }
          safety.style.setProperty(
            "--composer-safety-room",
            `${Math.floor(available)}px`,
          );
        }
        const saidWhole = said.scrollHeight + edgeTop + edgeBottom;
        const parts: PinnedParts = {
          room,
          gap,
          head: restRoom,
          row: whoRoom,
          said: saidWhole,
          saidLeast: saidLeastOf({
            whole: said.querySelector("[data-composer-whole]") !== null,
            said: saidWhole,
            titleFoot,
            edgeTop,
            gap,
            lastBottom,
            edgeBottom,
            whoRoom,
          }),
          box: Math.max(box?.offsetHeight ?? 0, boxTall.current),
          boxLeast: boxRoom.current,
          send: sendFoot(form, gap),
          foot: Number.parseFloat(getComputedStyle(area).paddingBottom) || 0,
        };
        squeezeNeed.current = leastUnsqueezed(parts);
        fit = fitPinned(parts);
      } else {
        // The box at its shortest, so a box that grows as text is typed
        // never moves the "To" about under the person's eyes, and Send's
        // row under it: held over a box with no room left for Send, the
        // label line put Send under a sideways phone's tab bar.
        const footerRoom = sendFoot(form, gap);
        const footPadding =
          Number.parseFloat(getComputedStyle(area).paddingBottom) || 0;
        const onPhone =
          phone ||
          document.querySelector(PHONE_TAB_BAR) !== null ||
          document.querySelector(KEYBOARD_BAR) !== null;
        // What is held is chosen by Send's own row, as drawn. Counted with
        // the notes under it, the choice flipped as the To list opened and
        // after a pick, and each flip remounted the To row, taking the list
        // and the keyboard's place. The notes still bound the box's height.
        const under =
          (Number.isFinite(boxRoom.current) ? boxRoom.current : 0) +
          gap +
          Math.max(0, sendBelow(shown, form) - gap);
        // Folded into the label line, it stays folded while the box is
        // written in or its list is open: the thread gives the area its room
        // then, and unfolding into that room would take it back, folding the
        // row again under the person's eyes.
        const listOpen =
          form.querySelector('[aria-haspopup="menu"][aria-expanded="true"]') !==
          null;
        const writing = form.contains(document.activeElement) || listOpen;
        // On a phone, with Send's row drawn, the row alone held left the label
        // line over it to scroll away as Send was brought into view, and it
        // scrolled no further than Send needed: cut through, its words, its
        // switch and its fold arrow half out of sight (874x402 sideways, the
        // keyboard down). The row folds into the label line instead (DL-641),
        // which is held whole. Send away, nothing scrolls, and the row alone
        // is held under the whole line. The phone is known by its own build
        // or the bars it draws.
        const sendDrawn =
          (form.querySelector<HTMLElement>("[data-composer-send-row]")
            ?.offsetHeight ?? 0) > 0;
        const foldsIn = hasTo.current && !lineSaysWho;
        fit = {
          // Never moved while its list is open: the To row moves between the
          // held top and the form's flow by remounting, which would take the
          // open list, and the button the keyboard opened it from, with it.
          held: listOpen
            ? heldNow.current
            : heldNow.current === "line" && writing && !lineSaysWho
              ? "line"
              : room >= restRoom + whoRoom + under
                ? "both"
                : room >= whoRoom + under && !(onPhone && sendDrawn && foldsIn)
                  ? "row"
                  : foldsIn
                    ? "line"
                    : "none",
          saidMax: null,
          boxMax: null,
          squeeze: false,
        };
        let fittedHead = headRoom;
        // The area is as tall as what it holds until the thread above is down
        // to its least, so its own height is no limit while the thread can
        // still give room: capped by it, the box could never grow.
        const grow = room + roomAbove(area);
        const followingRoom = onPhone
          ? sendBelow(shown, form)
          : footerRoom + footPadding;
        // Whole names scroll within their share; the typed line and Send
        // cannot give that room back to a growing recipient list.
        if (
          ((!onPhone && fit.held === "line") || hiddenRow) &&
          shown !== null
        ) {
          const recipientScroll = summary?.querySelector<HTMLElement>(
            "[data-composer-recipient-scroll]",
          );
          const summaryHeight = summary?.offsetHeight ?? 0;
          const otherHead = headRoom - summaryHeight;
          const recipientButton =
            recipientScroll?.querySelector<HTMLElement>(
              "[data-testid='composer-to-line']",
            ) ?? null;
          const budget = Math.max(
            recipientButton === null
              ? 0
              : px(getComputedStyle(recipientButton).minHeight),
            px(getComputedStyle(shown).lineHeight) +
              edgeAt(recipientButton, "Top") +
              edgeAt(recipientButton, "Bottom"),
            Math.floor(
              grow - otherHead - gap - boxRoom.current - followingRoom,
            ),
          );
          const whole =
            recipientScroll?.querySelector<HTMLElement>(
              "[data-testid='composer-to-line']",
            )?.offsetHeight ?? 0;
          const recipientCap = whole > budget ? budget : null;
          setRecipientsMax(recipientCap);
          // The thread must yield before the dock scrolls its editor under
          // the sticky recipient heading.
          setRecipientSqueezed(recipientCap !== null);
          fittedHead =
            otherHead + Math.min(summaryHeight, recipientCap ?? summaryHeight);
          const remaining = grow - fittedHead - gap - followingRoom;
          fit.boxMax = Math.max(boxRoom.current, Math.floor(remaining));
        } else {
          setRecipientsMax(null);
          setRecipientSqueezed(false);
        }
        // The folded row's names show whole where the area has the room, and
        // scroll in what is left once the head, the box and Send have theirs.
        const rowNames =
          hiddenRow || shown === null
            ? null
            : (row?.querySelector<HTMLElement>(
                "[data-composer-recipient-scroll] [data-testid='composer-to-line']",
              ) ?? null);
        if (rowNames === null) setRowNamesMax(undefined);
        else {
          const budget = Math.floor(
            grow - headRoom - gap - boxRoom.current - followingRoom,
          );
          setRowNamesMax(
            rowNames.offsetHeight > budget ? Math.max(0, budget) : null,
          );
        }
        // Held controls must not cover the editor when its text grows.
        // Everything below it counts, including notices after Send. The room
        // is what the area has and what the thread over it can still give.
        if (!onPhone && fit.held !== "none" && shown !== null) {
          fit.boxMax = pinnedBoxRoom({
            room: grow,
            held:
              fit.held === "both"
                ? restRoom + whoRoom
                : fit.held === "row"
                  ? whoRoom
                  : fittedHead,
            gap,
            send: footerRoom,
            foot: footPadding,
            boxLeast: boxRoom.current,
          });
        }
      }
      // Holding "the row" holds the label line where that line says who.
      if (lineSaysWho && fit.held === "row") fit = { ...fit, held: "both" };
      boxCap.current = fit.boxMax;
      setBoxMax(fit.boxMax);
      setSaidMax(fit.saidMax);
      // Once asked, the thread stays out of the way while this refusal shows:
      // given back, the area shrinks and asks for it again, frame on frame.
      if (fit.squeeze) setSqueezed(true);
      setHeld(fit.held);
      setHeldHeight(
        fit.held === "both"
          ? (headLine?.offsetHeight ?? 0) + gap + rowRoom.current
          : fit.held === "line"
            ? (headLine?.offsetHeight ?? 0) + gap
            : fit.held === "row"
              ? rowRoom.current
              : 0,
      );
    };
    const observer = new ResizeObserver(place);
    // The form too: the "To" row outside `top` changes height as it folds.
    observer.observe(top);
    observer.observe(form);
    observer.observe(area);
    if (thread !== null) observer.observe(thread);
    // The tab bar coming back as the keyboard goes covers the area's foot.
    const bar = document.querySelector(PHONE_TAB_BAR);
    if (bar !== null) observer.observe(bar);
    place();
    return () => observer.disconnect();
  }, [top, refusing, writing, pickerOpen]);
  // The thread gets its room back when the refusal goes, and once the window
  // has settled at a new size where the refusal still fits with the thread's
  // least back (`fitsWithThread`): a taller one may fit it all. Settled, not
  // as it changes: the app's panes take their new widths a frame or more
  // after the window, and the card squeezed narrow on the way wraps the words
  // long enough to ask for the room, and keep it.
  // Listened for all the while a refusal shows: the window's resize comes
  // before the narrow step that asks for the room.
  useEffect(() => {
    if (!refusing) {
      setSqueezed(false);
      return;
    }
    let settle = 0;
    const retry = () => {
      window.clearTimeout(settle);
      settle = window.setTimeout(() => {
        const area = areaOf.current;
        if (
          area === null ||
          fitsWithThread(area, squeezeNeed.current, threadFloor.current)
        )
          setSqueezed(false);
      }, RESIZE_SETTLE_MS);
    };
    window.addEventListener("resize", retry);
    return () => {
      window.clearTimeout(settle);
      window.removeEventListener("resize", retry);
    };
  }, [refusing]);
  const stuck = pinned && held !== "none";
  // While the box is written in, its last line, where the caret is, and Send
  // stay in sight in the pinned area: as the box grows with the text, as the
  // area grows or shrinks when the card's header folds or opens, and as what
  // is held at the area's top changes. A box that grows past the area's foot
  // would otherwise take the line being typed out of sight, and the browser
  // brings the caret into view before the box has grown, not after.
  const [sendButton, setSendButton] = useState<HTMLButtonElement | null>(null);
  // What must show under the box: Send's whole row, where files go beside it
  // too, which can wrap to a second line.
  const sendRow =
    sendButton?.closest<HTMLElement>("[data-composer-send-row]") ?? sendButton;
  // A refusal just come is shown whole once, even over the line being typed
  // (`revealRefusal`'s `whole`), until the next key typed gives the line
  // back. Set before the effects below read it, in the same commit.
  const sayWhole = useRef(false);
  // biome-ignore lint/correctness/useExhaustiveDependencies: each refusal counted has just come, though `refusing` stays true across them.
  useLayoutEffect(() => {
    sayWhole.current = refusing;
  }, [refusing, refusals]);
  // biome-ignore lint/correctness/useExhaustiveDependencies: runs when what is held changes, as well as on every resize it watches.
  useLayoutEffect(() => {
    const b = box.current;
    const area = top?.parentElement?.parentElement;
    if (!pinned || b === null || area == null) return;
    const keep = () => {
      // The refusal just come holds the area until a key is typed.
      if (sayWhole.current && refusing) return;
      if (document.activeElement !== b) {
        // Not written in, as once the phone's keyboard is put away: the box
        // and Send under it still stay in sight as the area changes size,
        // as the tab bar coming back shortens it. The preview, and a
        // refusal, keep their own (below). Nothing moves while the box is
        // folded or Send is away (`SEND_ROW_AWAY_AT_REST`).
        if (
          previewing ||
          refusing ||
          b.offsetHeight === 0 ||
          sendRow === null ||
          sendRow.offsetHeight === 0
        )
          return;
        revealTyping(b, sendRow, area);
        return;
      }
      // Text put in by the page, as a Markdown key does, moves no caret into
      // view inside the box the way a typed key does: with the caret at the
      // end, the box's own text is scrolled to its end.
      if (b.selectionEnd === b.value.length) b.scrollTop = b.scrollHeight;
      revealTyping(b, sendRow, area);
    };
    keep();
    // Moving into the box: the browser shows the box, not Send under it.
    b.addEventListener("focus", keep);
    // A key typed once the box is at its most lines grows nothing, and
    // WebKit then brings the caret into view by scrolling the area too,
    // to just the caret: Send goes under the area's foot. Put right once
    // that has happened, a frame on.
    let frame = 0;
    const typed = () => {
      // A key typed: the line being typed wins again over a refusal.
      sayWhole.current = false;
      cancelAnimationFrame(frame);
      frame = requestAnimationFrame(keep);
    };
    b.addEventListener("input", typed);
    const observer =
      typeof ResizeObserver === "undefined" ? null : new ResizeObserver(keep);
    observer?.observe(b);
    observer?.observe(area);
    return () => {
      cancelAnimationFrame(frame);
      b.removeEventListener("focus", keep);
      b.removeEventListener("input", typed);
      observer?.disconnect();
    };
  }, [pinned, top, sendRow, held, heldHeight, previewing, refusing]);
  // The preview stands where the box was, and its rendering can be taller or
  // shorter than the text: its foot and Send under it stay in sight as the
  // box's do while it is written in. Nothing else brings them back: on a
  // sideways phone Send was left under the bar over the keyboard, and the
  // area moves no more than it must, so switching never jumps it to its top.
  // Not while a refusal shows: there its words come first (`revealRefusal`).
  // biome-ignore lint/correctness/useExhaustiveDependencies: runs again as what is held changes, which moves where the preview must show.
  useLayoutEffect(() => {
    const shown = preview.current;
    const area = top?.parentElement?.parentElement;
    if (!pinned || !previewing || refusing || shown === null || area == null)
      return;
    const keep = () => revealTyping(shown, sendRow, area);
    keep();
    const observer =
      typeof ResizeObserver === "undefined" ? null : new ResizeObserver(keep);
    observer?.observe(shown);
    observer?.observe(area);
    return () => observer?.disconnect();
  }, [pinned, previewing, refusing, top, sendRow, held, heldHeight]);
  // The `[[` picker in the pinned area: its list no taller than the room
  // under what is held, with its search field and Close over it, and the
  // whole picker in that room. Taller, or running on past the area's foot, as
  // over a phone's keyboard, the area itself scrolled as the list was walked
  // or scrolled past its end, and the search field and Close went under the
  // held label line.
  const [linkListMax, setLinkListMax] = useState<number | null>(null);
  // biome-ignore lint/correctness/useExhaustiveDependencies: fitted again as what is held changes, which moves the room under it.
  useLayoutEffect(() => {
    const form = top?.parentElement;
    const area = form?.parentElement;
    const shown = form?.querySelector<HTMLElement>(
      "[data-link-picker], [data-mention-picker]",
    );
    if (
      !pinned ||
      !(linkOpen || mentionOpen) ||
      form == null ||
      area == null ||
      shown == null ||
      typeof ResizeObserver === "undefined"
    ) {
      setLinkListMax(null);
      return;
    }
    const fitList = () => {
      const list = shown.querySelector<HTMLElement>(
        "[cmdk-list], [role=listbox]",
      );
      if (list === null || list.offsetHeight === 0) return;
      const ceiling = heldFoot(shown, area);
      const floor =
        area.getBoundingClientRect().top +
        area.clientTop +
        area.clientHeight -
        coveredFoot(area);
      const at = shown.getBoundingClientRect();
      // The search row, the lines said under the list and the edges.
      const around = at.height - list.getBoundingClientRect().height;
      setLinkListMax(
        Math.max(LINK_LIST_LEAST, Math.floor(floor - ceiling - around)),
      );
      // Under the box, the picker can run on past the area's foot: the area
      // moves it up as far as its head may go, the box's text out of sight
      // above it while the picker is open.
      if (at.bottom > floor)
        area.scrollTop += Math.min(at.bottom - floor, at.top - ceiling);
    };
    fitList();
    const observer = new ResizeObserver(fitList);
    observer.observe(shown);
    observer.observe(area);
    // A scroll can move the picker under the keyboard without resizing it.
    area.addEventListener("scroll", fitList);
    return () => {
      area.removeEventListener("scroll", fitList);
      observer.disconnect();
    };
  }, [pinned, linkOpen, mentionOpen, top, held, heldHeight]);
  // A refused send is said over the box: in the pinned area both show, or
  // the box with the kept text is pushed out of sight under the words. Again
  // as either changes size, as the refusal's own lines settle.
  // biome-ignore lint/correctness/useExhaustiveDependencies: runs again once what is held or capped changes, which moves where the refusal must show, and as each refusal comes.
  useLayoutEffect(() => {
    const b = box.current;
    const area = top?.parentElement?.parentElement;
    if (!pinned || !refusing || b === null || area == null || alerts === null)
      return;
    // Capped, the words' edge is the box holding them, its top border above
    // the first words: that edge is what must show clear of what is held.
    const shown =
      saidMax !== null && alerts.parentElement !== null
        ? alerts.parentElement
        : alerts;
    const reveal = () => {
      if (b.closest("[data-phone-send-warning]") !== null) {
        area.scrollTop = 0;
        return;
      }
      revealRefusal(b, shown, area, sendRow, sayWhole.current);
    };
    reveal();
    const observer =
      typeof ResizeObserver === "undefined" ? null : new ResizeObserver(reveal);
    observer?.observe(alerts);
    observer?.observe(b);
    observer?.observe(area);
    return () => observer?.disconnect();
  }, [pinned, refusing, refusals, top, alerts, held, sendRow, saidMax, boxMax]);

  // A refusal, or the cap that makes it scroll, shows from its first words,
  // its title and Dismiss: WebKit left a second refusal scrolled to its end.
  const capped = saidMax !== null;
  useLayoutEffect(() => {
    if (alerts !== null && refusing && capped) alerts.scrollTop = 0;
  }, [alerts, refusing, capped]);
  // A box capped short of its text shows the text's end, where it was being
  // written, never the slice the cap happened to leave in view. Not while the
  // caret is elsewhere in the text: there the browser keeps the caret shown.
  useLayoutEffect(() => {
    const b = box.current;
    if (b === null || boxMax === null) return;
    if (document.activeElement !== b || b.selectionEnd === b.value.length)
      b.scrollTop = b.scrollHeight;
  }, [boxMax]);

  // The desktop's way to see the text as the card will, on the line naming
  // the box, as a posted item's is beside its author (DL-464). Icons, no
  // taller than the line and narrow enough to share it with the label at the
  // smallest window: a second line there takes the room the "To" row, a
  // refusal, the text and Send are fitted to (`fitPinned`). The phone's is on
  // the bar over its keyboard, where the thumb already is.
  const shownAs = !phone && !closed && fold?.folded !== true && (
    <ShownAsSwitch
      compact
      shownAs={previewing ? "rendered" : "raw"}
      onChange={(next) =>
        switchTo(next === "rendered" ? "preview" : "write", false)
      }
      of={previewOf}
    />
  );
  // The switch sits beside Send so the compact routing control and the
  // heading can both stay visible in a narrow panel.
  const lineShown = held === "line" && fold?.folded !== true;
  // Where the switch shares Send's row: only Send's short words fit beside it.
  const sendShort =
    lineShown && shownAs !== false && sendLabelShort !== undefined;
  const headExtra =
    shownAs === false || lineShown ? (
      labelExtra
    ) : (
      <>
        {shownAs}
        {labelExtra}
      </>
    );
  // Whole headings and recipient names take another line when needed.
  const labelLine = (
    <Label htmlFor={boxId} className="block min-w-max flex-1 leading-normal">
      {label}
    </Label>
  );
  const toSummary = recipients !== undefined && !closed && (
    // The "To" row on this line: where the area cannot hold the row, and
    // while the box is typed in above a phone's keyboard (`phoneInputs.css`),
    // where the thread needs that row's room.
    <div
      data-composer-to-summary=""
      className={
        lineShown ? "flex min-w-0 shrink" : "hidden max-w-full min-w-0 shrink"
      }
    >
      {(lineShown || rowHidden) && (
        <ToLine
          recipients={toRecipients ?? recipients}
          picker={picker}
          disabled={sending}
          maxHeight={recipientsMax}
        />
      )}
    </div>
  );
  // Every name, the box's description, so a screen reader hears who it goes
  // to from the box whichever way the row is drawn.
  const recipientsWords = recipients !== undefined && !closed && (
    <span id={`${boxId}-recipients`} hidden>
      {toWords(recipients.picked)}
    </span>
  );
  const head =
    fold === undefined ? (
      <div
        data-composer-head=""
        className="flex min-w-0 flex-wrap items-center gap-2"
      >
        {labelLine}
        {toSummary}
        {headExtra}
      </div>
    ) : (
      // The whole label line folds the box (DL-564).
      <FoldBar
        data-composer-head=""
        folded={fold.folded}
        onToggle={fold.onToggle}
        what={fold.what}
        foldsTo="bottom"
        bodyId={`${boxId}-body`}
        controls={headExtra}
        compactArrow={lineShown}
        pressTestId="composer-fold"
        className={
          lineShown
            ? "flex-nowrap gap-x-2 pr-7 [&>[data-fold-press]+label]:flex-none [&>[data-composer-to-summary]]:flex-1 [&>div:last-child]:absolute [&>div:last-child]:top-0 [&>div:last-child]:right-0"
            : "gap-x-2"
        }
      >
        {labelLine}
        {toSummary}
      </FoldBar>
    );

  return (
    <form
      ref={attachForm}
      onSubmit={onSubmit}
      data-testid={testId}
      data-composer=""
      data-composer-empty={text.trim() === "" ? "" : undefined}
      // The card's thread gives its room up to it (`KanbanCardDetail`).
      data-composer-squeezed={squeezed ? "" : undefined}
      data-composer-recipient-squeezed={recipientSqueezed ? "" : undefined}
      // The "To" row is on the label line: the thread gives way while the box
      // is written in (`KanbanCardDetail`). Written in while focus is in the
      // form, as the page says it, not the window: a window behind others
      // matches no `:focus` and still has the box being typed in.
      data-composer-line={lineShown ? "" : undefined}
      data-composer-recipient-capped={recipientsMax !== null ? "" : undefined}
      data-composer-writing={writing ? "" : undefined}
      onFocus={() => setWriting(true)}
      onBlur={(e) => {
        const form = e.currentTarget;
        // Where focus went is known once the blur is over; a window going
        // behind another keeps it in the box.
        requestAnimationFrame(() =>
          setWriting(form.contains(document.activeElement)),
        );
      }}
      // Positioned: the sign for files dragged over it covers it.
      className={`group/composer relative flex flex-col ${recipientsMax !== null ? "gap-0" : "gap-1.5"} ${className}`}
      style={
        stuck
          ? ({ "--composer-top": `${heldHeight}px` } as CSSProperties)
          : undefined
      }
    >
      {fields}
      {pinned ? (
        <>
          <div
            ref={setTop}
            data-composer-top=""
            data-composer-held={
              held === "both" || held === "line" ? "" : undefined
            }
            className={`flex flex-col gap-1.5 ${held === "both" || held === "line" ? `sticky top-0 z-10 ${HELD_COVERS}` : ""}`}
          >
            {head}
            {/* Folded, only the label line shows. */}
            {held === "both" && !fold.folded && toRow}
            {lineShown && picker.said}
          </div>
          {/* A child of the form itself: held, it stays in sight for as long
              as the form scrolls under it. */}
          {(held === "row" || held === "none") &&
            !fold.folded &&
            toRow !== false && (
              <div
                data-composer-held={held === "row" ? "" : undefined}
                className={
                  held === "row" ? `sticky top-0 z-10 ${HELD_COVERS}` : ""
                }
              >
                {toRow}
              </div>
            )}
        </>
      ) : (
        <>
          {/* Above the label, so the label sits right over its box. */}
          {toRow}
          {head}
        </>
      )}
      {namedBy !== undefined && (
        <span id={`${boxId}-to`} hidden>
          {namedBy.lead}
        </span>
      )}
      {/* Takes no room until something is said in it. Capped, it scrolls
          its words inside an edge that does not scroll (`CAPPED_EDGE`), so
          the box shows where it ends and no word runs past it, and takes
          focus so a keyboard can scroll them too; it is then named, as a
          focusable box must be. Whole, the edge is no box at all. Always
          drawn, so capping never remounts what is said in it. */}
      <div
        data-composer-said-edge=""
        style={saidMax === null ? undefined : { maxHeight: `${saidMax}px` }}
        className={saidMax === null ? "contents" : CAPPED_EDGE}
      >
        <div
          ref={setAlerts}
          data-composer-alerts=""
          // Brought up with the box over the phone's keyboard (`viewport.ts`).
          data-shown-with-field=""
          {...(saidMax === null
            ? {}
            : {
                role: "region",
                "aria-label": "What went wrong",
                tabIndex: 0,
              })}
          className={`flex flex-col gap-1.5 empty:hidden ${saidMax === null ? "" : CAPPED_SCROLL}`}
        >
          {refused}
        </div>
      </div>
      <div
        id={`${boxId}-body`}
        data-composer-body=""
        hidden={fold?.folded === true}
        className={`flex flex-col ${recipientsMax !== null ? "gap-0" : "gap-1.5"}`}
      >
        <div
          ref={declareKeys}
          data-composer-box=""
          className="relative flex flex-col"
        >
          {highlighted && <MentionMirror box={box} view={view} />}
          <Textarea
            id={boxId}
            ref={attachBox}
            aria-labelledby={
              namedBy === undefined ? undefined : `${boxId}-to ${namedBy.id}`
            }
            value={view.shown}
            // Held while its text is sent, never disabled: WebKit moves focus
            // off a focused box that is disabled, to the page, and enabling
            // it again brings none back, so on the phone the keyboard and the
            // bar over it went with every send. Held, focus stays in it, and
            // what is typed meanwhile is not taken, as the text being sent is
            // what the box shows until it lands.
            onChange={onBoxChange}
            onCompositionStart={() => {
              composing.current = true;
            }}
            onCompositionEnd={() => {
              setTimeout(() => {
                composing.current = false;
              }, 0);
            }}
            // The `[[` list is the picker's own combobox; a textbox may carry
            // no `aria-expanded` (axe `aria-allowed-attr`). The "@" list is
            // the box's: it keeps focus, and names the chosen name.
            aria-haspopup={linking === undefined ? undefined : "listbox"}
            aria-autocomplete={mentionOpen ? "list" : undefined}
            aria-controls={mentionOpen ? mentionListId : undefined}
            aria-activedescendant={
              mentionOpen
                ? mentionOptionId(mentionListId, mentionChosen)
                : undefined
            }
            onSelect={onBoxSelect}
            onKeyDown={onKeyDown}
            aria-readonly={sending || undefined}
            aria-busy={sending || undefined}
            aria-describedby={
              [
                recipients !== undefined && !closed && `${boxId}-recipients`,
                shortcutHint && !closed && `${boxId}-hint`,
              ]
                .filter(Boolean)
                .join(" ") || undefined
            }
            // One line until there is more to say, so what it answers stays in view.
            maxLines={maxLines}
            maxHeight={boxMax ?? undefined}
            // Wider than the box's own sides: its rounded ends would otherwise
            // run the first and last letters into the curve of the border.
            // Brought into view clear of the pinned label line and "To" row.
            // Held, its words are not faded: they stay readable at AA while
            // they send, and Send's own label already says it is sending.
            className={`${recipientsMax !== null ? "min-h-(--touch-target) py-0.5" : "min-h-0"} scroll-mt-[var(--composer-top,0px)] px-4 aria-busy:cursor-progress ${highlighted ? "relative bg-transparent" : ""}`}
            hidden={previewing}
          />
          {previewing && (
            // The card's own rendering of the same text, so it shows nothing
            // the card would not. On the phone it holds focus, and with it
            // the bar and its way back; focus going anywhere else is the
            // reader done with it, and the text comes back. On the desktop
            // the switch stays on screen, so it stays until switched back: a
            // press on Send would otherwise swap the box in under the
            // pointer, and the press land beside Send. There it is a tab
            // stop, so a keyboard can scroll a long one.
            <section
              ref={preview}
              aria-label={`Preview of ${previewOf}`}
              tabIndex={phone ? -1 : 0}
              data-keeps-keyboard-bar=""
              onBlur={(e) => {
                if (
                  phone &&
                  !e.currentTarget.contains(e.relatedTarget as Node | null)
                )
                  setPreviewing(false);
              }}
              // No taller than the box grows (`Textarea`): its lines, its
              // padding and its share of the screen, or the cap a refusal
              // leaves it. Taller, Send went under the pinned area's foot.
              style={{
                maxHeight:
                  boxMax !== null
                    ? `${boxMax}px`
                    : `min(calc(${maxLines}lh + 1.5rem + 2px), ${GROW_SHARE * 100}dvh)`,
              }}
              className="overflow-y-auto rounded-2xl border px-4 py-3 focus-visible:outline-2 focus-visible:outline-ring"
            >
              {text.trim() === "" ? (
                <p className="text-muted-foreground">Nothing to preview yet.</p>
              ) : (
                // Its mentions drawn as the card will draw them.
                <CardText
                  text={text}
                  shownAs="rendered"
                  under={previewUnder}
                  links={draftMentions(linking)}
                />
              )}
            </section>
          )}
        </div>
        {mentionOpen && (
          <MentionList
            id={mentionListId}
            names={mentionNames}
            active={mentionChosen}
            phone={phone}
            listMax={linkListMax}
            onPick={pickMention}
          />
        )}
        {/* Beside the box, not in it: the phone's bar of Markdown keys is
            declared on the box and has nothing to do in the picker. */}
        {linking !== undefined && linkAt !== null && !closed && (
          <LinkPicker
            client={client}
            linking={linking}
            phone={phone}
            onPick={pickLink}
            onClose={closeLinks}
            listMax={linkListMax}
          />
        )}
        {!closed && files.length > 0 && (
          <ul
            aria-label={filesLabel}
            data-testid={filesTestId}
            className="flex flex-wrap gap-2"
          >
            {files.map((f) => (
              <WaitingFile
                key={f.path}
                file={f}
                disabled={sending}
                onRemove={() =>
                  setFiles((was) => was.filter((x) => x.path !== f.path))
                }
              />
            ))}
          </ul>
        )}
        {!closed && filesInFull && addFiles}
        {footer ?? (
          // Send and the "+" share one part of the row that never wraps, so
          // the "+" keeps its place beside Send. The words after them stay on
          // the row where it has room for them, and wrap under it where not.
          <div
            data-composer-send-row=""
            className={`flex flex-wrap items-center gap-x-3 gap-y-1 ${pinned ? SEND_ROW_AWAY_AT_REST : ""}`}
          >
            {/* Its own part of the row, so in a narrow pane it takes a line
                above Send rather than pushing Send past the pane's edge. */}
            {beforeSend ? (
              <span className="flex shrink-0 items-center">{beforeSend}</span>
            ) : null}
            <span className="flex shrink-0 items-center gap-x-3">
              <Button
                ref={setSendButton}
                type="submit"
                // Whenever it cannot send, as while its text is sent or once
                // it has landed and the box is empty, it only says so, never
                // disabled: a disabled button lets a press through to what is
                // under it, and a second tap of a quick double tap there took
                // focus out of the box, and the phone's keyboard with it. The
                // press acts on nothing then (`onSend` waits on `sendable`).
                aria-disabled={!sendable || undefined}
                aria-describedby={
                  [
                    heldWhy !== undefined && `${boxId}-held`,
                    shortcutHint && `${boxId}-hint`,
                  ]
                    .filter(Boolean)
                    .join(" ") || undefined
                }
                // A press keeps focus where it is, in the box being written
                // in: taken, the bar over the keyboard went from under the
                // pointer, the page moved, and the release missed Send.
                onMouseDown={(e) => e.preventDefault()}
                variant={sendVariant}
                className={HELD_SEND}
                {...tap}
                onClick={onSendClick}
                // Named in full where its words are short, so a screen reader
                // and a spoken "click Send" both still find it.
                aria-label={sendShort ? sendLabel : undefined}
              >
                {sendShort ? sendLabelShort : sendLabel}
              </Button>
              {!filesInFull && addFiles}
              {/* In the part that never wraps: wrapped under Send, it would
                  sit past the pinned area's foot, a sliver of it in sight. */}
              {lineShown && shownAs}
            </span>
            {!filesInFull && (
              // Beside Send where its row has room. Where files go, with the
              // way to change it, takes a line of its own under Send: beside
              // it in a narrow box, a folder's name broke a few letters a
              // line.
              <div
                ref={setNote}
                data-composer-note=""
                className="flex min-w-0 flex-[1_1_8rem] flex-wrap items-center gap-x-1 empty:hidden has-[[data-add-files-change]]:basis-full group-data-[composer-line]/composer:[&:not(:has([data-add-files-error],[data-testid=add-files-held]))]:sr-only group-data-[composer-line]/composer:[&_[data-add-files-change]]:hidden"
              />
            )}
            {shortcutHint &&
              detailHelp !== null &&
              createPortal(
                <p
                  id={`${boxId}-hint`}
                  className={squeezed ? "sr-only" : undefined}
                >
                  {shortcutLine}
                </p>,
                detailHelp,
              )}
            {shortcutHint && detailHelp === null && (
              <p
                id={`${boxId}-hint`}
                data-composer-hint=""
                className={`min-w-0 flex-[1_1_10rem] text-small text-muted-foreground group-data-[composer-line]/composer:sr-only ${squeezed ? "sr-only" : ""}`}
              >
                {shortcutLine}
              </p>
            )}
          </div>
        )}
        {heldWhy !== undefined && !closed && (
          <p
            id={`${boxId}-held`}
            data-testid="composer-held"
            className="text-small text-muted-foreground"
          >
            {heldWhy}
          </p>
        )}
        {/* Under Send, so Send stays right under the box it sends. */}
        {notices}
      </div>
      {recipientsWords}
    </form>
  );
}
