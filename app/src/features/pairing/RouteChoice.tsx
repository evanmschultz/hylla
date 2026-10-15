import { RadioGroup, RadioGroupItem } from "@/components/ui/radio-group";
import { invoke } from "@tauri-apps/api/core";
import { type JSX, useId } from "react";

/** `Route` in `crates/hylla-settings/src/phone_link_routes.rs`. */
export type Route = "lan" | "tailscale";

/** `PhoneLinkRoutes` in `crates/hylla-settings/src/phone_link_routes.rs`. */
export interface PhoneLinkRoutes {
  /** What the next pairing offers, preferred first. */
  next: Route[];
  /** Each paired device's routes, by its id. */
  devices: Record<string, Route[]>;
}

/** `RoutesView` in `src-tauri/src/lib.rs`. */
export interface RoutesView {
  routes: PhoneLinkRoutes;
  shipped: PhoneLinkRoutes;
  /** Routes this computer holds an address on right now. */
  onThisComputer: Route[];
}

export interface RoutesClient {
  show(): Promise<RoutesView>;
  save(routes: PhoneLinkRoutes): Promise<RoutesView>;
}

export const tauriRoutesClient: RoutesClient = {
  show: () => invoke<RoutesView>("remote_link_routes_show"),
  save: (routes) => invoke<RoutesView>("remote_link_routes_save", { routes }),
};

/** The three choices a person makes; any other order is set in settings. */
export const CHOICES = [
  {
    id: "both",
    routes: ["lan", "tailscale"] as Route[],
    label: "Wi-Fi and Tailscale",
    says: "Connects on your Wi-Fi at home, through Tailscale when you're away.",
  },
  {
    id: "lan",
    routes: ["lan"] as Route[],
    label: "Home Wi-Fi only",
    says: "Connects only when the device is on the same Wi-Fi as this computer.",
  },
  {
    id: "tailscale",
    routes: ["tailscale"] as Route[],
    label: "Tailscale only",
    says: "Connects through Tailscale, at home and away.",
  },
] as const;

export type ChoiceId = (typeof CHOICES)[number]["id"];

/** Which choice `routes` is, or `null` for an order set elsewhere. */
export function choiceOf(routes: Route[]): ChoiceId | null {
  const match = CHOICES.find(
    (c) =>
      c.routes.length === routes.length &&
      c.routes.every((r, i) => r === routes[i]),
  );
  return match?.id ?? null;
}

/** Each route as a sentence names it. */
const ROUTE_NAME: Record<Route, string> = {
  lan: "home Wi-Fi",
  tailscale: "Tailscale",
};

/** What a picked route lacks on this computer now, in plain words. */
const MISSING: Record<Route, string> = {
  lan: "This computer isn't on Wi-Fi or a home network right now.",
  tailscale: "Tailscale isn't running on this computer right now.",
};

/**
 * The networks a device reaches this computer on, as three plain choices, the
 * sentence saying what the picked one does, and a warning for a picked network
 * this computer is not on. Used for the next pairing and for each paired device.
 */
export function RouteChoice({
  routes,
  onThisComputer,
  onPick,
  disabled,
  legend,
  testId,
}: {
  routes: Route[];
  onThisComputer: Route[];
  onPick: (routes: Route[]) => void;
  disabled: boolean;
  legend: string;
  testId: string;
}): JSX.Element {
  const id = useId();
  const picked = choiceOf(routes);
  const says =
    CHOICES.find((c) => c.id === picked)?.says ??
    `Connects on ${routes.map((r) => ROUTE_NAME[r]).join(", then ")}, in that order.`;
  const missing = routes.filter((r) => !onThisComputer.includes(r));
  return (
    <fieldset
      data-testid={testId}
      className="m-0 flex min-w-0 flex-col gap-2 border-0 p-0"
    >
      <legend className="mb-1 p-0 text-label">{legend}</legend>
      <RadioGroup
        value={picked ?? ""}
        disabled={disabled}
        aria-describedby={`${id}-says`}
        onValueChange={(value) => {
          const choice = CHOICES.find((c) => c.id === value);
          if (choice) onPick([...choice.routes]);
        }}
        className="flex flex-col gap-2"
      >
        {CHOICES.map((c) => (
          <div key={c.id} className="flex items-center gap-2">
            <RadioGroupItem value={c.id} id={`${id}-${c.id}`} />
            <label htmlFor={`${id}-${c.id}`} className="text-body">
              {c.label}
              {c.id === "both" ? (
                <span className="text-muted-foreground"> (recommended)</span>
              ) : null}
            </label>
          </div>
        ))}
      </RadioGroup>
      <p id={`${id}-says`} className="text-body text-muted-foreground">
        {says}
      </p>
      {missing.length > 0 ? (
        <p
          data-tone="warning"
          className="text-body text-amber-700 dark:text-amber-400"
        >
          {missing.map((r) => MISSING[r]).join(" ")}
        </p>
      ) : null}
    </fieldset>
  );
}
