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

  return (
    <main className="flex flex-1 flex-col justify-center gap-6 overflow-y-auto p-6">
      <header className="flex flex-col gap-1">
        <h1 className="text-xl font-semibold">Pair with Hylla</h1>
        <p className="text-sm text-muted-foreground">
          Use this phone to watch and type into the terminals open in Hylla on
          your desktop.
        </p>
      </header>
      <ol className="flex list-decimal flex-col gap-1 pl-5 text-sm text-muted-foreground">
        <li>On the desktop, open Hylla Settings → Pairing and show the QR code.</li>
        {/* The link is an http URL: the Camera app would open it in Safari and keep the secret in history. */}
        <li>Tap Scan QR code here. Scan from inside Hylla, not the Camera app.</li>
        <li>No camera? Copy the pairing link instead and paste it below.</li>
      </ol>
      {/* Above both paths: scanning pairs at once, so the name must be settled first. */}
      <div className="flex flex-col gap-3">
        <label htmlFor="device-name" className="text-sm font-medium">
          Device name
        </label>
        <Input
          id="device-name"
          value={label}
          onChange={(e) => setLabel(e.target.value)}
          autoComplete="off"
          enterKeyHint="done"
        />
      </div>
      <Button
        type="button"
        onClick={() => void scanAndPair()}
        disabled={!name || busy}
      >
        Scan QR code
      </Button>
      {scanError ? (
        <Alert variant="destructive" data-tone="error">
          <AlertTitle>Scan failed</AlertTitle>
          <AlertDescription>
            {scanError}. Paste the pairing link below instead.
          </AlertDescription>
        </Alert>
      ) : null}
      <form className="flex flex-col gap-3" onSubmit={submit}>
        <label htmlFor="pairing-link" className="text-sm font-medium">
          Pairing link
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
          placeholder="http://…/#v=2&k=…&p=…"
          // The link carries a one-time secret: masked so a shoulder or a screenshot does not carry it.
          className={trimmed ? "[-webkit-text-security:disc]" : undefined}
        />
        <p className="text-xs text-muted-foreground">
          Pairing link from the desktop (hidden once pasted)
        </p>
        <Button
          type="submit"
          variant="outline"
          disabled={!trimmed || !name || busy}
        >
          Pair
        </Button>
      </form>
      {error ? (
        <Alert variant="destructive" data-tone="error">
          <AlertTitle>Pairing failed</AlertTitle>
          <AlertDescription>{error}</AlertDescription>
        </Alert>
      ) : null}
    </main>
  );
}
