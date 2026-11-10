import { Button } from "@/components/ui/button";
import {
  Popover,
  PopoverContent,
  PopoverTrigger,
} from "@/components/ui/popover";
import { Switch } from "@/components/ui/switch";
import { Settings01Icon } from "@hugeicons/core-free-icons";
import { HugeiconsIcon } from "@hugeicons/react";
import { useId } from "react";
import { LINKED_CARD } from "./fixture";

/**
 * DEMO ONLY. The project's board settings, opened from the Board's own header.
 * One setting: whether this project's cards may link to other projects' cards.
 * It claims no permission model; it shows where the setting lives and what a
 * link it allows looks like, and says its default is no ruling.
 */
export function BoardSettings({
  project,
  holdsLink,
  open,
  onOpenChange,
  allowed,
  onAllowedChange,
}: {
  project: string;
  /** This project's board holds a card written to link to another's. */
  holdsLink: boolean;
  open: boolean;
  onOpenChange: (open: boolean) => void;
  allowed: boolean;
  onAllowedChange: (allowed: boolean) => void;
}) {
  const id = useId();
  return (
    <Popover open={open} onOpenChange={onOpenChange}>
      <PopoverTrigger asChild>
        <Button
          variant="ghost"
          size="icon-touch"
          aria-label={`${project} board settings`}
          title="Board settings"
        >
          <HugeiconsIcon icon={Settings01Icon} aria-hidden="true" />
        </Button>
      </PopoverTrigger>
      <PopoverContent align="end" className="w-80 p-3">
        <p className="text-section text-foreground">{project} board</p>
        <p className="text-small text-muted-foreground">
          This board belongs to {project} alone.
        </p>
        <div className="mt-3 flex items-start gap-3">
          <div className="min-w-0 flex-1">
            <label htmlFor={id} className="text-label text-foreground">
              Links to other projects’ cards
            </label>
            <p className="text-small text-muted-foreground">
              Lets a card here link to a card on another project’s board. Off in
              this demo by default, and that default is not ruled.
            </p>
          </div>
          <Switch id={id} checked={allowed} onCheckedChange={onAllowedChange} />
        </div>
        {allowed && holdsLink ? (
          <div className="mt-3 border-t border-border/60 pt-2 text-small text-muted-foreground">
            Links made: 1 — Drawer picker wording → {LINKED_CARD.project} ›{" "}
            {LINKED_CARD.title}
          </div>
        ) : null}
      </PopoverContent>
    </Popover>
  );
}
