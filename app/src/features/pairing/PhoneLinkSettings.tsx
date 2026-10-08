import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Switch } from "@/components/ui/switch";
import { Textarea } from "@/components/ui/textarea";
import type { PairingStatus } from "@/lib/remote/phoneLink";
import { invoke } from "@tauri-apps/api/core";
import {
  type JSX,
  type ReactNode,
  useCallback,
  useEffect,
  useId,
  useRef,
  useState,
} from "react";

/** `PhoneLinkTuning` in `crates/hylla-settings/src/phone_link.rs`. */
export type PhoneLinkTuning = Record<string, number | number[] | string[]>;

/** `PhoneLink` in `crates/hylla-settings/src/phone_link.rs`. */
export interface PhoneLinkSettings {
  enabled: boolean;
  /** `ip:port`, IPv6 bracketed. */
  listen: string | null;
  /** Empty: the phone starts nothing of its own. */
  commands: string[];
  tuning: PhoneLinkTuning;
}

/** `PhoneLinkSettingsView` in `src-tauri/src/lib.rs`. */
export interface PhoneLinkSettingsView {
  /** `null`: no row saved yet, or it cannot be read; the link is off. */
  settings: PhoneLinkSettings | null;
  /** Why the stored row cannot be read; a save replaces it. */
  unreadable: string | null;
  /** A listener is up now; `settings.enabled` is only what was asked for. */
  listening: boolean;
  /** A listener came up for this row and is gone: stopped, not never started. */
  stopped: boolean;
  /** Why a link that is on is not listening, in words for the switch's line. */
  problem: string | null;
  shipped: PhoneLinkSettings;
  fullAppCommands: string[];
  /** The app's own commands the saved list leaves out. Empty while the phone
   * may start nothing, and for the whole app. */
  missingShipped: string[];
  /** The port an address choice carries when none is typed yet. */
  suggestedPort: number;
  alwaysAllowed: string[];
}

/** `AddressChoice` in `src-tauri/src/phone_link.rs`. */
export interface AddressChoice {
  /** `other`: shared range Tailscale does not claim; named by address alone. */
  kind: "tailscale" | "lan" | "other";
  ip: string;
  /** Its kind is in the declared address order, so turning on may take it. */
  take: boolean;
}

export interface PhoneLinkSettingsClient {
  settings(): Promise<PhoneLinkSettingsView>;
  saveSettings(settings: PhoneLinkSettings): Promise<PhoneLinkSettingsView>;
  /** This computer's own addresses in the declared order. Turning on with
   * none saved takes the first one marked `take`. */
  addresses(): Promise<AddressChoice[]>;
}

/** A problem's first line is what to do; what follows is for whoever digs. */
export function problemHeadline(problem: string): string {
  return problem.split("\n", 1)[0];
}

/** The lines after a problem's first, behind a disclosure; nothing if none. */
export function ProblemDetails({
  problem,
}: {
  problem: string;
}): JSX.Element | null {
  const rest = problem.slice(problemHeadline(problem).length).trim();
  if (rest === "") return null;
  return (
    <details
      data-testid="problem-details"
      className="text-[0.6875rem] text-muted-foreground"
    >
      <summary className="cursor-pointer">Details</summary>
      <code className="select-text break-all font-mono">{rest}</code>
    </details>
  );
}

export const tauriPhoneLinkSettingsClient: PhoneLinkSettingsClient = {
  settings: () => invoke<PhoneLinkSettingsView>("remote_link_settings_show"),
  saveSettings: (settings) =>
    invoke<PhoneLinkSettingsView>("remote_link_settings_save", { settings }),
  addresses: () => invoke<AddressChoice[]>("remote_link_addresses"),
};

/** `null`: nothing is known about it beyond the address itself. */
const KIND_LABEL: Record<AddressChoice["kind"], string | null> = {
  tailscale: "Tailscale",
  lan: "Home network",
  other: null,
};

/** The port already typed, so picking an address never discards it. */
function portOf(listen: string, suggested: number): string {
  const m = /:(\d+)$/.exec(listen.trim());
  return m?.[1] ?? String(suggested);
}

/** Turning on found nothing to take; the typed field is the way on. */
const NO_ADDRESS = [
  "No Tailscale or home network found.",
  "Join Wi-Fi and try again, or type an address under More settings.",
];

/** The declared order decides; a kind it leaves out is never taken unasked. */
function autoPick(found: AddressChoice[], suggested: number): string | null {
  const first = found.find((c) => c.take);
  return first ? `${first.ip}:${suggested}` : null;
}

/** "Tailscale", or `null` when nothing names the address. */
function addressKind(
  listen: string,
  found: AddressChoice[] | null,
): string | null {
  const ip = listen.replace(/:\d+$/, "");
  const kind = (found ?? []).find((c) => c.ip === ip)?.kind;
  return kind ? KIND_LABEL[kind] : null;
}

/**
 * The backend names fields as the row spells them, which MCP callers read;
 * this screen calls `listen` "Address".
 */
function forScreen(line: string): string {
  return line.replace(/^listen:/, "Address:");
}

/** A refused save arrives as `{ errors: string[] }` (`SaveRefused`). */
function refusal(e: unknown): string[] {
  if (
    typeof e === "object" &&
    e !== null &&
    Array.isArray((e as { errors?: unknown }).errors)
  ) {
    return (e as { errors: unknown[] }).errors.map(String).map(forScreen);
  }
  return [forScreen(e instanceof Error ? e.message : String(e))];
}

function parseCommands(text: string): string[] {
  return text
    .split("\n")
    .map((line) => line.trim())
    .filter((line) => line.length > 0);
}

function sameSet(a: string[], b: string[]): boolean {
  const left = new Set(a);
  const right = new Set(b);
  return left.size === right.size && [...left].every((x) => right.has(x));
}

function sameList(a: string[], b: string[]): boolean {
  return a.length === b.length && a.every((x, i) => x === b[i]);
}

/** What the fields held when last filled from the row. */
interface Filled {
  listen: string;
  commands: string;
}

function filledFrom(view: PhoneLinkSettingsView): Filled {
  const s = view.settings ?? view.shipped;
  return { listen: s.listen ?? "", commands: s.commands.join("\n") };
}

/**
 * The switch, then `children` (the code to scan), then the address in use, then
 * everything else folded under More settings. Turning on with no address saved
 * takes this computer's first Tailscale or home address: the offer is one-time
 * and the link sealed, so the address only says where to knock.
 */
export function PhoneLinkSettingsForm({
  client = tauriPhoneLinkSettingsClient,
  onSaved,
  refresh = 0,
  showCommands = 0,
  onProblem,
  onStatus,
  children,
  more,
}: {
  client?: PhoneLinkSettingsClient;
  /** Runs after every save the backend accepted, so the pairing view re-reads. */
  onSaved?: () => void;
  /** A change re-reads the row and whether the link listens: another window,
   * MCP or the watcher can change either. */
  refresh?: number;
  /** A change opens More settings at what the phone may start. */
  showCommands?: number;
  /** The reason shown under the switch, so the page does not repeat it. */
  onProblem?: (problem: string | null) => void;
  /** Where the switch stands, for the header dot; `null` until read. */
  onStatus?: (status: PairingStatus | null) => void;
  /** Under the switch: what a phone acts on. */
  children?: ReactNode;
  /** The end of More settings. */
  more?: ReactNode;
}): JSX.Element {
  const [view, setView] = useState<PhoneLinkSettingsView | null>(null);
  const [listen, setListen] = useState("");
  const [commands, setCommands] = useState("");
  const [errors, setErrors] = useState<string[]>([]);
  /** The errors shown are about the address, so the field is marked invalid. */
  const [addressWrong, setAddressWrong] = useState(false);
  const [saved, setSaved] = useState<string | null>(null);
  /** Which way the switch is going while a save is in flight. */
  const [busy, setBusy] = useState<"on" | "off" | "save" | null>(null);
  /** Set before the first await, so a second press in the same tick — before
   * `busy` re-renders — still sends nothing. */
  const inFlight = useRef(false);
  const [choices, setChoices] = useState<AddressChoice[] | null>(null);
  /** The lookup itself, so turning on before it lands still waits for it. */
  const found = useRef<Promise<AddressChoice[]>>(Promise.resolve([]));
  const [lookupError, setLookupError] = useState<string | null>(null);
  const [moreOpen, setMoreOpen] = useState(false);
  /** How many commands the last "Allow" added; `null` until one is pressed. */
  const [allowed, setAllowed] = useState<number | null>(null);
  const filled = useRef<Filled>({ listen: "", commands: "" });
  const addressRef = useRef<HTMLInputElement>(null);
  const switchRef = useRef<HTMLButtonElement>(null);
  const commandsRef = useRef<HTMLFieldSetElement>(null);
  const addressId = useId();
  const commandsId = useId();
  const hintId = useId();
  const errorsId = useId();

  const current = view?.settings ?? view?.shipped ?? null;

  const adopt = useCallback((next: PhoneLinkSettingsView) => {
    setView(next);
    const f = filledFrom(next);
    filled.current = f;
    setListen(f.listen);
    setCommands(f.commands);
  }, []);

  useEffect(() => {
    let live = true;
    client.settings().then(
      (next) => live && adopt(next),
      (e) => live && setErrors(refusal(e)),
    );
    // A failed lookup loses the shortcuts, never the field: typing still works.
    const lookup = client.addresses().catch((e: unknown) => {
      if (live) setLookupError(e instanceof Error ? e.message : String(e));
      return [] as AddressChoice[];
    });
    found.current = lookup;
    void lookup.then((got) => live && setChoices(got));
    return () => {
      live = false;
    };
  }, [client, adopt]);

  // The whole row is re-read, so the switch and Save follow a change made
  // elsewhere; a field the user is editing keeps what they typed.
  useEffect(() => {
    if (refresh === 0) return;
    let live = true;
    client.settings().then(
      (next) => {
        if (!live) return;
        const was = filled.current;
        const f = filledFrom(next);
        filled.current = f;
        setListen((typed) => (typed === was.listen ? f.listen : typed));
        setCommands((typed) => (typed === was.commands ? f.commands : typed));
        setView(next);
      },
      () => {},
    );
    return () => {
      live = false;
    };
  }, [client, refresh]);

  const problem = view?.problem ?? null;
  useEffect(() => {
    onProblem?.(problem);
  }, [onProblem, problem]);

  const refuse = (lines: string[], aboutAddress: boolean) => {
    setSaved(null);
    setErrors(lines);
    setAddressWrong(aboutAddress);
  };

  /** An edit makes "Saved." untrue until the next save. */
  const editListen = (value: string) => {
    setSaved(null);
    setListen(value);
  };
  const editCommands = (value: string) => {
    setSaved(null);
    setCommands(value);
  };

  /** Opens More settings at the address field. */
  const changeAddress = () => {
    setMoreOpen(true);
    // After the open renders, or the focus lands on a hidden field.
    setTimeout(() => addressRef.current?.focus(), 0);
  };

  /** Opens More settings at what the phone may start. */
  const openCommands = useCallback(() => {
    setMoreOpen(true);
    setTimeout(() => {
      commandsRef.current?.focus();
      commandsRef.current?.scrollIntoView?.({ block: "nearest" });
    }, 0);
  }, []);
  useEffect(() => {
    if (showCommands > 0) openCommands();
  }, [showCommands, openCommands]);

  /** `keep` leaves on/off as the row has it now, wherever it was last set.
   * `picked` is an address chosen from the list, saved alone with no second step. */
  const save = async (
    enabled: boolean | "keep",
    via: "switch" | "save",
    picked?: string,
  ) => {
    if (current === null || busy !== null || inFlight.current) return;
    inFlight.current = true;
    // The switch's own line already says on or off, and is announced.
    const message = via === "save" ? "Saved." : null;
    setBusy(via === "save" ? "save" : enabled ? "on" : "off");
    refuse([], false);
    try {
      // Built on the row as stored now, carrying only what was edited here,
      // so a save never undoes a change made in another window or by MCP.
      const fresh = await client.settings();
      const row = fresh.settings ?? fresh.shipped;
      const trimmed = listen.trim();
      const edited = filled.current;
      let address =
        picked ??
        (listen === edited.listen
          ? row.listen
          : trimmed === ""
            ? null
            : trimmed);
      if (enabled === true && address === null) {
        address = autoPick(await found.current, fresh.suggestedPort);
        if (address === null) {
          refuse(NO_ADDRESS, true);
          changeAddress();
          return;
        }
      }
      // Only Save changes what the phone may start: the switch and an address
      // pick leave an unsaved list unsaved, and still on screen.
      const carry = via === "save" && picked === undefined;
      const pending = commands === edited.commands ? null : commands;
      adopt(
        await client.saveSettings({
          ...row,
          enabled: enabled === "keep" ? row.enabled : enabled,
          listen: address,
          commands:
            carry && pending !== null ? parseCommands(pending) : row.commands,
        }),
      );
      if (!carry && pending !== null) setCommands(pending);
      setSaved(message);
      onSaved?.();
    } catch (e) {
      const lines = refusal(e);
      const aboutAddress = lines.some((l) => l.startsWith("Address:"));
      refuse(lines, aboutAddress);
      if (aboutAddress) setMoreOpen(true);
    } finally {
      inFlight.current = false;
      setBusy(null);
    }
  };

  /** Adds the app's own commands the saved list leaves out, and nothing else:
   * the list stays the user's, with what they typed but did not save untouched. */
  const allowMissing = async () => {
    if (busy !== null || inFlight.current) return;
    inFlight.current = true;
    setBusy("save");
    refuse([], false);
    try {
      const fresh = await client.settings();
      const row = fresh.settings;
      if (row === null || fresh.missingShipped.length === 0) {
        setView(fresh);
        return;
      }
      const typed = commands === filled.current.commands ? null : commands;
      adopt(
        await client.saveSettings({
          ...row,
          commands: [...row.commands, ...fresh.missingShipped],
        }),
      );
      if (typed !== null) setCommands(typed);
      setAllowed(fresh.missingShipped.length);
      onSaved?.();
      // The button leaves with the notice; focus goes to the switch.
      switchRef.current?.focus();
    } catch (e) {
      refuse(refusal(e), false);
    } finally {
      inFlight.current = false;
      setBusy(null);
    }
  };

  const missing = view?.missingShipped ?? [];
  const enabled = view?.settings?.enabled ?? false;
  const listening = view?.listening ?? false;
  const failed = enabled && !listening;
  const stopped = failed && (view?.stopped ?? false);
  const status: PairingStatus | null =
    view === null ? null : listening ? "on" : failed ? "failed" : "off";
  useEffect(() => {
    onStatus?.(status);
  }, [onStatus, status]);
  // A save the link then failed on is not worth announcing once it recovers.
  useEffect(() => {
    if (failed) setSaved(null);
  }, [failed]);
  const listed = parseCommands(commands);
  const wholeApp =
    listed.length > 0 && view !== null && sameSet(listed, view.fullAppCommands);
  const unsaved =
    current !== null &&
    ((listen.trim() || null) !== (current.listen ?? null) ||
      !sameList(listed, current.commands));
  const summary =
    listed.length === 0
      ? [
          "Nothing.",
          "A paired device can watch and type in terminals opened here.",
          "It cannot open a shell.",
        ]
      : wholeApp
        ? [
            "The whole app.",
            "A paired device can open terminals and run commands.",
          ]
        : [`${listed.length} command${listed.length === 1 ? "" : "s"}.`];

  const hint =
    busy === "on"
      ? "Turning on…"
      : busy === "off"
        ? "Turning off…"
        : listening
          ? "On."
          : stopped
            ? "Stopped. It isn't listening any more."
            : failed
              ? "Not on. It couldn't start."
              : "Off. Turn on to pair your iPhone or iPad.";
  const switching = busy !== null;
  // The suggested port comes with the view, so nothing is offered before it.
  const offered =
    view === null
      ? []
      : (choices ?? []).map((c) => ({
          ...c,
          value: `${c.ip}:${portOf(listen, view.suggestedPort)}`,
        }));
  const serving = view?.settings?.listen ?? null;
  // The saved row, not the typed list: an unsaved edit changes nothing yet.
  const startsNothingNow =
    listening && (view?.settings?.commands.length ?? 0) === 0;

  return (
    <section
      aria-label="Pairing settings"
      data-testid="phone-link-settings"
      className="flex flex-col gap-4"
    >
      <div className="flex flex-col gap-1">
        <div className="flex items-center justify-between gap-3">
          <label
            htmlFor={`${addressId}-switch`}
            className="text-[0.8125rem] font-medium"
          >
            Pairing
          </label>
          {/* aria-disabled, not disabled, while saving: a disabled control
              drops keyboard focus to the page. */}
          <Switch
            ref={switchRef}
            id={`${addressId}-switch`}
            aria-describedby={
              failed && problem ? `${hintId} ${hintId}-why` : hintId
            }
            aria-busy={busy === "on" || busy === "off"}
            aria-disabled={switching || undefined}
            data-status={status ?? "off"}
            checked={listening}
            disabled={current === null}
            onCheckedChange={(next) => {
              if (!switching) void save(next, "switch");
            }}
            className="aria-disabled:cursor-progress aria-disabled:opacity-50"
          />
        </div>
        <p
          id={hintId}
          aria-live="polite"
          data-testid="pairing-switch-state"
          data-status={status ?? "off"}
          className={`text-[0.75rem] ${
            failed ? "text-destructive" : "text-muted-foreground"
          }`}
        >
          {hint}
        </p>
        {failed && problem && busy === null ? (
          <>
            <p
              id={`${hintId}-why`}
              role="alert"
              data-tone="error"
              data-testid="pairing-switch-problem"
              className="text-[0.75rem] text-destructive"
            >
              {problemHeadline(problem)}
            </p>
            <ProblemDetails problem={problem} />
          </>
        ) : null}
        {/* The switch reads off here and pressing it retries, so stopping
            the retries needs its own control. */}
        {failed ? (
          <div className="mt-1 flex flex-wrap gap-2">
            <Button variant="outline" size="sm" onClick={changeAddress}>
              Change address
            </Button>
            <Button
              variant="outline"
              size="sm"
              aria-disabled={switching || undefined}
              onClick={() =>
                // This button leaves once off lands; focus goes to the switch.
                void save(false, "switch").then(() =>
                  switchRef.current?.focus(),
                )
              }
              className="aria-disabled:cursor-progress aria-disabled:opacity-50"
            >
              Turn off
            </Button>
          </div>
        ) : null}
      </div>
      {startsNothingNow ? (
        <div
          data-testid="phone-link-starts-nothing"
          className="flex flex-col items-start gap-2 rounded-md border px-3 py-2 text-[0.75rem]"
        >
          <p className="flex flex-col">
            <span className="font-medium">
              A paired device may start nothing yet.
            </span>
            <span className="text-muted-foreground">
              It can only watch and type in terminals opened here.
            </span>
          </p>
          <Button variant="outline" size="sm" onClick={openCommands}>
            Choose what it may start
          </Button>
        </div>
      ) : null}
      {missing.length > 0 ? (
        <div
          data-testid="phone-link-missing"
          data-tone="warning"
          className="flex flex-col items-start gap-2 rounded-md border border-amber-500/40 bg-amber-500/5 px-3 py-2 text-[0.75rem]"
        >
          <p className="flex flex-col">
            <span className="font-medium">
              {missing.length === 1
                ? "A paired device can't use 1 thing this app does."
                : `A paired device can't use ${missing.length} things this app does.`}
            </span>
            <span className="text-muted-foreground">
              Your list of what a paired device may start leaves{" "}
              {missing.length === 1 ? "it" : "them"} out, so Hylla kept your
              list as it is.
            </span>
          </p>
          {missing.length <= 3 ? (
            <code
              data-testid="phone-link-missing-names"
              className="select-text break-all font-mono text-[0.6875rem]"
            >
              {missing.join(", ")}
            </code>
          ) : (
            <details className="text-[0.6875rem] text-muted-foreground">
              <summary className="cursor-pointer">Show them</summary>
              <code
                data-testid="phone-link-missing-names"
                className="select-text break-all font-mono"
              >
                {missing.join(", ")}
              </code>
            </details>
          )}
          <Button
            variant="outline"
            size="touch"
            aria-disabled={switching || undefined}
            onClick={() => void allowMissing()}
            className="aria-disabled:cursor-progress aria-disabled:opacity-50"
          >
            {missing.length === 1 ? "Allow it" : "Allow them"}
          </Button>
        </div>
      ) : allowed !== null ? (
        <p
          role="status"
          data-testid="phone-link-missing-allowed"
          className="text-[0.75rem] text-muted-foreground"
        >
          {allowed === 1
            ? "Allowed. A paired device can use it now."
            : "Allowed. A paired device can use them now."}
        </p>
      ) : null}
      {view?.unreadable ? (
        <div
          role="alert"
          data-tone="error"
          data-testid="phone-link-unreadable"
          className="text-[0.75rem] text-destructive"
        >
          {view.unreadable}
        </div>
      ) : null}
      {errors.length > 0 && (
        <div
          id={errorsId}
          role="alert"
          data-tone="error"
          className="flex flex-col gap-1 text-[0.75rem] text-destructive"
        >
          {errors.map((line) => (
            <span key={line}>{line}</span>
          ))}
        </div>
      )}
      {children}

      {listening && serving !== null ? (
        <p
          data-testid="pairing-address"
          className="flex flex-wrap items-center gap-x-2 text-[0.75rem] text-muted-foreground"
        >
          <span>
            Using {addressKind(serving, choices) ?? ""}{" "}
            <span className="font-mono">{serving}</span>
          </span>
          <Button
            variant="link"
            size="sm"
            aria-label="Change address"
            className="h-auto p-0 text-[0.75rem]"
            onClick={changeAddress}
          >
            Change
          </Button>
        </p>
      ) : null}

      <details
        data-testid="pairing-more"
        open={moreOpen}
        onToggle={(e) => setMoreOpen(e.currentTarget.open)}
        className="rounded-md border px-4 py-2"
      >
        <summary className="cursor-pointer py-1 text-[0.75rem] font-medium">
          More settings
        </summary>
        <div className="flex flex-col gap-4 pt-3 pb-2">
          <div className="flex flex-col gap-1.5">
            <label htmlFor={addressId} className="text-[0.75rem] font-medium">
              Address
            </label>
            {offered.length > 0 && (
              <fieldset
                aria-label="This computer's addresses"
                className="m-0 flex min-w-0 flex-wrap gap-2 border-0 p-0"
              >
                {offered.map((c) => (
                  <Button
                    key={c.ip}
                    variant={
                      listen.trim() === c.value ? "secondary" : "outline"
                    }
                    size="sm"
                    aria-label={
                      KIND_LABEL[c.kind] === null
                        ? `Use address ${c.value}`
                        : `Use ${KIND_LABEL[c.kind]} address ${c.value}`
                    }
                    aria-pressed={listen.trim() === c.value}
                    disabled={current === null}
                    aria-disabled={switching || undefined}
                    onClick={() => {
                      if (switching) return;
                      setListen(c.value);
                      void save("keep", "save", c.value);
                    }}
                  >
                    {KIND_LABEL[c.kind] === null
                      ? null
                      : `${KIND_LABEL[c.kind]} `}
                    <span className="font-mono text-[0.6875rem]">{c.ip}</span>
                  </Button>
                ))}
              </fieldset>
            )}
            <Input
              ref={addressRef}
              id={addressId}
              value={listen}
              placeholder="ip:port"
              spellCheck={false}
              autoCapitalize="off"
              autoCorrect="off"
              aria-invalid={addressWrong}
              aria-describedby={addressWrong ? errorsId : undefined}
              disabled={current === null}
              onChange={(e) => {
                editListen(e.target.value);
                // The complaint was about what is being retyped; it is stale now.
                if (addressWrong) refuse([], false);
              }}
              className="font-mono text-[0.75rem] placeholder:font-sans placeholder:text-muted-foreground/70"
            />
            <span className="text-[0.6875rem] text-muted-foreground">
              Tailscale (starts 100.) reaches only your own devices. 0.0.0.0 is
              not allowed.
            </span>
            {lookupError !== null && (
              <span
                role="alert"
                data-tone="error"
                data-testid="phone-link-lookup-error"
                className="text-[0.6875rem] text-destructive"
              >
                {lookupError}
              </span>
            )}
          </div>

          <fieldset
            ref={commandsRef}
            tabIndex={-1}
            data-testid="phone-link-commands"
            className="m-0 flex min-w-0 flex-col gap-1.5 rounded-sm border-0 p-0 focus-visible:outline-2 focus-visible:outline-ring"
          >
            <legend className="mb-1.5 p-0 text-[0.75rem] font-medium">
              What the phone may start
            </legend>
            <p
              data-testid="phone-link-commands-summary"
              data-tone={wholeApp ? "warning" : undefined}
              className={`flex flex-col text-[0.75rem] ${
                wholeApp
                  ? "text-amber-700 dark:text-amber-400"
                  : "text-muted-foreground"
              }`}
            >
              {summary.map((line) => (
                <span key={line}>{line}</span>
              ))}
            </p>
            <div className="flex flex-wrap gap-2">
              <Button
                variant="outline"
                size="sm"
                disabled={listed.length === 0}
                onClick={() => editCommands("")}
              >
                Allow nothing
              </Button>
              <Button
                variant="outline"
                size="sm"
                disabled={view === null}
                onClick={() =>
                  editCommands((view?.fullAppCommands ?? []).join("\n"))
                }
              >
                Allow the whole app
              </Button>
            </div>
            <details className="text-[0.6875rem] text-muted-foreground">
              <summary className="cursor-pointer">Edit the list</summary>
              <label htmlFor={commandsId} className="mt-1 block">
                Commands, one per line
              </label>
              <Textarea
                id={commandsId}
                value={commands}
                spellCheck={false}
                disabled={current === null}
                onChange={(e) => editCommands(e.target.value)}
                className="mt-1 font-mono text-[0.6875rem]"
              />
            </details>
          </fieldset>

          <div className="flex items-center gap-3">
            <Button
              size="sm"
              aria-disabled={switching || undefined}
              disabled={current === null}
              onClick={() => void save("keep", "save")}
              className="aria-disabled:cursor-progress aria-disabled:opacity-50"
            >
              Save
            </Button>
            {unsaved && (
              <span
                data-testid="phone-link-unsaved"
                className="text-[0.75rem] text-amber-700 dark:text-amber-400"
              >
                Not saved yet.
              </span>
            )}
            {/* Beside the act it confirms, so it never outlives what it is
                about at the top of the page; beside "It couldn't start" it
                would read as all being well. */}
            {saved !== null && errors.length === 0 && !failed && !unsaved && (
              <span
                role="status"
                className="text-[0.75rem] text-muted-foreground"
              >
                {saved}
              </span>
            )}
          </div>

          {more}
        </div>
      </details>
    </section>
  );
}
