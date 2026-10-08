import { Alert, AlertDescription } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { thisDevice } from "@/modules/sidebar/lib/desktopSession";
import { ArrowRight01Icon } from "@hugeicons/core-free-icons";
import { HugeiconsIcon } from "@hugeicons/react";
import {
  checkPermissions,
  Format,
  openAppSettings,
  scan,
} from "@tauri-apps/plugin-barcode-scanner";
import * as React from "react";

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

type Props = {
  /** Resolves once the pairing is over, whichever way it went. */
  onPair: (link: string, label: string) => Promise<void>;
  /** Ends a pairing still waiting for the computer's Allow. */
  onCancel: () => void;
  error: string | null;
  /** Shown while waiting; the computer's Allow card carries the same code. */
  matchCode?: string | null;
  scanner?: Scanner;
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
  matchCode = null,
  scanner = camera,
}: Props): React.ReactElement {
  const [code, setCode] = React.useState("");
  // The computer asks the owner about the phone by this name.
  const [label, setLabel] = React.useState(thisDevice);
  const [waiting, setWaiting] = React.useState(false);
  const [scanProblem, setScanProblem] = React.useState<ScanProblem>(null);
  const [moreOpen, setMoreOpen] = React.useState(false);
  const trimmed = code.trim();
  const name = label.trim() || thisDevice();

  async function pair(link: string): Promise<void> {
    // A scan that failed before this try is not this try's outcome.
    setScanProblem(null);
    setWaiting(true);
    try {
      await onPair(link, name);
    } finally {
      setWaiting(false);
    }
  }

  // The scanned secret goes straight to pairing: never into the visible input,
  // the store, or a log, and not trimmed, so the desktop's bytes are what pair.
  async function scanAndPair(): Promise<void> {
    if (waiting) return;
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
    if (!trimmed || waiting) return;
    await pair(trimmed);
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
              <h1 className="text-2xl font-semibold">Connecting…</h1>
            </div>
          </>
        ) : (
          <>
            <div role="status">
              <h1 className="text-2xl font-semibold">
                Approve on your computer
              </h1>
            </div>
            <p className="text-base">Allow it only if the computer shows:</p>
            <p
              data-testid="pair-match-code"
              className="font-mono text-5xl font-semibold tracking-wider"
            >
              {matchCode}
            </p>
          </>
        )}
        <Button size="touch" variant="outline" onClick={onCancel}>
          Cancel
        </Button>
      </main>
    );
  }

  return (
    <main className="flex flex-1 flex-col gap-5 overflow-y-auto p-5 pt-8">
      <h1 className="text-2xl font-semibold">Pair with your computer</h1>
      <p className="text-base">On the computer: Settings, then Pairing.</p>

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
          <AlertDescription>{error}</AlertDescription>
        </Alert>
      ) : null}

      <details
        className="text-base"
        onToggle={(e) => setMoreOpen(e.currentTarget.open)}
      >
        {/* A flex summary drops the browser's own marker, so it draws one:
            without it More reads as a label, not something that opens. */}
        <summary className="flex min-h-(--touch-target) cursor-pointer list-none items-center gap-2 [&::-webkit-details-marker]:hidden">
          <span
            data-disclosure-marker
            aria-hidden="true"
            className={`flex transition-transform motion-reduce:transition-none${
              moreOpen ? " rotate-90" : ""
            }`}
          >
            {/* Drawn in the text colour: iOS shows a ▶ character as a colour
                emoji tile. */}
            <HugeiconsIcon icon={ArrowRight01Icon} size={16} strokeWidth={2} />
          </span>
          More
        </summary>
        <div className="flex flex-col gap-5 pt-2">
          {/* Prefilled, so it is a thing to change rather than a thing to do. */}
          <div className="flex flex-col gap-2">
            <label htmlFor="device-name" className="font-medium">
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
            <label htmlFor="pairing-link" className="font-medium">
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
              <p id="pair-wait" className="text-sm text-muted-foreground">
                Paste the pairing link first.
              </p>
            )}
          </form>
          {/* The link is an http URL: the Camera app would open it in Safari and keep the secret in history. */}
          <p className="text-sm text-muted-foreground">
            Scan in Hylla, not the Camera app.
          </p>
        </div>
      </details>
    </main>
  );
}
