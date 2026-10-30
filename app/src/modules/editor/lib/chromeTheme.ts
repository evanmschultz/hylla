import { codeFontStack } from "@/lib/fonts";
import type { Extension } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import AbsoluteIcon from "@hugeicons/core-free-icons/AbsoluteIcon";
import BoxIcon from "@hugeicons/core-free-icons/BoxIcon";
import BracketsIcon from "@hugeicons/core-free-icons/BracketsIcon";
import CodeIcon from "@hugeicons/core-free-icons/CodeIcon";
import File01Icon from "@hugeicons/core-free-icons/File01Icon";
import FlashIcon from "@hugeicons/core-free-icons/FlashIcon";
import Folder01Icon from "@hugeicons/core-free-icons/Folder01Icon";
import FunctionIcon from "@hugeicons/core-free-icons/FunctionIcon";
import HashtagIcon from "@hugeicons/core-free-icons/HashtagIcon";
import Key01Icon from "@hugeicons/core-free-icons/Key01Icon";
import LeftToRightListBulletIcon from "@hugeicons/core-free-icons/LeftToRightListBulletIcon";
import MathIcon from "@hugeicons/core-free-icons/MathIcon";
import PackageIcon from "@hugeicons/core-free-icons/PackageIcon";
import PuzzleIcon from "@hugeicons/core-free-icons/PuzzleIcon";
import TextFontIcon from "@hugeicons/core-free-icons/TextFontIcon";

type IconGroup = "fn" | "val" | "type" | "iface" | "misc";
type ThemeSpec = Parameters<typeof EditorView.theme>[0];
type IconDef = readonly (readonly [string, Record<string, string | number>])[];

const SVG_ATTR: Record<string, string> = {
  strokeWidth: "stroke-width",
  strokeLinecap: "stroke-linecap",
  strokeLinejoin: "stroke-linejoin",
  fillRule: "fill-rule",
  clipRule: "clip-rule",
};

function iconMask(icon: IconDef): string {
  const body = icon
    .map(([tag, attrs]) => {
      const a = Object.entries(attrs)
        .filter(([k]) => k !== "key")
        .map(([k, v]) => `${SVG_ATTR[k] ?? k}="${v}"`)
        .join(" ");
      return `<${tag} ${a}/>`;
    })
    .join("");
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none">${body}</svg>`;
  return `url("data:image/svg+xml,${encodeURIComponent(svg)}")`;
}

const ICONS: [kind: string, icon: IconDef, group: IconGroup][] = [
  ["function", FunctionIcon, "fn"],
  ["method", FunctionIcon, "fn"],
  ["constructor", FunctionIcon, "fn"],
  ["variable", AbsoluteIcon, "val"],
  ["property", HashtagIcon, "val"],
  ["field", HashtagIcon, "val"],
  ["class", BoxIcon, "type"],
  ["struct", BoxIcon, "type"],
  ["enum", LeftToRightListBulletIcon, "type"],
  ["enummember", LeftToRightListBulletIcon, "type"],
  ["event", FlashIcon, "type"],
  ["interface", PuzzleIcon, "iface"],
  ["type", BracketsIcon, "iface"],
  ["typeparameter", BracketsIcon, "iface"],
  ["namespace", PackageIcon, "iface"],
  ["module", PackageIcon, "iface"],
  ["keyword", Key01Icon, "misc"],
  ["constant", MathIcon, "misc"],
  ["snippet", CodeIcon, "misc"],
  ["text", TextFontIcon, "misc"],
  ["unit", CodeIcon, "misc"],
  ["value", CodeIcon, "misc"],
  ["operator", CodeIcon, "misc"],
  ["reference", CodeIcon, "misc"],
  ["file", File01Icon, "misc"],
  ["folder", Folder01Icon, "misc"],
  ["color", CodeIcon, "misc"],
];

const GROUP_COLORS: Record<IconGroup, { light: string; dark: string }> = {
  fn: { light: "#8a7bb8", dark: "#b3a6d9" },
  val: { light: "#6889b8", dark: "#93b0d6" },
  type: { light: "#b3925f", dark: "#d1b285" },
  iface: { light: "#5f9e96", dark: "#8ec4bc" },
  misc: { light: "#848a93", dark: "#9aa0a8" },
};

const SEVERITY_COLORS = {
  error: { light: "var(--destructive)", dark: "var(--destructive)" },
  warning: { light: "#b45309", dark: "#fbbf24" },
  info: { light: "#2563eb", dark: "#60a5fa" },
  hint: { light: "#6b7280", dark: "#9ca3af" },
} as const;

function iconRules(mode: "light" | "dark"): ThemeSpec {
  const rules: ThemeSpec = {};
  for (const [kind, icon, group] of ICONS) {
    const mask = iconMask(icon);
    rules[`.cm-completionIcon-${kind}`] = {
      backgroundColor: GROUP_COLORS[group][mode],
      WebkitMaskImage: mask,
      maskImage: mask,
    };
  }
  return rules;
}

function lintRules(mode: "light" | "dark"): ThemeSpec {
  const rules: ThemeSpec = {};
  for (const [severity, colors] of Object.entries(SEVERITY_COLORS)) {
    const color = colors[mode];
    rules[`.cm-lintRange-${severity}`] = {
      backgroundImage: "none",
      textDecoration: `underline wavy ${color}`,
      textDecorationThickness: "1px",
      textUnderlineOffset: "4px",
    };
    rules[`.cm-diagnostic-${severity}`] = {
      borderLeft: `3px solid ${color}`,
    };
  }
  return rules;
}

function modeTheme(mode: "light" | "dark"): Extension {
  return EditorView.theme(
    { ...iconRules(mode), ...lintRules(mode) },
    { dark: mode === "dark" },
  );
}

const TOOLTIP_ENTER = {
  animation:
    "cm-tooltip-enter var(--dur-fast, 120ms) var(--ease-premium, ease-out)",
};

// Text sizes are roles, read where the editor sits, so the editor's own size
// reaches its find panel and tooltips too (DL-599).
const chrome = EditorView.theme({
  "@keyframes cm-tooltip-enter": {
    from: { opacity: 0, transform: "scale(0.98) translateY(2px)" },
    to: { opacity: 1, transform: "scale(1) translateY(0)" },
  },

  ".cm-tooltip": {
    backgroundColor: "color-mix(in srgb, var(--popover) 94%, transparent)",
    color: "var(--popover-foreground)",
    border: "1px solid var(--border)",
    borderRadius: "var(--radius-md)",
    boxShadow:
      "0 8px 24px color-mix(in srgb, black 18%, transparent), 0 2px 6px color-mix(in srgb, black 10%, transparent)",
    backdropFilter: "blur(12px)",
    overflow: "hidden",
    ...TOOLTIP_ENTER,
  },

  ".cm-tooltip .documentation": {
    padding: "8px 10px",
    maxWidth: "420px",
    maxHeight: "320px",
    overflowY: "auto",
    fontSize: "var(--fs-body, 0.75rem)",
    lineHeight: "1.55",
    fontFamily: "inherit",
    "& p": { margin: "0 0 6px 0" },
    "& p:last-child": { margin: "0" },
    "& a": { color: "var(--primary)" },
    "& h1, & h2, & h3, & h4": {
      fontSize: "var(--fs-section, 0.875rem)",
      margin: "8px 0 4px 0",
    },
    "& ul, & ol": { margin: "4px 0", paddingLeft: "18px" },
    "& code": {
      fontFamily: codeFontStack(),
      fontSize: "var(--fs-small, 0.6875rem)",
      backgroundColor: "color-mix(in srgb, var(--muted) 70%, transparent)",
      borderRadius: "var(--radius-sm)",
      padding: "1px 4px",
    },
    "& pre": {
      fontFamily: codeFontStack(),
      fontSize: "var(--fs-small, 0.6875rem)",
      backgroundColor: "color-mix(in srgb, var(--muted) 70%, transparent)",
      border: "1px solid color-mix(in srgb, var(--border) 60%, transparent)",
      borderRadius: "var(--radius-sm)",
      padding: "6px 8px",
      margin: "6px 0",
      overflowX: "auto",
      "& code": {
        backgroundColor: "transparent",
        padding: "0",
        borderRadius: "0",
      },
    },
  },

  ".cm-tooltip.cm-tooltip-autocomplete": {
    padding: "4px",
    "& > ul": {
      fontFamily: codeFontStack(),
      fontSize: "var(--fs-body, 0.75rem)",
      maxHeight: "246px",
      minWidth: "220px",
      maxWidth: "460px",
    },
    "& > ul > li": {
      display: "flex",
      alignItems: "center",
      gap: "6px",
      padding: "3px 6px",
      borderRadius: "var(--radius-sm)",
      lineHeight: "1.4",
    },
    "& > ul > li[aria-selected]": {
      backgroundColor: "var(--accent)",
      color: "var(--accent-foreground)",
    },
  },
  ".cm-completionLabel": {
    flex: "0 1 auto",
    overflow: "hidden",
    textOverflow: "ellipsis",
    whiteSpace: "nowrap",
  },
  ".cm-completionMatchedText": {
    textDecoration: "none",
    color: "var(--primary)",
  },
  ".cm-completionDetail": {
    marginLeft: "auto",
    paddingLeft: "12px",
    fontStyle: "normal",
    fontSize: "var(--fs-small, 0.6875rem)",
    color: "var(--muted-foreground)",
    overflow: "hidden",
    textOverflow: "ellipsis",
    whiteSpace: "nowrap",
    maxWidth: "40%",
  },
  ".cm-completionIcon": {
    boxSizing: "border-box",
    width: "14px",
    height: "14px",
    flexShrink: "0",
    opacity: "1",
    padding: "0",
    WebkitMaskRepeat: "no-repeat",
    maskRepeat: "no-repeat",
    WebkitMaskSize: "contain",
    maskSize: "contain",
    WebkitMaskPosition: "center",
    maskPosition: "center",
    "&:after": { content: "none" },
  },
  ".cm-tooltip.cm-completionInfo": {
    padding: "0",
    marginLeft: "6px",
    marginRight: "6px",
  },

  ".cm-tooltip-lint": {
    padding: "0",
  },
  ".cm-diagnostic": {
    padding: "6px 10px",
    fontSize: "var(--fs-body, 0.75rem)",
    lineHeight: "1.5",
    fontFamily: "inherit",
  },
  ".cm-diagnostic:not(:last-child)": {
    borderBottom:
      "1px solid color-mix(in srgb, var(--border) 60%, transparent)",
  },
  ".cm-diagnosticSource": {
    fontSize: "var(--fs-small, 0.6875rem)",
    color: "var(--muted-foreground)",
    opacity: "1",
    marginTop: "2px",
  },
  ".cm-lint-marker": { display: "none" },

  ".cm-panel.cm-search, .cm-panel.cm-gotoLine": {
    display: "flex",
    flexWrap: "wrap",
    alignItems: "center",
    gap: "6px",
    padding: "6px 8px",
    fontSize: "var(--fs-body, 0.75rem)",
    fontFamily: "inherit",
    backgroundColor: "var(--popover)",
    borderBottom: "1px solid var(--border)",
  },
  ".cm-panel.cm-search br": { display: "none" },
  ".cm-panel .cm-textfield": {
    fontFamily: codeFontStack(),
    fontSize: "var(--fs-body, 0.75rem)",
    backgroundColor: "color-mix(in srgb, var(--muted) 50%, transparent)",
    color: "var(--foreground)",
    border: "1px solid var(--border)",
    borderRadius: "var(--radius-sm)",
    padding: "3px 8px",
    outline: "none",
    "&:focus": {
      borderColor: "color-mix(in srgb, var(--ring) 60%, var(--border))",
    },
  },
  ".cm-panel.cm-search .cm-textfield": { minWidth: "180px" },
  ".cm-panel .cm-button": {
    backgroundImage: "none",
    backgroundColor: "color-mix(in srgb, var(--muted) 60%, transparent)",
    color: "var(--foreground)",
    border: "1px solid var(--border)",
    borderRadius: "var(--radius-sm)",
    padding: "3px 10px",
    fontSize: "var(--fs-label, 0.75rem)",
    cursor: "pointer",
    textTransform: "capitalize",
    "&:hover": { backgroundColor: "var(--accent)" },
    "&:active": { backgroundImage: "none" },
  },
  ".cm-panel.cm-search label": {
    display: "inline-flex",
    alignItems: "center",
    gap: "4px",
    fontSize: "var(--fs-small, 0.6875rem)",
    color: "var(--muted-foreground)",
    textTransform: "capitalize",
  },
  ".cm-panel.cm-search input[type=checkbox]": {
    accentColor: "var(--primary)",
  },
  ".cm-panel.cm-search button[name=close]": {
    position: "absolute",
    top: "4px",
    right: "6px",
    width: "20px",
    height: "20px",
    lineHeight: "1",
    borderRadius: "var(--radius-sm)",
    border: "none",
    background: "transparent",
    color: "var(--muted-foreground)",
    fontSize: "var(--fs-section, 0.875rem)",
    cursor: "pointer",
    "&:hover": {
      backgroundColor: "var(--accent)",
      color: "var(--foreground)",
    },
  },

  ".cm-lsp-rename-panel": {
    display: "flex",
    gap: "6px",
    padding: "6px 8px",
    backgroundColor: "var(--popover)",
    borderTop: "1px solid var(--border)",
  },
  ".cm-lsp-rename-input": {
    flex: "1",
    fontFamily: codeFontStack(),
    fontSize: "var(--fs-body, 0.75rem)",
    backgroundColor: "color-mix(in srgb, var(--muted) 50%, transparent)",
    color: "var(--foreground)",
    border: "1px solid var(--border)",
    borderRadius: "var(--radius-sm)",
    padding: "3px 8px",
    outline: "none",
    "&:focus": {
      borderColor: "color-mix(in srgb, var(--ring) 60%, var(--border))",
    },
  },

  ".cm-lsp-locations": {
    fontFamily: codeFontStack(),
    fontSize: "var(--fs-body, 0.75rem)",
    backgroundColor: "var(--popover)",
    color: "var(--popover-foreground)",
    "& .cm-lsp-locations-header": {
      padding: "5px 10px",
      fontSize: "var(--fs-small, 0.6875rem)",
      textTransform: "uppercase",
      letterSpacing: "0.04em",
      color: "var(--muted-foreground)",
      borderBottom: "1px solid var(--border)",
    },
    "& ul": {
      listStyle: "none",
      margin: "0",
      padding: "4px",
      maxHeight: "220px",
      overflowY: "auto",
      outline: "none",
    },
    "& li": {
      padding: "3px 8px",
      borderRadius: "var(--radius-sm)",
      cursor: "pointer",
      whiteSpace: "nowrap",
      overflow: "hidden",
      textOverflow: "ellipsis",
      "&:hover": { backgroundColor: "var(--accent)" },
    },
    "& li.cm-lsp-locations-active": {
      backgroundColor: "var(--accent)",
      color: "var(--accent-foreground)",
    },
  },

  ".cm-tooltip ::-webkit-scrollbar": { width: "8px", height: "8px" },
  ".cm-tooltip ::-webkit-scrollbar-thumb": {
    backgroundColor:
      "color-mix(in srgb, var(--muted-foreground) 30%, transparent)",
    borderRadius: "var(--radius-sm)",
    backgroundClip: "padding-box",
    border: "2px solid transparent",
  },
  ".cm-tooltip ::-webkit-scrollbar-track": { background: "transparent" },
});

const THEME: Extension = Object.freeze([
  chrome,
  modeTheme("light"),
  modeTheme("dark"),
]);

export function chromeTheme(): Extension {
  return THEME;
}
