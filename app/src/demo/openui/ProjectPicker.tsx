import {
  Popover,
  PopoverContent,
  PopoverTrigger,
} from "@/components/ui/popover";
import { cn } from "@/lib/utils";
import {
  ArrowDown01Icon,
  ArrowRight01Icon,
  Folder01Icon,
  GitBranchIcon,
  PlusSignIcon,
} from "@hugeicons/core-free-icons";
import { HugeiconsIcon } from "@hugeicons/react";
import { useId, useState } from "react";
import { pathTo, TREE, type TreeNode } from "./fixture";
import { raiseNotice } from "./notice";

/**
 * DEMO ONLY. One project picker whose list is a tree: projects hold branches
 * and nested projects. Built like the Spaces list beside it, so it reads as
 * part of the same app: the row arrow only shows or hides what is under a
 * project, and only a branch row selects. Closed, the trigger keeps the
 * whole selected path in view, wrapping rather than cutting it.
 */
export function ProjectPicker({
  selected,
  onSelect,
  open,
  onOpenChange,
  initiallyOpen,
  touch = false,
}: {
  selected: string;
  onSelect: (branchId: string) => void;
  open: boolean;
  onOpenChange: (open: boolean) => void;
  /** Projects shown expanded when the list first opens. */
  initiallyOpen: string[];
  touch?: boolean;
}) {
  const [expanded, setExpanded] = useState(() => new Set(initiallyOpen));
  const path = pathTo(selected);
  const toggle = (id: string) =>
    setExpanded((prev) => {
      const next = new Set(prev);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });

  return (
    <div className="shrink-0 border-b border-border/60 px-1.5 py-1.5">
      <Popover open={open} onOpenChange={onOpenChange}>
        <PopoverTrigger asChild>
          <button
            type="button"
            data-testid="project-picker"
            aria-label={`Project: ${path.map((n) => n.name).join(", ")}`}
            className={cn(
              "flex w-full items-center gap-2 rounded-md px-2 text-left outline-none transition-colors hover:bg-accent focus-visible:ring-3 focus-visible:ring-ring/30 data-[state=open]:bg-accent",
              touch ? "min-h-(--touch-target) py-1.5" : "min-h-8 py-1",
            )}
          >
            <HugeiconsIcon
              icon={Folder01Icon}
              size={14}
              strokeWidth={1.75}
              className="shrink-0 text-muted-foreground"
            />
            <span className="min-w-0 flex-1 text-label break-words">
              {/* Each step stays whole: a long path breaks between steps,
                  never inside a project's name. */}
              {path.map((n, i) => (
                <span key={n.id} className="inline-block max-w-full">
                  {i > 0 && (
                    <span aria-hidden className="px-1 text-muted-foreground">
                      ›
                    </span>
                  )}
                  <span
                    className={
                      i === path.length - 1
                        ? "text-muted-foreground"
                        : "text-foreground"
                    }
                  >
                    {n.name}
                  </span>
                </span>
              ))}
            </span>
            <HugeiconsIcon
              icon={ArrowDown01Icon}
              size={14}
              strokeWidth={1.75}
              className="shrink-0 opacity-65"
            />
          </button>
        </PopoverTrigger>
        <PopoverContent
          align="start"
          sideOffset={6}
          className="w-[min(20rem,calc(100vw-1rem))] p-1.5"
          // Focus lands on the selection, so the keys start where the person is.
          onOpenAutoFocus={(e) => {
            e.preventDefault();
            (e.currentTarget as HTMLElement)
              .querySelector<HTMLElement>('[aria-current="true"]')
              ?.focus();
          }}
        >
          <div className="px-1.5 pt-0.5 pb-1.5">
            <span className="text-section text-foreground">Projects</span>
          </div>
          {/* Rows as the Spaces list draws them: a project's arrow button
              shows or hides its rows; a branch button selects. */}
          <section
            aria-label="Projects and branches"
            className="-mx-0.5 max-h-[60vh] overflow-y-auto px-0.5"
          >
            {TREE.map((n) => (
              <TreeRow
                key={n.id}
                node={n}
                depth={0}
                expanded={expanded}
                selected={selected}
                onToggle={toggle}
                onSelect={(id) => {
                  onSelect(id);
                  onOpenChange(false);
                }}
                touch={touch}
              />
            ))}
          </section>
          <div className="mt-1.5 border-t border-border/60 pt-1.5">
            <button
              type="button"
              onClick={() => raiseNotice("Open a project")}
              className="flex w-full items-center gap-2 rounded-md px-2 py-1.5 text-left text-label text-muted-foreground transition-colors hover:bg-accent/60 hover:text-foreground"
            >
              <HugeiconsIcon icon={PlusSignIcon} size={14} strokeWidth={1.75} />
              <span className="flex-1">Open a project</span>
            </button>
          </div>
        </PopoverContent>
      </Popover>
    </div>
  );
}

function plural(n: number, one: string, many: string): string {
  return `${n} ${n === 1 ? one : many}`;
}

function TreeRow({
  node,
  depth,
  expanded,
  selected,
  onToggle,
  onSelect,
  touch,
}: {
  node: TreeNode;
  depth: number;
  expanded: Set<string>;
  selected: string;
  onToggle: (id: string) => void;
  onSelect: (id: string) => void;
  touch: boolean;
}) {
  const groupId = useId();
  const indent = { paddingLeft: `${0.375 + depth * 1.25}rem` };
  if (node.kind === "branch") {
    const isSelected = node.id === selected;
    return (
      <button
        type="button"
        aria-current={isSelected ? "true" : undefined}
        onClick={() => onSelect(node.id)}
        className={cn(
          "flex w-full items-center gap-1.5 rounded-md py-1.5 pr-1.5 text-left outline-none transition-colors focus-visible:ring-2 focus-visible:ring-primary/40",
          touch && "min-h-(--touch-target)",
          isSelected ? "bg-accent" : "hover:bg-accent/50",
        )}
        style={indent}
      >
        {/* The arrow's room, so a branch name lines up under its project's. */}
        <span aria-hidden className={touch ? "w-(--touch-target)" : "w-5"} />
        <HugeiconsIcon
          icon={GitBranchIcon}
          size={13}
          strokeWidth={1.75}
          className="shrink-0 text-muted-foreground"
        />
        <span className="min-w-0 flex-1 truncate text-body text-foreground">
          {node.name}
        </span>
        {isSelected && (
          <span className="shrink-0 px-1 text-small text-muted-foreground">
            Selected
          </span>
        )}
      </button>
    );
  }
  const isOpen = expanded.has(node.id);
  const branches = node.children.filter((c) => c.kind === "branch").length;
  const nested = node.children.length - branches;
  return (
    <div>
      <div
        className="flex items-center gap-1.5 rounded-md py-1.5 pr-1.5"
        style={indent}
      >
        <button
          type="button"
          aria-label={`${isOpen ? "Hide" : "Show"} what is in ${node.name}`}
          aria-expanded={isOpen}
          aria-controls={isOpen ? groupId : undefined}
          onClick={() => onToggle(node.id)}
          className={cn(
            "flex shrink-0 items-center justify-center rounded-sm text-muted-foreground/60 hover:text-foreground",
            touch ? "-my-1.5 size-(--touch-target)" : "-my-1 size-5",
          )}
        >
          <HugeiconsIcon
            icon={isOpen ? ArrowDown01Icon : ArrowRight01Icon}
            size={13}
            strokeWidth={2}
          />
        </button>
        <HugeiconsIcon
          icon={Folder01Icon}
          size={13}
          strokeWidth={1.75}
          className="shrink-0 text-muted-foreground"
        />
        <span className="min-w-0 flex-1 truncate text-body text-foreground">
          {node.name}
        </span>
        <span className="shrink-0 px-1 text-small tabular-nums text-muted-foreground/70">
          {plural(branches, "branch", "branches")}
          {nested > 0 ? ` · ${plural(nested, "project", "projects")}` : ""}
        </span>
      </div>
      {isOpen && (
        <div id={groupId} className="flex flex-col gap-px">
          {node.children.map((c) => (
            <TreeRow
              key={c.id}
              node={c}
              depth={depth + 1}
              expanded={expanded}
              selected={selected}
              onToggle={onToggle}
              onSelect={onSelect}
              touch={touch}
            />
          ))}
        </div>
      )}
    </div>
  );
}
