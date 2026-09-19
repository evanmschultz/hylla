import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { parsePairingLink } from "@/lib/remote/connection";
import { LazyStore } from "@tauri-apps/plugin-store";
import * as React from "react";
import { PairScreen } from "./PairScreen";
import { PhoneDesktop } from "./PhoneDesktop";

/** `link` is the desktop's `http://host:port/#t=<64 hex>`; kept whole so the endpoint re-derives through the one parser. */
export type Pairing = { link: string };

const PAIRING_KEY = "pairing";

// Constructed on first use: the store plugin is the only IPC the mobile shell
// answers, and nothing may reach it before the app mounts.
let store: LazyStore | null = null;
function pairingStore(): LazyStore {
  store ??= new LazyStore("hylla-mobile.json", {
    defaults: {},
    autoSave: false,
  });
  return store;
}

/** Throws the parser's ConnectionError: the pair screen shows its message verbatim. */
export function toPairing(link: string): Pairing {
  parsePairingLink(link);
  return { link };
}

function asPairing(value: unknown): Pairing | null {
  if (value === undefined || value === null) return null;
  const link =
    typeof value === "object" ? (value as { link?: unknown }).link : undefined;
  if (typeof link === "string") {
    try {
      return toPairing(link);
    } catch (e) {
      throw new Error(
        `stored pairing is malformed (${message(e)}); pair again`,
      );
    }
  }
  throw new Error("stored pairing is malformed; pair again");
}

export async function loadPairing(): Promise<Pairing | null> {
  return asPairing(await pairingStore().get<unknown>(PAIRING_KEY));
}

export async function savePairing(pairing: Pairing): Promise<void> {
  const s = pairingStore();
  await s.set(PAIRING_KEY, pairing);
  await s.save();
}

/** Saved explicitly: autoSave is off, and a forgotten pairing must not reappear on relaunch. */
export async function clearPairing(): Promise<void> {
  const s = pairingStore();
  await s.delete(PAIRING_KEY);
  await s.save();
}

type State =
  | { kind: "loading" }
  | { kind: "unpaired"; error: string | null }
  | { kind: "paired"; pairing: Pairing }
  | { kind: "failed"; error: string };

function message(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

export function MobileApp(): React.ReactElement {
  const [state, setState] = React.useState<State>({ kind: "loading" });

  React.useEffect(() => {
    let live = true;
    loadPairing().then(
      (pairing) => {
        if (!live) return;
        setState(
          pairing
            ? { kind: "paired", pairing }
            : { kind: "unpaired", error: null },
        );
      },
      (e: unknown) => {
        if (live) setState({ kind: "failed", error: message(e) });
      },
    );
    return () => {
      live = false;
    };
  }, []);

  async function pair(link: string): Promise<void> {
    try {
      const pairing = toPairing(link);
      await savePairing(pairing);
      setState({ kind: "paired", pairing });
    } catch (e) {
      setState({ kind: "unpaired", error: message(e) });
    }
  }

  async function forget(): Promise<void> {
    try {
      await clearPairing();
      setState({ kind: "unpaired", error: null });
    } catch (e) {
      setState({ kind: "failed", error: message(e) });
    }
  }

  switch (state.kind) {
    case "loading":
      return (
        <div className="flex-1" role="status" aria-label="Loading pairing" />
      );
    case "failed":
      return (
        <div className="flex flex-1 items-center justify-center p-6">
          <Alert variant="destructive" data-tone="error">
            <AlertTitle>Could not read pairing</AlertTitle>
            <AlertDescription>{state.error}</AlertDescription>
          </Alert>
        </div>
      );
    case "unpaired":
      return <PairScreen onPair={pair} error={state.error} />;
    case "paired":
      return <PhoneDesktop link={state.pairing.link} onForget={forget} />;
  }
}
