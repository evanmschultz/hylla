import { cn } from "@/lib/utils";
import { Layers01Icon } from "@hugeicons/core-free-icons";
import { HugeiconsIcon } from "@hugeicons/react";
import { accentFor, spaceInitial } from "./lib/spaceColor";
import type { SpaceMeta } from "./lib/store";

type Size = "sm" | "md";

const SIZES: Record<Size, string> = {
  sm: "size-5 rounded-[5px] text-[0.625rem]",
  md: "size-7 rounded-md text-[0.75rem]",
};

type Props = {
  space: Pick<SpaceMeta, "name" | "color">;
  size?: Size;
  active?: boolean;
  className?: string;
};

export function SpaceAvatar({ space, size = "sm", active, className }: Props) {
  const accent = accentFor(space);
  const initial = spaceInitial(space.name);
  return (
    <span
      aria-hidden
      className={cn(
        "flex shrink-0 items-center justify-center font-semibold leading-none ring-1 ring-inset",
        SIZES[size],
        active ? "ring-transparent" : "ring-border/50 text-muted-foreground",
        className,
      )}
      style={
        active
          ? {
              // The accents are mid-lightness, so the raw hue is under 4.5:1
              // on its own tint in the light theme; mostly foreground keeps
              // the letter legible and the tint and ring carry the colour.
              color: `color-mix(in oklch, ${accent} 30%, var(--foreground))`,
              backgroundColor: `color-mix(in oklch, ${accent} 16%, transparent)`,
              boxShadow: `inset 0 0 0 1px color-mix(in oklch, ${accent} 35%, transparent)`,
            }
          : undefined
      }
    >
      {initial ?? (
        <HugeiconsIcon
          icon={Layers01Icon}
          size={size === "sm" ? 12 : 14}
          strokeWidth={2}
          data-testid="space-avatar-icon"
        />
      )}
    </span>
  );
}
