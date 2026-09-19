import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import { invoke } from "@tauri-apps/api/core";
import { LazyStore } from "@tauri-apps/plugin-store";
import * as React from "react";
import { RPC_PATH } from "./desktopLink";
import { PairScreen } from "./PairScreen";
import { PhoneDesktop } from "./PhoneDesktop";

/**
 * The pinned desktop as the phone's native link reports it (`Paired` in
 * `mobile/src-tauri/src/link_commands.rs`): an address and a fingerprint,
 * never a key or a secret. The pin itself lives in the Keychain.
 */
export type Paired = { host: string; fingerprint: string };

/** An older build kept the whole pairing link, token included, under this key. */
const LEGACY_PAIRING_KEY = "pairing";

export const V1_LINK_MESSAGE =
  "This pairing link is from an older Hylla desktop. Update Hylla on the desktop, then copy the new pairing link.";

// Constructed on first use: the store plugin is the only IPC the mobile shell
// answers, and nothing may reach it before the app mounts.
let store: LazyStore | null = null;
function phoneStore(): LazyStore {
  store ??= new LazyStore("hylla-mobile.json", {
    defaults: {},
    autoSave: false,
  });
  return store;
}

/** Saved explicitly: autoSave is off, and a removed secret must not reappear on relaunch. */
async function dropLegacyPairing(): Promise<void> {
  const s = phoneStore();
  if (!(await s.has(LEGACY_PAIRING_KEY))) return;
  await s.delete(LEGACY_PAIRING_KEY);
  await s.save();
}

/** A v1 link carries its token as `t=`; the native parser would only say "pair again". */
export function isV1Link(link: string): boolean {
  const hash = link.indexOf("#");
  if (hash < 0) return false;
  return link
    .slice(hash + 1)
    .split("&")
    .some((entry) => entry === "t" || entry.startsWith("t="));
}

function isPaired(v: unknown): v is Paired {
  const p = v as Paired | null;
  return (
    typeof p === "object" &&
    p !== null &&
    typeof p.host === "string" &&
    typeof p.fingerprint === "string"
  );
}

async function linkStatus(): Promise<Paired | null> {
  const status = await invoke<unknown>("link_status");
  if (status === null) return null;
  if (!isPaired(status)) {
    throw new Error(
      `link_status answered neither a pinned desktop nor null: ${JSON.stringify(status)}`,
    );
  }
  return status;
}

type State =
  | { kind: "loading" }
  | { kind: "unpaired"; error: string | null }
  | { kind: "confirm"; desktop: Paired }
  | { kind: "paired"; desktop: Paired }
  | { kind: "failed"; error: string };

function message(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

export function MobileApp(): React.ReactElement {
  const [state, setState] = React.useState<State>({ kind: "loading" });

  React.useEffect(() => {
    let live = true;
    Promise.all([linkStatus(), dropLegacyPairing()]).then(
      ([desktop]) => {
        if (!live) return;
        setState(
          desktop
            ? { kind: "paired", desktop }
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

  async function pair(link: string, label: string): Promise<void> {
    if (isV1Link(link)) {
      setState({ kind: "unpaired", error: V1_LINK_MESSAGE });
      return;
    }
    try {
      const desktop = await invoke<unknown>("link_pair", {
        link,
        label,
        path: RPC_PATH,
      });
      if (!isPaired(desktop)) {
        throw new Error(
          `link_pair answered without a pinned desktop: ${JSON.stringify(desktop)}`,
        );
      }
      setState({ kind: "confirm", desktop });
    } catch (e) {
      setState({ kind: "unpaired", error: message(e) });
    }
  }

  async function forget(): Promise<void> {
    try {
      await invoke("link_forget");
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
    case "confirm":
      return (
        <ConfirmDesktop
          desktop={state.desktop}
          onConfirm={() => setState({ kind: "paired", desktop: state.desktop })}
          onForget={forget}
        />
      );
    case "paired":
      return <PhoneDesktop desktop={state.desktop} onForget={forget} />;
  }
}

/**
 * The fingerprint is the user's check that the link reached their own desktop
 * and not something answering on its address.
 */
function ConfirmDesktop({
  desktop,
  onConfirm,
  onForget,
}: {
  desktop: Paired;
  onConfirm: () => void;
  onForget: () => void;
}): React.ReactElement {
  return (
    <main className="flex flex-1 flex-col justify-center gap-6 overflow-y-auto p-6">
      <header className="flex flex-col gap-1">
        <h1 className="text-xl font-semibold">Check the desktop</h1>
        <p className="text-sm text-muted-foreground">
          Compare this fingerprint with the one on the desktop's pairing panel.
        </p>
      </header>
      <dl className="flex flex-col gap-2 text-sm">
        <dt className="text-muted-foreground">Desktop</dt>
        <dd className="font-mono">{desktop.host}</dd>
        <dt className="text-muted-foreground">Fingerprint</dt>
        <dd className="select-text break-all font-mono text-base">
          {desktop.fingerprint}
        </dd>
      </dl>
      <div className="flex flex-col gap-2">
        <Button onClick={onConfirm}>It matches</Button>
        <Button variant="outline" onClick={onForget}>
          Pair with a different desktop
        </Button>
      </div>
    </main>
  );
}
