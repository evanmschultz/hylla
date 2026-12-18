import { Alert, AlertDescription } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import { Fold } from "@/components/ui/fold-bar";
import { More } from "@/components/ui/fold-more";
import { Input } from "@/components/ui/input";
import { useBack } from "@/lib/back";
import { thisDevice } from "@/modules/sidebar/lib/desktopSession";
import { ArrowLeft01Icon } from "@hugeicons/core-free-icons";
import { HugeiconsIcon } from "@hugeicons/react";
import {
  checkPermissions,
  Format,
  openAppSettings,
  scan,
} from "@tauri-apps/plugin-barcode-scanner";
import * as React from "react";
import type { CameraOffer } from "./QuestionLinks";

/** The phone's camera, as the pair screen uses it. */
export interface Scanner {
  /** Resolves to the QR's text exactly as encoded; rejects on cancel or a refused camera. */
  scan(): Promise<string>;
  /** The camera is refused for this app, so only Settings can fix it. */
  blocked(): Promise<boolean>;
  openSettings(): Promise<void>;
}

// Non-windowed: the plugin opens its own camera view, so the React tree never
// needs a transparent background to show the feed.
const camera: Scanner = {
  scan: async () => (await scan({ formats: [Format.QRCode] })).content,
  blocked: async () => (await checkPermissions()) === "denied",
  openSettings: () => openAppSettings(),
};

function focusHeading(node: HTMLHeadingElement | null) {
  node?.focus();
}

function OfferDetails({ offer }: { offer: CameraOffer }) {
  return (
    <div className="flex flex-col gap-2 break-all">
      <h2 tabIndex={-1} ref={focusHeading}>
        Review pairing link
      </h2>
      <span>
        Check these addresses and the key fingerprint against your computer.
      </span>
      {offer.hosts.map((host) => (
        <code key={host}>{host}</code>
      ))}
      <code>{offer.fingerprint}</code>
    </div>
  );
}

type Props = {
  /** Resolves once the pairing is over, whichever way it went. */
  onPair: (link: string, label: string) => Promise<void>;
  /** Ends a pairing still waiting for the computer's Allow. */
  onCancel: () => void;
  error: string | null;
  /** The cause behind `error`, folded under it: a reader acts on the line, not on this. */
  errorDetail?: string | null;
  /** Shown while waiting; the computer's Allow card carries the same code. */
  matchCode?: string | null;
  cameraOffer?: CameraOffer | null;
  onUseOffer?: (offer: CameraOffer, label: string) => Promise<void>;
  onDismissOffer?: (handle: string) => void;
  scanner?: Scanner;
  /**
   * The way back to the pairing this screen was opened from, still in place
   * until a new one starts; `label` names where it goes.
   */
  back?: { label: string; onBack: () => void };
  /**
   * Asked before a link is tried. A no leaves the screen as it was, with a
   * typed link still in its field.
   */
  beforePair?: (link: string) => Promise<boolean>;
  /** What a sign-out could not delete, shown on every view of this screen. */
  notice?: React.ReactNode;
};

function message(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

type ScanProblem = "blocked" | "failed" | null;

/** The computer shows the code; the phone scans it, or pastes the link under More. */
export function PairScreen({
  onPair,
  onCancel,
  error,
  errorDetail = null,
  matchCode = null,
  cameraOffer,
  onUseOffer,
  onDismissOffer,
  scanner = camera,
  back,
  beforePair,
  notice = null,
}: Props): React.ReactElement {
  const [code, setCode] = React.useState("");
  // The computer asks the owner about the phone by this name.
  const [label, setLabel] = React.useState(thisDevice);
  const [waiting, setWaiting] = React.useState(false);
  const [asking, setAsking] = React.useState(false);
  const [scanProblem, setScanProblem] = React.useState<ScanProblem>(null);
  const [moreOpen, setMoreOpen] = React.useState(false);
  const trimmed = code.trim();
  const name = label.trim() || thisDevice();
  // The swipe in from the left edge is the same back as the arrow, exactly
  // while the arrow shows and no ask covers it.
  useBack(() => back?.onBack(), back !== undefined && !waiting && !asking);

  /** Whether the link was tried: a no to `beforePair` tries nothing. */
  async function pair(link: string): Promise<boolean> {
    // A scan that failed before this try is not this try's outcome.
    setScanProblem(null);
    if (beforePair !== undefined) {
      setAsking(true);
      const yes = await beforePair(link).finally(() => setAsking(false));
      if (!yes) return false;
    }
    setWaiting(true);
    try {
      await onPair(link, name);
    } finally {
      setWaiting(false);
    }
    return true;
  }

  // The scanned secret goes straight to pairing: never into the visible input,
  // the store, or a log, and not trimmed, so the desktop's bytes are what pair.
  async function scanAndPair(): Promise<void> {
    if (waiting || asking) return;
    setScanProblem(null);
    let link: string;
    try {
      link = await scanner.scan();
    } catch (e) {
      // Cancelling the camera is a choice, not a fault.
      if (/cancel/i.test(message(e))) return;
      const blocked = await scanner.blocked().catch(() => false);
      setScanProblem(blocked ? "blocked" : "failed");
      return;
    }
    await pair(link);
  }

  async function submit(e: React.FormEvent): Promise<void> {
    e.preventDefault();
    if (!trimmed || waiting || asking) return;
    // Once tried, the link is spent whichever way it went. Left in the dotted
    // field, the next link, inserted by a keyboard rather than pasted, would
    // run on after it into one no computer made. One never tried stays.
    if (await pair(trimmed)) setCode("");
  }

  // The live region wraps the heading rather than replacing its role: a heading
  // given `role="status"` stops being a heading to a screen reader.
  if (waiting) {
    return (
      <main className="flex flex-1 flex-col justify-center gap-5 p-6">
        {matchCode === null ? (
          <>
            <div
              aria-hidden="true"
              className="size-8 animate-spin rounded-full border-2 border-muted border-t-foreground motion-reduce:animate-none"
            />
            <div role="status">
              <h1 className="text-page">Connecting…</h1>
            </div>
          </>
        ) : (
          <>
            <div role="status">
              <h1 className="text-page">Approve on your computer</h1>
            </div>
            <p className="text-body">Allow it only if the computer shows:</p>
            <p
              data-testid="pair-match-code"
              className="font-mono text-page tracking-wider"
            >
              {matchCode}
            </p>
          </>
        )}
        <Button size="touch" variant="outline" onClick={onCancel}>
          Cancel
        </Button>
        {notice}
      </main>
    );
  }

  return (
    <main className="flex flex-1 flex-col gap-5 overflow-y-auto p-5 pt-8">
      {/* First in reading order, where a back sits on every phone screen, and
          named for where it goes rather than a bare arrow. */}
      {back ? (
        <Button
          variant="outline"
          size="touch"
          className="self-start"
          data-testid="pair-back"
          onClick={back.onBack}
        >
          <HugeiconsIcon icon={ArrowLeft01Icon} aria-hidden="true" />
          {back.label}
        </Button>
      ) : null}
      <h1 className="text-page">Pair with your computer</h1>
      <p className="text-body">On the computer: Settings, then Pairing.</p>

      {notice}

      {cameraOffer && onUseOffer && (
        <section
          key={cameraOffer.handle}
          className="flex flex-col gap-3"
          aria-label="Pairing link"
        >
          <OfferDetails offer={cameraOffer} />
          <Button
            type="button"
            size="touch"
            disabled={asking || waiting}
            onClick={async () => {
              setWaiting(true);
              try {
                await onUseOffer(cameraOffer, name);
              } finally {
                setWaiting(false);
              }
            }}
          >
            Use pairing link
          </Button>
          <Button
            type="button"
            variant="outline"
            size="touch"
            disabled={asking || waiting}
            onClick={() => onDismissOffer?.(cameraOffer.handle)}
          >
            Dismiss pairing link
          </Button>
        </section>
      )}
      <Button type="button" size="touch" onClick={() => void scanAndPair()}>
        Scan QR code
      </Button>

      {scanProblem === "blocked" ? (
        <Alert variant="destructive" data-tone="error">
          <AlertDescription className="flex flex-col gap-3">
            <span>Camera blocked. Allow it in Settings.</span>
            <Button
              variant="outline"
              size="touch"
              onClick={() => void scanner.openSettings()}
            >
              Open Settings
            </Button>
          </AlertDescription>
        </Alert>
      ) : scanProblem === "failed" ? (
        <Alert variant="destructive" data-tone="error">
          <AlertDescription>
            Couldn't scan. Try again, or paste the link under More.
          </AlertDescription>
        </Alert>
      ) : null}

      {error ? (
        <Alert variant="destructive" data-tone="error">
          <AlertDescription className="flex flex-col gap-2">
            <span>{error}</span>
            {errorDetail ? (
              <More title="Details" testId="pair-error-detail">
                {errorDetail}
              </More>
            ) : null}
          </AlertDescription>
        </Alert>
      ) : null}

      {/* Kept open across a try, so a refused link is replaced where it was typed. */}
      <Fold
        title="More"
        className="text-body"
        testId="pair-more"
        folded={!moreOpen}
        onFoldedChange={(folded) => setMoreOpen(!folded)}
      >
        <div className="flex flex-col gap-5 pt-2">
          {/* Prefilled, so it is a thing to change rather than a thing to do. */}
          <div className="flex flex-col gap-2">
            <label htmlFor="device-name" className="text-label">
              Device name
            </label>
            <Input
              id="device-name"
              value={label}
              onChange={(e) => setLabel(e.target.value)}
              className="h-(--touch-target)"
              autoComplete="off"
              enterKeyHint="done"
            />
          </div>
          <form className="flex flex-col gap-2" onSubmit={submit}>
            <label htmlFor="pairing-link" className="text-label">
              No camera? Paste the pairing link
            </label>
            <Input
              id="pairing-link"
              value={code}
              onChange={(e) => {
                setCode(e.target.value);
                setScanProblem(null);
              }}
              // The field holds one link and shows only dots, so a second
              // paste must replace the first. Appended, the two read as one
              // link no desktop made, refused every time with nothing on the
              // glass to show why.
              onPaste={(e) => {
                const pasted = e.clipboardData.getData("text");
                if (pasted === "") return;
                e.preventDefault();
                setCode(pasted.trim());
                setScanProblem(null);
              }}
              autoCapitalize="off"
              autoCorrect="off"
              autoComplete="off"
              spellCheck={false}
              enterKeyHint="go"
              placeholder="From Copy link on the computer"
              className="h-(--touch-target)"
              // The link carries a one-time secret. The platform's secure
              // field hides it from a shoulder, a screenshot AND accessibility
              // tools; dots drawn over a plain field still read it out whole.
              type="password"
            />
            <Button
              type="submit"
              size="touch"
              variant="outline"
              disabled={!trimmed}
              aria-describedby={trimmed ? undefined : "pair-wait"}
            >
              Pair
            </Button>
            {trimmed ? null : (
              <p id="pair-wait" className="text-small text-muted-foreground">
                Paste the pairing link first.
              </p>
            )}
          </form>
          <p className="text-small text-muted-foreground">
            If Camera offers to open a browser, scan in Hylla instead.
          </p>
        </div>
      </Fold>
    </main>
  );
}
