import { Button } from "@/components/ui/button";
import {
  CheckmarkCircle02Icon,
  DashboardSquare01Icon,
  PinIcon,
} from "@hugeicons/core-free-icons";
import { HugeiconsIcon } from "@hugeicons/react";
import { DEMO_APPLETS, STANDALONE_APPLET } from "./fixture";

const ROW =
  "flex min-h-9 items-center gap-2 px-3 py-1.5 text-left text-body text-foreground outline-none focus-visible:ring-2 focus-visible:ring-primary focus-visible:ring-inset";

/**
 * DEMO ONLY. A project's Applets section, drawn as the Terminals panel beside
 * it is: the panel title row, then one row per applet. It lists what the
 * person pinned to this project and nothing else: opening an applet adds no
 * row. Under the list, every demo applet not pinned here can be.
 */
export function AppletsPanel({
  project,
  pinned,
  openApplet,
  onOpen,
  onPin,
  onUnpin,
}: {
  project: string;
  /** Applet ids pinned to this project. */
  pinned: string[];
  /** The applet showing in the workspace, or null. */
  openApplet: string | null;
  onOpen: (appletId: string) => void;
  onPin: (appletId: string) => void;
  onUnpin: (appletId: string) => void;
}) {
  const rows = DEMO_APPLETS.filter((a) => pinned.includes(a.id));
  const others = DEMO_APPLETS.filter((a) => !pinned.includes(a.id));
  return (
    <section
      aria-labelledby="demo-applets-title"
      className="flex h-full min-h-0 flex-col"
    >
      <div className="flex min-h-9 shrink-0 items-center border-b border-border/60 pr-1 pl-3">
        <h2 id="demo-applets-title" data-panel-title="" className="text-panel">
          Applets
        </h2>
      </div>
      <div className="min-h-0 flex-1 overflow-y-auto py-1">
        {rows.length > 0 ? (
          <ul>
            {rows.map((a) => (
              <li key={a.id} className="flex items-center pr-1">
                <button
                  type="button"
                  aria-current={openApplet === a.id ? "page" : undefined}
                  onClick={() => onOpen(a.id)}
                  className={`${ROW} min-w-0 flex-1 hover:bg-foreground/[0.045]`}
                >
                  <HugeiconsIcon
                    icon={DashboardSquare01Icon}
                    size={14}
                    strokeWidth={1.75}
                    className="shrink-0 text-muted-foreground"
                  />
                  <span className="min-w-0 flex-1 break-words">{a.name}</span>
                </button>
                <Button
                  variant="ghost"
                  size="sm"
                  aria-label={`Unpin ${a.name} from ${project}`}
                  onClick={() => onUnpin(a.id)}
                >
                  Unpin
                </Button>
              </li>
            ))}
          </ul>
        ) : (
          <p className="px-3 py-2 text-body text-muted-foreground">
            Nothing pinned to {project} yet. An applet joins this list only when
            you pin it here.
          </p>
        )}
        {others.length > 0 ? (
          <div className="mt-1 border-t border-border/60 pt-1">
            <h3 className="px-3 py-1 text-small text-muted-foreground">
              Demo applets you can pin
            </h3>
            <ul>
              {others.map((a) => (
                <li key={a.id}>
                  <button
                    type="button"
                    aria-label={`Pin ${a.name} to ${project}`}
                    onClick={() => onPin(a.id)}
                    className={`${ROW} w-full hover:bg-foreground/[0.045]`}
                  >
                    <HugeiconsIcon
                      icon={PinIcon}
                      size={13}
                      strokeWidth={1.75}
                      className="shrink-0 text-muted-foreground"
                    />
                    <span className="min-w-0 flex-1 break-words">
                      Pin {a.name}
                    </span>
                  </button>
                </li>
              ))}
            </ul>
          </div>
        ) : null}
      </div>
    </section>
  );
}

/**
 * DEMO ONLY. The standalone applet open in the workspace: it belongs to no
 * project. Pin to this project is the one way it joins the project's list;
 * pinning selects nothing and opens no project file to it.
 */
export function StandaloneApplet({
  project,
  pinned,
  onPin,
}: {
  project: string;
  pinned: boolean;
  onPin: () => void;
}) {
  return (
    <section
      aria-label={`${STANDALONE_APPLET.name}, standalone applet`}
      className="flex h-full min-h-0 flex-col bg-background"
    >
      <div className="flex min-h-11 shrink-0 flex-wrap items-center gap-x-2 gap-y-1 border-b border-border/60 px-3 py-1">
        <HugeiconsIcon
          icon={DashboardSquare01Icon}
          size={16}
          strokeWidth={1.75}
          className="shrink-0 text-muted-foreground"
        />
        <h1 className="text-panel">{STANDALONE_APPLET.name}</h1>
        <span className="text-small text-muted-foreground">
          {STANDALONE_APPLET.line}
        </span>
        <span className="flex-1" />
        {pinned ? (
          <span className="flex items-center gap-1.5 text-label text-foreground">
            <HugeiconsIcon
              icon={CheckmarkCircle02Icon}
              size={14}
              strokeWidth={1.75}
            />
            Pinned to {project}
          </span>
        ) : (
          <Button
            variant="outline"
            size="sm"
            className="gap-1.5"
            onClick={onPin}
          >
            <HugeiconsIcon icon={PinIcon} size={14} strokeWidth={1.75} />
            Pin to this project
          </Button>
        )}
      </div>
      <div className="min-h-0 flex-1 overflow-auto p-6">
        <div className="mx-auto w-full max-w-md rounded-lg border border-border bg-card p-4 text-card-foreground">
          <p className="text-section">{STANDALONE_APPLET.question}</p>
          {/* Plain lines: this demo marks no answer, so none may look chosen. */}
          <ul className="mt-3 flex flex-col gap-2">
            {STANDALONE_APPLET.answers.map((a) => (
              <li
                key={a}
                className="rounded-md border border-border px-3 py-2 text-body"
              >
                {a}
              </li>
            ))}
          </ul>
        </div>
        <p className="mx-auto mt-3 max-w-md text-small text-muted-foreground">
          {pinned
            ? `Pinned: listed in ${project}’s Applets. The project selection is unchanged, and the applet still reads none of the project’s files.`
            : `Opened, not pinned: ${project}’s Applets stays as it was until you pin it.`}
        </p>
      </div>
    </section>
  );
}
