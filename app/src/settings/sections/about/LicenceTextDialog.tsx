import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { useCallback, useEffect, useState } from "react";
import {
  type LicenceTexts,
  loadLicenceTexts,
  type TextRef,
} from "./licenceTexts";

export type LoadTexts = () => Promise<LicenceTexts>;

/** One licence dialog: its title, one plain line under it, and which texts to show. */
export type LicenceView = {
  title: string;
  description: string;
  /** Shown above the texts as written: the holder's own copyright line. */
  copyright?: string;
  /**
   * Where no licence file names a holder: says so, and who the project names
   * as its author instead. Never a template's placeholder.
   */
  holder?: string;
  /**
   * Shown under each standard text's heading, and nowhere else: a standard
   * text does not name the package's holder, and the line must never read as
   * being about the package's own files beside it.
   */
  standardHolder?: string;
  pick: (texts: LicenceTexts) => TextRef[];
};

type Shown = { view: LicenceView; from: HTMLElement | null };

function message(err: unknown): string {
  return err instanceof Error ? err.message : String(err);
}

function Texts({ view, load }: { view: LicenceView; load: LoadTexts }) {
  const [texts, setTexts] = useState<LicenceTexts | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let live = true;
    load()
      .then((t) => live && setTexts(t))
      .catch((e: unknown) => live && setError(message(e)));
    return () => {
      live = false;
    };
  }, [load]);

  const refs = texts ? view.pick(texts) : [];
  const missing = texts
    ? refs.length === 0 || refs.some((r) => texts.texts[r.id] === undefined)
    : false;

  if (error || missing) {
    return (
      <Alert variant="destructive" data-tone="error">
        <AlertTitle>Could not show the licence text</AlertTitle>
        <AlertDescription>
          {error ?? "This text is missing from the app."}
        </AlertDescription>
      </Alert>
    );
  }
  if (!texts) {
    return (
      <p className="text-[0.8125rem] text-muted-foreground" role="status">
        Loading…
      </p>
    );
  }
  return (
    <section
      className="flex min-h-0 flex-col gap-5 overflow-y-auto rounded-md pr-1 outline-none focus-visible:ring-3 focus-visible:ring-ring/30"
      // biome-ignore lint/a11y/noNoninteractiveTabindex: WebKit scrolls a region by key only once it has focus
      tabIndex={0}
      aria-label={`${view.title} text`}
      data-testid="licence-text"
    >
      {view.holder ? (
        <p className="text-[0.8125rem]" data-testid="licence-holder">
          {view.holder}
        </p>
      ) : null}
      {view.copyright ? (
        <p className="font-mono text-[0.75rem]">{view.copyright}</p>
      ) : null}
      {refs.map((r) => (
        <section key={`${r.file}:${r.id}`} className="flex flex-col gap-2">
          <h3 className="text-[0.8125rem] font-semibold">
            {r.standard ? `Standard ${r.file} text` : r.file}
          </h3>
          {r.standard && view.standardHolder ? (
            <p className="text-[0.8125rem]" data-testid="standard-holder">
              {view.standardHolder}
            </p>
          ) : null}
          {(texts.placeholders[r.id] ?? []).map((blank) => (
            <p
              key={blank}
              className="text-[0.8125rem]"
              data-testid="kept-blank"
            >
              This licence, as published, leaves a blank: {blank}. We show it
              unchanged.
            </p>
          ))}
          <pre className="font-mono text-[0.75rem] leading-relaxed break-words whitespace-pre-wrap select-text">
            {texts.texts[r.id]}
          </pre>
        </section>
      ))}
    </section>
  );
}

/**
 * One dialog for a whole page of licence buttons. `open` takes the button
 * that opened it, so closing puts focus back there.
 */
export function useLicenceDialog(load: LoadTexts = loadLicenceTexts) {
  // The last view stays mounted while the dialog closes, so it can animate
  // out and hand focus back.
  const [shown, setShown] = useState<Shown | null>(null);
  const [isOpen, setIsOpen] = useState(false);
  const open = useCallback((view: LicenceView, from: HTMLElement | null) => {
    setShown({ view, from });
    setIsOpen(true);
  }, []);
  const dialog = (
    <Dialog open={isOpen} onOpenChange={setIsOpen}>
      {shown ? (
        <DialogContent
          // break-words: a long path or name wraps instead of widening the
          // dialog past the window.
          className="flex max-h-[85vh] flex-col gap-4 break-words sm:max-w-2xl"
          onCloseAutoFocus={(e) => {
            if (shown.from) {
              e.preventDefault();
              shown.from.focus();
            }
          }}
        >
          <DialogHeader className="pr-10">
            <DialogTitle>{shown.view.title}</DialogTitle>
            <DialogDescription>{shown.view.description}</DialogDescription>
          </DialogHeader>
          <Texts key={shown.view.title} view={shown.view} load={load} />
        </DialogContent>
      ) : null}
    </Dialog>
  );
  return { open, dialog };
}
