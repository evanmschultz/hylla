import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { thisDevice } from "@/modules/sidebar/lib/desktopSession";
import { Format, scan } from "@tauri-apps/plugin-barcode-scanner";
import * as React from "react";

/** Resolves to the QR's text exactly as encoded; rejects on cancel or a refused camera. */
export type ScanQr = () => Promise<string>;

// Non-windowed: the plugin opens its own camera view, so the React tree never
// needs a transparent background to show the feed.
async function scanQr(): Promise<string> {
  return (await scan({ formats: [Format.QRCode] })).content;
}

type Props = {
  onPair: (link: string, label: string) => Promise<void>;
  error: string | null;
  scan?: ScanQr;
};

function message(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

/** The desktop shows the link; the phone scans or pastes it, never guesses it. */
export function PairScreen({
  onPair,
  error,
  scan: scanLink = scanQr,
}: Props): React.ReactElement {
  const [code, setCode] = React.useState("");
  // The desktop lists enrolled phones by this name, and a typist refused by
  // this phone is told it.
  const [label, setLabel] = React.useState(thisDevice);
  const [busy, setBusy] = React.useState(false);
  const [scanError, setScanError] = React.useState<string | null>(null);
  const trimmed = code.trim();
  const name = label.trim();

  async function submit(e: React.FormEvent): Promise<void> {
    e.preventDefault();
    if (!trimmed || !name || busy) return;
    setBusy(true);
    setScanError(null);
    try {
      await onPair(trimmed, name);
    } finally {
      setBusy(false);
    }
  }

  // The scanned secret goes straight to pairing: never into the visible input,
  // the store, or a log, and not trimmed, so the desktop's bytes are what pair.
  async function scanAndPair(): Promise<void> {
    if (!name || busy) return;
    setBusy(true);
    setScanError(null);
    try {
      let link: string;
      try {
        link = await scanLink();
      } catch (e) {
        setScanError(message(e));
        return;
      }
      await onPair(link, name);
    } finally {
      setBusy(false);
    }
  }

  // A grey button that never says why is a dead end; each one names its one
  // missing thing, and the name is what a screen reader reads out too.
  const scanWait = busy ? "Pairing…" : name ? null : "Name this phone first";
  const pairWait = busy
    ? "Pairing…"
    : !trimmed
      ? "Paste the pairing link first"
      : !name
        ? "Name this phone first"
        : null;

  return (
    <main className="flex flex-1 flex-col gap-5 overflow-y-auto p-5 pt-8">
      <h1 className="text-2xl font-semibold">Pair with Hylla</h1>
      <p className="text-base">Run your desktop terminals from this phone.</p>

      <div className="flex flex-col gap-2">
        <Button
          type="button"
          size="lg"
          onClick={() => void scanAndPair()}
          disabled={scanWait !== null}
          aria-describedby={scanWait ? "scan-wait" : undefined}
        >
          Scan QR code
        </Button>
        {scanWait ? (
          <p id="scan-wait" className="text-sm text-muted-foreground">
            {scanWait}
          </p>
        ) : null}
      </div>

      {scanError ? (
        <Alert variant="destructive" data-tone="error">
          <AlertTitle>Scan failed</AlertTitle>
          <AlertDescription>
            {scanError}. Paste the link instead.
          </AlertDescription>
        </Alert>
      ) : null}

      <form className="flex flex-col gap-2" onSubmit={submit}>
        <label htmlFor="pairing-link" className="text-base font-medium">
          Or paste the pairing link
        </label>
        <Input
          id="pairing-link"
          value={code}
          onChange={(e) => setCode(e.target.value)}
          autoCapitalize="off"
          autoCorrect="off"
          autoComplete="off"
          spellCheck={false}
          inputMode="url"
          enterKeyHint="go"
          placeholder="Paste the link from your desktop"
          // The link carries a one-time secret: masked so a shoulder or a screenshot does not carry it.
          className={trimmed ? "[-webkit-text-security:disc]" : undefined}
        />
        <Button
          type="submit"
          size="lg"
          variant="outline"
          disabled={pairWait !== null}
          aria-describedby={pairWait ? "pair-wait" : undefined}
        >
          Pair
        </Button>
        {pairWait ? (
          <p id="pair-wait" className="text-sm text-muted-foreground">
            {pairWait}
          </p>
        ) : null}
      </form>

      {error ? (
        <Alert variant="destructive" data-tone="error">
          <AlertTitle>Pairing failed</AlertTitle>
          <AlertDescription>{error}</AlertDescription>
        </Alert>
      ) : null}

      {/* Prefilled, so it is a thing to change rather than a thing to do. */}
      <div className="flex flex-col gap-2">
        <label htmlFor="device-name" className="text-base font-medium">
          This phone's name
        </label>
        <Input
          id="device-name"
          value={label}
          onChange={(e) => setLabel(e.target.value)}
          autoComplete="off"
          enterKeyHint="done"
        />
      </div>

      <details className="text-sm text-muted-foreground">
        <summary className="cursor-pointer py-2 text-base text-foreground">
          Where is the QR code?
        </summary>
        <ul className="flex flex-col gap-2 pt-1">
          <li>On the desktop: Hylla Settings, then Pairing.</li>
          {/* The link is an http URL: the Camera app would open it in Safari and keep the secret in history. */}
          <li>Scan it here, not with the Camera app.</li>
          <li>No camera? Copy the link and paste it above.</li>
          <li>The link is hidden once pasted.</li>
        </ul>
      </details>
    </main>
  );
}
