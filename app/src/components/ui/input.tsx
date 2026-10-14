import * as React from "react";

import { cn } from "@/lib/utils";

function Input({ className, type, ...props }: React.ComponentProps<"input">) {
  return (
    <input
      type={type}
      data-slot="input"
      className={cn(
        // A search field is round by nature (DL-551); every other field takes
        // the normal corner.
        type === "search" ? "rounded-full" : "rounded-md",
        "h-9 w-full min-w-0 border border-transparent bg-input/50 px-3 py-1 text-label transition-[color,box-shadow,background-color] outline-none file:inline-flex file:h-7 file:border-0 file:bg-transparent file:text-label file:text-foreground placeholder:text-muted-foreground focus-visible:border-ring focus-visible:ring-3 focus-visible:ring-ring/30 disabled:pointer-events-none disabled:cursor-not-allowed disabled:opacity-50 aria-invalid:border-destructive aria-invalid:ring-3 aria-invalid:ring-destructive/20 dark:aria-invalid:border-destructive/50 dark:aria-invalid:ring-destructive/40",
        // A refused field keeps its red edge; when the keyboard lands on it,
        // the ring turns to the focus colour, so focus still shows.
        "aria-invalid:focus-visible:ring-ring/50 dark:aria-invalid:focus-visible:ring-ring/50",
        className,
      )}
      {...props}
    />
  );
}

export { Input };
