/**
 * One option of a decision, as its own card (DL-471 item 2): its letter and
 * its words in at most two lines, never cut inside a word. Hovering it, focusing it by keyboard, or tapping it shows
 * what choosing it means, costs, and opens or blocks, in a popover beside the
 * card (inline under it in the phone sheet). This is the one hover the views
 * have: graph nodes still do nothing on hover (DL-469 item 3).
 *
 * The popover follows WCAG 1.4.13: the pointer can move onto it, Esc closes
 * it, and it stays until the pointer or focus leaves. A screen reader gets the
 * same words from an always-present description, not from the popover.
 */

import { useCallback, useEffect, useId, useLayoutEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { cn } from "@/lib/utils";
import type { PlanOption } from "./api";
import { cutPoints, shorten, visible } from "./cardTitle";
import { Inline, type Known } from "./Markdown";

/** The card's title: the option's words, else its Means, else a plain notice. */
function optionTitle(o: PlanOption): string {
  return o.text || o.means || "No words for this option in the file";
}

/**
 * The option's words, wrapped to at most two lines. Longer words end with "…"
 * at a word boundary (cardTitle.ts); the full words are in the popover.
 * A hidden probe of the same width measures each candidate.
 */
function CardTitle({ text, onCut }: { text: string; onCut: (cut: boolean) => void }): React.ReactElement {
  const boxRef = useRef<HTMLSpanElement>(null);
  const probeRef = useRef<HTMLSpanElement>(null);
  const [shown, setShown] = useState<string | null>(null);

  useLayoutEffect(() => {
    const box = boxRef.current;
    const probe = probeRef.current;
    if (!box || !probe) return;
    const fit = () => {
      const lh = parseFloat(getComputedStyle(probe).lineHeight) || 22;
      const fits = (s: string) => {
        probe.textContent = s;
        return probe.offsetHeight <= lh * 2 + 1;
      };
      let next: string | null = null;
      if (!fits(visible(text))) {
        const points = cutPoints(text);
        let lo = 0;
        let hi = points.length - 1;
        let best = 0;
        while (lo <= hi) {
          const mid = (lo + hi) >> 1;
          if (fits(`${visible(text.slice(0, points[mid].at))}…`)) {
            best = mid;
            lo = mid + 1;
          } else hi = mid - 1;
        }
        next = points.length > 0 ? shorten(text, points, best) : null;
      }
      probe.textContent = "";
      setShown((prev) => (prev === next ? prev : next));
    };
    fit();
    const ro = new ResizeObserver(fit);
    ro.observe(box);
    return () => ro.disconnect();
  }, [text]);

  useEffect(() => onCut(shown !== null), [shown, onCut]);

  return (
    <span ref={boxRef} className="relative block w-full" data-testid="option-title" data-cut={shown !== null}>
      <span ref={probeRef} aria-hidden="true" className="invisible absolute inset-x-0 top-0 block" />
      <span className="block">
        <Inline text={shown ?? text} />
      </span>
    </span>
  );
}

const POP_W = 340;
/** The popover overlaps the card by this much, so the pointer never crosses a gap. */
const BRIDGE = 10;

export interface OptionCardProps {
  option: PlanOption;
  /** "sheet": the explanation opens under the card instead of beside it. */
  inline: boolean;
  previewing: boolean;
  busy: boolean;
  about: string;
  known: Known;
  titleOf: (id: string) => string;
  onGo?: (id: string) => void;
  onPreview: (label: string | null) => void;
  onChoose: (label: string) => void;
}

function Explanation({
  option,
  showText,
  known,
  titleOf,
  onGo,
}: {
  option: PlanOption;
  /** The option's full words, when the card above shows only their first clause. */
  showText: boolean;
  known: Known;
  titleOf: (id: string) => string;
  onGo?: (id: string) => void;
}): React.ReactElement {
  const rows: [string, string | null][] = [
    ["Means", option.means],
    ["Costs", option.costs],
    ["Opens or blocks", option.opens],
  ];
  return (
    <div className="flex flex-col gap-2 leading-relaxed">
      {showText && option.text && (
        <p>
          <Inline text={option.text} onGo={onGo} known={known} />
        </p>
      )}
      {rows.map(([name, text]) => (
        <div key={name}>
          <p className="text-sm font-semibold">{name}</p>
          {text ? (
            <p>
              <Inline text={text} onGo={onGo} known={known} />
            </p>
          ) : (
            <p className="text-muted-foreground">The file does not say.</p>
          )}
        </div>
      ))}
      {option.changes.length > 0 && (
        <p className="text-sm">
          <span className="font-semibold">Would change: </span>
          {option.changes.map((t) => titleOf(t)).join(" · ")}
        </p>
      )}
    </div>
  );
}

export function OptionCard(props: OptionCardProps): React.ReactElement {
  const { option: o, inline, previewing, busy, about, known, titleOf, onGo } = props;
  const [overCard, setOverCard] = useState(false);
  const [overPop, setOverPop] = useState(false);
  const [focused, setFocused] = useState(false);
  const [dismissed, setDismissed] = useState(false);
  const cardRef = useRef<HTMLButtonElement>(null);
  const popRef = useRef<HTMLDivElement>(null);
  const descId = useId();
  const [cut, setCut] = useState(false);
  const title = optionTitle(o);
  const open = !dismissed && (overCard || overPop || focused || previewing);
  const letter = o.numbered ? `${o.label}.` : o.label;

  const place = useCallback(() => {
    const card = cardRef.current;
    const pop = popRef.current;
    if (!card || !pop) return;
    const r = card.getBoundingClientRect();
    const vw = window.innerWidth;
    const vh = window.innerHeight;
    const w = Math.min(POP_W, vw - 16);
    pop.style.width = `${w}px`;
    // Beside the card: left of it when there is room (the box docks right),
    // otherwise right of it, otherwise over the card's own column.
    let left: number;
    let padSide: "left" | "right" | null = null;
    if (r.left - w + BRIDGE >= 8) {
      left = r.left - w + BRIDGE;
      padSide = "right";
    } else if (r.right + w - BRIDGE <= vw - 8) {
      left = r.right - BRIDGE;
      padSide = "left";
    } else {
      left = Math.max(8, Math.min(r.left, vw - w - 8));
    }
    pop.style.paddingLeft = padSide === "left" ? `${BRIDGE}px` : "0";
    pop.style.paddingRight = padSide === "right" ? `${BRIDGE}px` : "0";
    const h = pop.offsetHeight;
    let top = padSide === null ? r.bottom - 2 : r.top;
    top = Math.max(8, Math.min(top, vh - h - 8));
    pop.style.left = `${left}px`;
    pop.style.top = `${top}px`;
  }, []);

  useLayoutEffect(() => {
    if (!open || inline) return;
    place();
  }, [open, inline, place]);

  // The box scrolls inside itself and the window can change size: keep the
  // popover beside its card.
  useEffect(() => {
    if (!open || inline) return;
    window.addEventListener("scroll", place, true);
    window.addEventListener("resize", place);
    return () => {
      window.removeEventListener("scroll", place, true);
      window.removeEventListener("resize", place);
    };
  }, [open, inline, place]);

  const tags = o.tags.length > 0 && (
    <span className="flex flex-wrap gap-1">
      {o.tags.map((t) => (
        <Badge key={t} variant={t === "Rec" ? "outline" : "default"} className={cn(t === "Rec" && "border-foreground/60")}>
          {t}
        </Badge>
      ))}
    </span>
  );

  return (
    <li className="flex flex-col gap-1" data-testid={`option-${o.label}`}>
      <div className="flex items-start gap-2">
        <button
          ref={cardRef}
          type="button"
          aria-pressed={previewing}
          aria-describedby={descId}
          data-testid={`option-card-${o.label}`}
          onPointerEnter={(e) => {
            if (e.pointerType === "mouse") setOverCard(true);
          }}
          onPointerLeave={(e) => {
            setOverCard(false);
            // Moving onto the popover keeps it open in the same update.
            if (e.relatedTarget instanceof Node && popRef.current?.contains(e.relatedTarget)) setOverPop(true);
            else setDismissed(false);
          }}
          // Keyboard focus only: a click or tap also focuses the card, and a second
          // tap must still be able to close what the first one opened.
          onFocus={(e) => setFocused(e.currentTarget.matches(":focus-visible"))}
          onBlur={() => {
            setFocused(false);
            setDismissed(false);
          }}
          onKeyDown={(e) => {
            if (e.key === "Escape" && open && !previewing) {
              e.stopPropagation();
              setDismissed(true);
            }
          }}
          onClick={() => {
            setDismissed(false);
            props.onPreview(previewing ? null : o.label);
          }}
          className={cn(
            "flex min-w-0 flex-1 items-start gap-2 rounded-xl border-2 bg-card px-2 py-1.5 text-left leading-snug hover:bg-muted focus-visible:outline-2 focus-visible:outline-offset-1 focus-visible:outline-ring",
            open && "border-chain",
            previewing && "border-dashed border-preview bg-muted",
          )}
        >
          <span
            aria-hidden="true"
            className="flex h-7 min-w-7 shrink-0 items-center justify-center rounded-lg border border-foreground/40 bg-background px-1.5 font-semibold whitespace-nowrap text-foreground"
          >
            {letter}
          </span>
          <span className="flex min-w-0 flex-1 flex-col gap-1">
            <span className="sr-only">Option {letter} </span>
            <CardTitle text={title} onCut={setCut} />
            {tags}
          </span>
        </button>
        <Button
          size="sm"
          variant="secondary"
          inactive={busy}
          onClick={() => props.onChoose(o.label)}
          aria-label={`Choose option ${o.label} for ${about}`}
        >
          Choose
        </Button>
      </div>

      {/* The words a screen reader hears for this card; the popover is for the eye. */}
      <div id={descId} className="sr-only">
        {cut ? `${title}. ` : ""}
        Means: {o.means ?? "the file does not say"}. Costs: {o.costs ?? "the file does not say"}. Opens or
        blocks: {o.opens ?? "the file does not say"}.
      </div>

      {open && inline && (
        <div className="ml-2 rounded-xl border-2 border-chain bg-popover p-2 text-sm" data-testid={`option-explain-${o.label}`}>
          <Explanation option={o} showText={cut} known={known} titleOf={titleOf} onGo={onGo} />
        </div>
      )}

      {open &&
        !inline &&
        createPortal(
          <div
            ref={popRef}
            aria-hidden="true"
            data-testid={`option-explain-${o.label}`}
            className="fixed z-[80] text-sm"
            style={{ left: -9999, top: 0 }}
            onPointerEnter={() => setOverPop(true)}
            onPointerLeave={(e) => {
              setOverPop(false);
              if (e.relatedTarget instanceof Node && cardRef.current?.contains(e.relatedTarget)) setOverCard(true);
              else setDismissed(false);
            }}
          >
            <div className="max-h-[70vh] overflow-y-auto rounded-2xl border-2 border-chain bg-popover p-3 text-popover-foreground shadow-xl">
              <p className="mb-1 font-semibold">Option {letter}</p>
              <Explanation option={o} showText known={known} titleOf={titleOf} />
            </div>
          </div>,
          document.body,
        )}
    </li>
  );
}
