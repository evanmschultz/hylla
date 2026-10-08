import {
  AlertDialog,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogTitle,
} from "@/components/ui/alert-dialog";
import { Button } from "@/components/ui/button";
import { Fold } from "@/components/ui/fold-bar";
import { REMOTE_PAIR_REQUESTS_EVENT } from "@/lib/remote/PhoneWaiting";
import { osNotify } from "@/modules/agents/lib/notify";
import { openSettingsWindow } from "@/modules/settings/openSettingsWindow";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow, UserAttentionType } from "@tauri-apps/api/window";
import { type JSX, type RefObject, useEffect, useRef, useState } from "react";
import { DENY_FOCUS, type PairRequest } from "./PairingPanel";
import {
  type PhoneLinkSettingsClient,
  tauriPhoneLinkSettingsClient,
} from "./PhoneLinkSettings";
import { PhoneScopeAsk, startsNothing } from "./PhoneScope";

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

/** Who waits, each with its code, Allow and Deny. Deny takes focus. */
function Asking({
  asking,
  busy,
  deny,
  onAnswer,
}: {
  asking: PairRequest[];
  busy: boolean;
  deny: RefObject<HTMLButtonElement | null>;
  onAnswer: (id: string, allow: boolean) => void;
}): JSX.Element {
  return (
    <>
      <AlertDialogTitle className="text-[0.9375rem] font-semibold">
        {asking.length > 1
          ? `${asking.length} phones are waiting. Allow only yours.`
          : `Allow “${asking[0]?.label || "A phone"}” to use this computer?`}
      </AlertDialogTitle>
      <AlertDialogDescription className="text-[0.75rem]">
        {asking.length > 1
          ? "Allow only the one whose code your phone shows."
          : "Allow only if your phone shows:"}
      </AlertDialogDescription>
      {asking.map((request, i) => (
        <div key={request.id} className="flex flex-col gap-3">
          {asking.length > 1 ? (
            <p className="text-[0.8125rem] font-medium">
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
            <Button disabled={busy} onClick={() => onAnswer(request.id, true)}>
              Allow
            </Button>
            <Button
              ref={i === 0 ? deny : undefined}
              variant="outline"
              className={DENY_FOCUS}
              disabled={busy}
              onClick={() => onAnswer(request.id, false)}
            >
              Deny
            </Button>
          </div>
          <Fold
            title="Phone fingerprint"
            className="text-[0.6875rem] text-muted-foreground"
          >
            <code className="select-text break-all font-mono">
              {request.fingerprint}
            </code>
          </Fold>
        </div>
      ))}
    </>
  );
}

/**
 * The owner's Allow or Deny, put in front the moment a phone scans the code,
 * unless a window on screen already shows the code: that window asks in its
 * place, and a second prompt here would sit behind it. Escape puts it away
 * until another phone asks; the status bar still says one waits.
 *
 * An Allow while the phone may start nothing is followed, in the same dialog,
 * by whether it may use the whole app, so no phone is left able only to watch
 * without the owner having chosen that.
 */
export function PairApproval({
  client = tauriPairApprovalClient,
  scope = tauriPhoneLinkSettingsClient,
  openPairing = () => void openSettingsWindow("pairing"),
}: {
  client?: PairApprovalClient;
  /** What the phone may start, read and saved as the Pairing screen does. */
  scope?: PhoneLinkSettingsClient;
  /** Where "Choose less" goes: the list itself. */
  openPairing?: () => void;
}): JSX.Element {
  /** Who waits, and whether a panel on screen asks about them instead. */
  const [shown, setShown] = useState<{
    asking: PairRequest[];
    panel: boolean;
  }>({ asking: [], panel: false });
  const [put, setPut] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<string | null>(null);
  /** A phone just allowed: `ask` once the row says it may start nothing. */
  const [after, setAfter] = useState<{ label: string; ask: boolean } | null>(
    null,
  );
  const told = useRef(new Set<string>());
  const deny = useRef<HTMLButtonElement>(null);
  const allowAll = useRef<HTMLButtonElement>(null);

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
  const open =
    after !== null || (asking.length > 0 && !shown.panel && key !== put);

  const answer = async (id: string, allow: boolean) => {
    const label = asking.find((r) => r.id === id)?.label ?? "";
    setBusy(true);
    setProblem(null);
    try {
      await client.decide(id, allow);
      if (allow) {
        // Held open while the row is read, so the dialog does not blink shut.
        setAfter({ label, ask: false });
        let ask = true;
        try {
          ask = startsNothing(await scope.settings());
        } catch (e) {
          // Unknown means ask: an explicit question beats a list nobody chose.
          setProblem(`Couldn't read what the phone may start.\n${message(e)}`);
        }
        setAfter(ask ? { label, ask: true } : null);
      }
    } catch (e) {
      setProblem(message(e));
    } finally {
      setBusy(false);
    }
  };

  // The dialog fades out after it closes, and what it shows meanwhile is
  // read: it keeps the question it last asked rather than a list emptied by
  // the very answer that closed it.
  const lastAsked = useRef({ after, asking });
  if (open) lastAsked.current = { after, asking };
  const view = lastAsked.current;

  const scoped = after?.ask === true;
  // The scope question takes the dialog it follows, so focus moves by hand.
  useEffect(() => {
    if (scoped) allowAll.current?.focus();
  }, [scoped]);

  return (
    <AlertDialog
      open={open}
      onOpenChange={(next) => {
        if (next) return;
        setPut(key);
        setAfter(null);
      }}
    >
      <AlertDialogContent
        data-testid="pair-approval"
        onOpenAutoFocus={(e) => {
          e.preventDefault();
          (after?.ask ? allowAll : deny).current?.focus();
        }}
      >
        {view.after !== null ? (
          view.after.ask ? (
            <PhoneScopeAsk
              client={scope}
              label={view.after.label}
              allowRef={allowAll}
              Heading={AlertDialogTitle}
              onDone={() => setAfter(null)}
              onChooseLess={() => {
                setAfter(null);
                openPairing();
              }}
            />
          ) : (
            <AlertDialogTitle
              role="status"
              className="text-[0.9375rem] font-semibold"
            >
              Allowed “{view.after.label || "A phone"}”.
            </AlertDialogTitle>
          )
        ) : (
          <Asking
            asking={view.asking}
            busy={busy}
            deny={deny}
            onAnswer={(id, allow) => void answer(id, allow)}
          />
        )}
        {problem !== null ? (
          <p
            role="alert"
            data-tone="error"
            className="whitespace-pre-line text-[0.75rem] text-destructive"
          >
            {problem}
          </p>
        ) : null}
      </AlertDialogContent>
    </AlertDialog>
  );
}
