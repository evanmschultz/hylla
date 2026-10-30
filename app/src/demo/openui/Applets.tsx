import { Button } from "@/components/ui/button";
import { cn } from "@/lib/utils";
import {
  CheckmarkCircle02Icon,
  DashboardSquare01Icon,
  PinIcon,
} from "@hugeicons/core-free-icons";
import { HugeiconsIcon } from "@hugeicons/react";
import { STANDALONE_APPLET } from "./fixture";

/**
 * DEMO ONLY. A project's Applets section, drawn as the Terminals panel beside
 * it is: the panel title row, then one row per applet. It lists what the
 * person pinned to this project and nothing else: opening an applet adds no
 * row.
 */
export function AppletsPanel({
  project,
  pinned,
}: {
  project: string;
  pinned: boolean;
}) {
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
        {pinned ? (
          <ul>
            <li>
              <button
                type="button"
                aria-current="page"
                className="flex min-h-9 w-full items-center gap-2 bg-foreground/[0.07] px-3 py-1.5 text-left text-body text-foreground outline-none focus-visible:ring-2 focus-visible:ring-primary focus-visible:ring-inset"
              >
                <HugeiconsIcon
                  icon={DashboardSquare01Icon}
                  size={14}
                  strokeWidth={1.75}
                  className="shrink-0 text-muted-foreground"
                />
                <span className="min-w-0 flex-1 break-words">
                  {STANDALONE_APPLET.name}
                </span>
                <HugeiconsIcon
                  icon={PinIcon}
                  size={13}
                  strokeWidth={1.75}
                  aria-label="Pinned"
                  className="shrink-0 text-muted-foreground"
                />
              </button>
            </li>
          </ul>
        ) : (
          <p className="px-3 py-2 text-body text-muted-foreground">
            Nothing pinned to {project} yet. An applet joins this list only when
            you pin it here.
          </p>
        )}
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
}: {
  project: string;
  pinned: boolean;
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
          <Button variant="outline" size="sm" className="gap-1.5">
            <HugeiconsIcon icon={PinIcon} size={14} strokeWidth={1.75} />
            Pin to this project
          </Button>
        )}
      </div>
      <div className="min-h-0 flex-1 overflow-auto p-6">
        <div className="mx-auto w-full max-w-md rounded-lg border border-border bg-card p-4 text-card-foreground">
          <p className="text-section">{STANDALONE_APPLET.question}</p>
          <ul className="mt-3 flex flex-col gap-2">
            {STANDALONE_APPLET.answers.map((a, i) => (
              <li
                key={a}
                className={cn(
                  "rounded-md border border-border px-3 py-2 text-body",
                  i === 0 && "bg-accent",
                )}
              >
                {a}
              </li>
            ))}
          </ul>
        </div>
        <p className="mx-auto mt-3 max-w-md text-small text-muted-foreground">
          {pinned
            ? `Pinned: listed in ${project}’s Applets. The project selection is unchanged, and the applet still reads none of the project’s files.`
            : `Opened, not pinned: ${project}’s Applets stays empty until you pin it.`}
        </p>
      </div>
    </section>
  );
}
