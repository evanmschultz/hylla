import {
  TEXT_ROLE_NAMES,
  type TextRole,
} from "@/modules/settings/fontSettings";

const ROLE = new RegExp(`^text-(${TEXT_ROLE_NAMES.join("|")})!?$`);

/**
 * The text role a class asks for, on the element or the nearest one above it
 * that names one (DL-598). Only an unvaried class counts: `md:text-section`
 * sizes another width, not this one.
 */
export function roleOf(el: Element | null): TextRole | null {
  for (let at = el; at !== null; at = at.parentElement) {
    for (const c of (at.getAttribute("class") ?? "").split(/\s+/)) {
      const m = ROLE.exec(c);
      if (m) return m[1] as TextRole;
    }
  }
  return null;
}
