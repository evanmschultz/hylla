import {
  AlertDialog,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogTitle,
} from "@/components/ui/alert-dialog";
import { Button } from "@/components/ui/button";
import { REMOTE_PAIR_REQUESTS_EVENT } from "@/lib/remote/PhoneWaiting";
import { osNotify } from "@/modules/agents/lib/notify";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow, UserAttentionType } from "@tauri-apps/api/window";
import { type JSX, useEffect, useRef, useState } from "react";
import { DENY_FOCUS, type PairRequest } from "./PairingPanel";

export interface PairApprovalClient {
  /** Phones waiting for Allow or Deny now. */
  waiting(): Promise<PairRequest[]>;
  /** Every change, with the whole new list. */
  onChange(listener: (now: PairRequest[]) => void): Promise<() => void>;
  decide(id: string, allow: boolean): Promise<void>;
  /** Reaches the owner outside the window: a system notification and a dock bounce. */
  alert(request: PairRequest): Promise<void>;
  /** This window is the one in front. */
  focused(): boolean;
  /** Whether a window on screen shows the code and asks in its place. */
  answeredIn(): Promise<AnsweredIn>;
  /** This window came to the front: a Settings window closed over a waiting phone hands the question back here. */
  onFocus(listener: () => void): () => void;
}

/** `AnsweredIn` in `src-tauri/src/pair_approval.rs`. */
export interface AnsweredIn {
  panel: boolean;
  focused: boolean;
}

function isAnsweredIn(v: unknown): v is AnsweredIn {
  const a = v as AnsweredIn | null;
  return (
    typeof a === "object" &&
    a !== null &&
    typeof a.panel === "boolean" &&
    typeof a.focused === "boolean"
  );
}

function isRequest(v: unknown): v is PairRequest {
  const r = v as PairRequest | null;
  return (
    typeof r === "object" &&
    r !== null &&
    typeof r.id === "string" &&
    typeof r.label === "string" &&
    typeof r.code === "string" &&
    typeof r.fingerprint === "string"
  );
}

/** A malformed payload is a backend fault, and is thrown rather than read as nobody waiting. */
function requests(v: unknown): PairRequest[] {
  if (Array.isArray(v) && v.every(isRequest)) return v;
  throw new Error(`Phones waiting came back malformed: ${JSON.stringify(v)}`);
}

export const tauriPairApprovalClient: PairApprovalClient = {
  waiting: async () => requests(await invoke<unknown>("remote_pair_requests")),
  onChange: (listener) =>
    listen<unknown>(REMOTE_PAIR_REQUESTS_EVENT, (event) =>
      listener(requests(event.payload)),
    ),
  decide: async (id, allow) => {
    await invoke("remote_pairing_decide", { id, allow });
  },
  alert: async (request) => {
    await osNotify(
      "A phone wants to pair",
      `Code ${request.code}. Open Hylla to allow or deny.`,
    );
    await getCurrentWindow().requestUserAttention(
      UserAttentionType.Informational,
    );
  },
  focused: () => document.hasFocus(),
  answeredIn: async () => {
    const where = await invoke<unknown>("remote_pair_answered_in");
    if (isAnsweredIn(where)) return where;
    throw new Error(
      `Where a phone is answered came back malformed: ${JSON.stringify(where)}`,
    );
  },
  onFocus: (listener) => {
    window.addEventListener("focus", listener);
    return () => window.removeEventListener("focus", listener);
  },
};

function message(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

/**
 * The owner's Allow or Deny, put in front the moment a phone scans the code,
 * unless a window on screen already shows the code: that window asks in its
 * place, and a second prompt here would sit behind it. Escape puts it away
 * until another phone asks; the status bar still says one waits.
 */
export function PairApproval({
  client = tauriPairApprovalClient,
}: {
  client?: PairApprovalClient;
}): JSX.Element {
  /** Who waits, and whether a panel on screen asks about them instead. */
  const [shown, setShown] = useState<{
    asking: PairRequest[];
    panel: boolean;
  }>({ asking: [], panel: false });
  const [put, setPut] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<string | null>(null);
  const told = useRef(new Set<string>());
  const deny = useRef<HTMLButtonElement>(null);

  useEffect(() => {
    let live = true;
    let heard = false;
    /** Only the newest look counts: an older answer is about a list that moved on. */
    let looked = 0;
    let last: PairRequest[] = [];
    const take = (now: PairRequest[]) => {
      last = now;
      const fresh = now.filter((r) => !told.current.has(r.id));
      for (const r of fresh) told.current.add(r.id);
      if (now.length === 0) {
        looked += 1;
        setShown({ asking: now, panel: false });
        return;
      }
      const look = ++looked;
      client.answeredIn().then(
        (where) => {
          if (!live || look !== looked) return;
          setShown({ asking: now, panel: where.panel });
          const inFront = where.panel ? where.focused : client.focused();
          if (inFront) return;
          for (const r of fresh) {
            client.alert(r).catch((e: unknown) => {
              if (live)
                setProblem(`Couldn't send a notification.\n${message(e)}`);
            });
          }
        },
        (e: unknown) => {
          if (!live || look !== looked) return;
          // Unknown means ask here: a prompt too many beats none at all.
          setShown({ asking: now, panel: false });
          setProblem(message(e));
        },
      );
    };
    client.waiting().then(
      (now) => {
        if (live && !heard) take(now);
      },
      (e: unknown) => {
        if (live && !heard) setProblem(message(e));
      },
    );
    const stop = client.onChange((now) => {
      if (!live) return;
      heard = true;
      take(now);
    });
    stop.catch((e: unknown) => {
      if (live) setProblem(message(e));
    });
    const unfocus = client.onFocus(() => {
      if (live && last.length > 0) take(last);
    });
    return () => {
      live = false;
      unfocus();
      stop.then(
        (unlisten) => unlisten(),
        () => {},
      );
    };
  }, [client]);

  const asking = shown.asking;
  const key = asking.map((r) => r.id).join(",");
  const open = asking.length > 0 && !shown.panel && key !== put;

  const answer = async (id: string, allow: boolean) => {
    setBusy(true);
    setProblem(null);
    try {
      await client.decide(id, allow);
    } catch (e) {
      setProblem(message(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <AlertDialog
      open={open}
      onOpenChange={(next) => {
        if (!next) setPut(key);
      }}
    >
      <AlertDialogContent
        data-testid="pair-approval"
        onOpenAutoFocus={(e) => {
          e.preventDefault();
          deny.current?.focus();
        }}
      >
        <AlertDialogTitle className="text-[15px] font-semibold">
          {asking.length > 1
            ? `${asking.length} phones are waiting. Allow only yours.`
            : `Allow “${asking[0]?.label || "A phone"}” to use this computer?`}
        </AlertDialogTitle>
        <AlertDialogDescription className="text-[12px]">
          {asking.length > 1
            ? "Allow only the one whose code your phone shows."
            : "Allow only if your phone shows:"}
        </AlertDialogDescription>
        {asking.map((request, i) => (
          <div key={request.id} className="flex flex-col gap-3">
            {asking.length > 1 ? (
              <p className="text-[13px] font-medium">
                {request.label || "A phone"}
              </p>
            ) : null}
            <p
              data-testid="pair-approval-code"
              className="font-mono text-4xl font-semibold tracking-wider"
            >
              {request.code}
            </p>
            <div className="flex gap-2">
              <Button
                disabled={busy}
                onClick={() => void answer(request.id, true)}
              >
                Allow
              </Button>
              <Button
                ref={i === 0 ? deny : undefined}
                variant="outline"
                className={DENY_FOCUS}
                disabled={busy}
                onClick={() => void answer(request.id, false)}
              >
                Deny
              </Button>
            </div>
            <details className="text-[11px] text-muted-foreground">
              <summary className="cursor-pointer">Phone fingerprint</summary>
              <code className="select-text break-all font-mono">
                {request.fingerprint}
              </code>
            </details>
          </div>
        ))}
        {problem !== null ? (
          <p
            role="alert"
            data-tone="error"
            className="whitespace-pre-line text-[12px] text-destructive"
          >
            {problem}
          </p>
        ) : null}
      </AlertDialogContent>
    </AlertDialog>
  );
}
