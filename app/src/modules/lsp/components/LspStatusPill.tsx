import {
  Popover,
  PopoverContent,
  PopoverTrigger,
} from "@/components/ui/popover";
import { isPhoneBuild } from "@/modules/settings/settingsSheet";
import { setLspActivation } from "@/modules/settings/store";
import Cancel01Icon from "@hugeicons/core-free-icons/Cancel01Icon";
import Copy01Icon from "@hugeicons/core-free-icons/Copy01Icon";
import Loading03Icon from "@hugeicons/core-free-icons/Loading03Icon";
import RefreshIcon from "@hugeicons/core-free-icons/RefreshIcon";
import SourceCodeIcon from "@hugeicons/core-free-icons/SourceCodeIcon";
import Tick02Icon from "@hugeicons/core-free-icons/Tick02Icon";
import { HugeiconsIcon } from "@hugeicons/react";
import { openUrl } from "@tauri-apps/plugin-opener";
import { useState } from "react";
import { redetectBinary } from "../lib/detect";
import type { LspPreset } from "../lib/presets";
import { restartPresetSessions } from "../lib/sessionManager";
import { useLspHint } from "../lib/useLspHint";

type Props = {
  filePath: string | null;
};

const PILL_BASE =
  "hylla-pill-in ml-1.5 flex shrink-0 cursor-pointer [&_button]:cursor-pointer items-center gap-1 rounded-md border border-border/50 bg-accent/50 px-2 text-muted-foreground transition-colors duration-200 hover:bg-accent hover:text-foreground";

/**
 * On the phone the pill sits in the status menu under a finger, so it and
 * what it holds take 44 pt and read at body size; a pointer on the desktop
 * keeps the slim pill the status bar's size.
 */
function pillClass(): string {
  return `${PILL_BASE} ${
    isPhoneBuild() ? "min-h-(--touch-target) text-body" : "h-6 text-small"
  }`;
}

/** A control inside a pill: as tall as the pill on the phone. */
function inPillClass(): string {
  return isPhoneBuild()
    ? "flex min-h-(--touch-target) items-center gap-1"
    : "flex items-center gap-1";
}

export function LspStatusPill({ filePath }: Props) {
  const hint = useLspHint(filePath);
  if (!hint) return null;

  if (hint.kind === "enable") {
    return (
      <span key={`enable-${hint.preset.id}`} className={pillClass()}>
        <button
          type="button"
          className={inPillClass()}
          onClick={() => void setLspActivation(hint.preset.id, "enabled")}
          title={`Start ${hint.preset.command} for this workspace`}
        >
          <HugeiconsIcon icon={SourceCodeIcon} size={11} strokeWidth={2} />
          <span>Enable {hint.preset.name} LSP</span>
        </button>
        <DismissButton preset={hint.preset} />
      </span>
    );
  }

  if (hint.kind === "install") {
    return (
      <InstallPill key={`install-${hint.preset.id}`} preset={hint.preset} />
    );
  }

  if (hint.kind === "error") {
    return (
      <ErrorPill
        key={`error-${hint.preset.id}`}
        preset={hint.preset}
        reason={hint.reason}
        heading={`${hint.preset.name} language server stopped`}
      />
    );
  }

  if (hint.kind === "unserved") {
    return (
      <ErrorPill
        key={`unserved-${hint.preset.id}`}
        preset={hint.preset}
        reason={hint.reason}
        details={hint.details}
        heading={`No ${hint.preset.name} language server for this file`}
      />
    );
  }

  return (
    <ActivePill
      key={`active-${hint.preset.id}`}
      preset={hint.preset}
      starting={hint.status === "starting"}
    />
  );
}

function ErrorPill({
  preset,
  reason,
  details,
  heading,
}: {
  preset: LspPreset;
  reason: string;
  details?: string;
  heading: string;
}) {
  return (
    <Popover>
      <PopoverTrigger asChild>
        <button type="button" className={pillClass()} title={heading}>
          <span className="size-1.5 rounded-full bg-destructive" />
          <span>{preset.name} LSP</span>
        </button>
      </PopoverTrigger>
      <PopoverContent
        side="top"
        align="start"
        className="w-72 p-3 text-body [&_button]:cursor-pointer"
      >
        <div className="mb-1 text-section text-foreground">{heading}</div>
        <p className="mb-2 text-muted-foreground">{reason}</p>
        {details ? (
          <details className="mb-2 text-muted-foreground">
            <summary className="cursor-pointer rounded-sm hover:text-foreground focus-visible:outline-2 focus-visible:outline-ring">
              Details
            </summary>
            <p className="mt-1 font-mono text-small break-words select-text">
              {details}
            </p>
          </details>
        ) : null}
        <div className="flex items-center gap-1.5">
          <button
            type="button"
            className="flex items-center gap-1 rounded-md border border-border px-2 py-1 text-label text-muted-foreground hover:bg-accent hover:text-foreground"
            onClick={() => void restartPresetSessions(preset.id)}
          >
            <HugeiconsIcon icon={RefreshIcon} size={11} strokeWidth={1.9} />
            Restart
          </button>
          <button
            type="button"
            className="rounded-md border border-border px-2 py-1 text-label text-muted-foreground hover:bg-accent hover:text-foreground"
            onClick={() => void setLspActivation(preset.id, "dismissed")}
          >
            Disable
          </button>
        </div>
      </PopoverContent>
    </Popover>
  );
}

function DismissButton({ preset }: { preset: LspPreset }) {
  return (
    <button
      type="button"
      className={
        isPhoneBuild()
          ? "flex size-(--touch-target) items-center justify-center rounded-full hover:bg-foreground/10"
          : "rounded-sm p-0.5 hover:bg-foreground/10"
      }
      onClick={() => void setLspActivation(preset.id, "dismissed")}
      title="Dismiss (you can re-enable from Settings)"
    >
      <HugeiconsIcon icon={Cancel01Icon} size={9} strokeWidth={2.2} />
    </button>
  );
}

function InstallPill({ preset }: { preset: LspPreset }) {
  const [copied, setCopied] = useState(false);
  const [checking, setChecking] = useState(false);
  const install = preset.install;

  const copy = () => {
    if (!install) return;
    void navigator.clipboard.writeText(install.command).then(() => {
      setCopied(true);
      setTimeout(() => setCopied(false), 1500);
    });
  };

  const checkAgain = () => {
    setChecking(true);
    void redetectBinary(preset.command).finally(() => setChecking(false));
  };

  return (
    <Popover>
      <span className={pillClass()}>
        <PopoverTrigger asChild>
          <button type="button" className={inPillClass()}>
            <HugeiconsIcon icon={SourceCodeIcon} size={11} strokeWidth={2} />
            <span>Install {preset.name} LSP</span>
          </button>
        </PopoverTrigger>
        <DismissButton preset={preset} />
      </span>
      <PopoverContent
        side="top"
        align="start"
        className="w-80 p-3 text-body [&_button]:cursor-pointer"
      >
        <div className="mb-2 text-section text-foreground">
          {preset.name} language server
        </div>
        <p className="mb-2 text-muted-foreground">
          Hylla found no{" "}
          <code className="text-foreground">{preset.command}</code> on your
          PATH. Install it, then check again:
        </p>
        {install ? (
          <div className="mb-2 flex items-center gap-1 rounded-md border border-border bg-muted/40 px-2 py-1.5 font-mono text-small">
            <span className="min-w-0 flex-1 truncate select-text">
              {install.command}
            </span>
            <button
              type="button"
              className="shrink-0 rounded-sm p-1 text-muted-foreground hover:bg-accent hover:text-foreground"
              onClick={copy}
              title="Copy command"
            >
              <HugeiconsIcon
                icon={copied ? Tick02Icon : Copy01Icon}
                size={12}
                strokeWidth={2}
              />
            </button>
          </div>
        ) : null}
        <div className="flex items-center justify-between">
          {install ? (
            <button
              type="button"
              className="text-muted-foreground underline-offset-2 hover:text-foreground hover:underline"
              onClick={() => void openUrl(install.docsUrl).catch(console.error)}
            >
              Documentation
            </button>
          ) : (
            <span />
          )}
          <button
            type="button"
            className="rounded-md bg-primary px-2 py-1 text-label text-primary-foreground hover:bg-primary/90 disabled:opacity-60"
            onClick={checkAgain}
            disabled={checking}
          >
            {checking ? "Checking..." : "Check again"}
          </button>
        </div>
      </PopoverContent>
    </Popover>
  );
}

function ActivePill({
  preset,
  starting,
}: {
  preset: LspPreset;
  starting: boolean;
}) {
  return (
    <Popover>
      <PopoverTrigger asChild>
        <button
          type="button"
          className={pillClass()}
          title={
            starting ? "Language server starting" : "Language server active"
          }
        >
          {starting ? (
            <HugeiconsIcon
              icon={Loading03Icon}
              size={11}
              strokeWidth={2}
              className="animate-spin"
            />
          ) : (
            <span className="size-1.5 rounded-full bg-emerald-500" />
          )}
          <span>{preset.name} LSP</span>
        </button>
      </PopoverTrigger>
      <PopoverContent
        side="top"
        align="start"
        className="w-64 p-3 text-body [&_button]:cursor-pointer"
      >
        <div className="mb-1 text-section text-foreground">
          {preset.name} language server
        </div>
        <p className="mb-2 text-muted-foreground">
          <code className="text-foreground">{preset.command}</code>{" "}
          {starting ? "is starting" : "is running"} for this workspace.
        </p>
        <div className="flex items-center gap-1.5">
          <button
            type="button"
            className="flex items-center gap-1 rounded-md border border-border px-2 py-1 text-label text-muted-foreground hover:bg-accent hover:text-foreground"
            onClick={() => void restartPresetSessions(preset.id)}
          >
            <HugeiconsIcon icon={RefreshIcon} size={11} strokeWidth={1.9} />
            Restart
          </button>
          <button
            type="button"
            className="rounded-md border border-border px-2 py-1 text-label text-muted-foreground hover:bg-accent hover:text-foreground"
            onClick={() => void setLspActivation(preset.id, "dismissed")}
          >
            Disable
          </button>
        </div>
      </PopoverContent>
    </Popover>
  );
}
