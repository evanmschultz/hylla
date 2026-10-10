import { type ClassValue, clsx } from "clsx";
import { extendTailwindMerge } from "tailwind-merge";

/**
 * The text roles (`globals.css`, DL-598) are font sizes. Unnamed, the merge
 * would read `text-body` as a colour, and a later colour class would drop the
 * size.
 */
const twMerge = extendTailwindMerge({
  extend: {
    theme: {
      text: ["small", "body", "label", "section", "panel", "page"],
    },
  },
});

export function cn(...inputs: ClassValue[]) {
  return twMerge(clsx(inputs));
}

export function isMarkdownPath(path: string): boolean {
  return /\.(md|markdown|mdx)$/i.test(path);
}
