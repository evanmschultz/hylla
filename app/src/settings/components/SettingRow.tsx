import { cn } from "@/lib/utils";
import type { ReactNode } from "react";

type Props = {
  title: ReactNode;
  /** The title Settings search finds this row by, when `title` is not text. */
  searchTitle?: string;
  description?: string;
  children: React.ReactNode;
  className?: string;
};

/**
 * A setting's words beside its control while both have room, and the control
 * below the words once they do not. Zoom narrows every row in CSS px, and a
 * control held beside words with no room left draws over them.
 */
export function SettingRow({
  title,
  searchTitle,
  description,
  children,
  className,
}: Props) {
  return (
    <div
      data-slot="setting-row"
      data-setting-title={
        searchTitle ?? (typeof title === "string" ? title : undefined)
      }
      className={cn(
        "flex flex-wrap items-start justify-between gap-x-4 gap-y-2 rounded-lg border border-border/60 bg-card/60 px-3 py-2.5",
        className,
      )}
    >
      {/* The narrowest the words may get before the control moves below them. */}
      <div className="flex min-w-0 flex-[1_1_9rem] flex-col gap-0.5">
        <span className="text-[0.78125rem] font-medium">{title}</span>
        {description ? (
          <span className="text-[0.65625rem] leading-relaxed text-muted-foreground">
            {description}
          </span>
        ) : null}
      </div>
      <div className="flex max-w-full min-w-0 shrink-0 items-center *:max-w-full">
        {children}
      </div>
    </div>
  );
}
