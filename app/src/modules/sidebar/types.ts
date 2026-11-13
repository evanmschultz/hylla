import type { IconSvgElement } from "@hugeicons/react";
import type { ReactNode } from "react";

/**
 * OPEN id, never a union: a panel set a user cannot change is policy compiled
 * in, and the hardcode-nothing rule forbids that however right today's list happens to be.
 */
export type SidebarViewId = string;

/**
 * The view that lists the terminals. One id on the desktop and the phone, so
 * the phone's own list stands in for the sidebar's rather than beside it.
 */
export const TERMINALS_VIEW: SidebarViewId = "terminals";

/** Two sidebars. Which side each sits on is the declaration's, not the code's. */
export type SidebarGroupId = "primary" | "secondary";

export type SidebarSide = "left" | "right";

export const SIDEBAR_GROUP_IDS: readonly SidebarGroupId[] = [
  "primary",
  "secondary",
];

/**
 * A registry row. `group` SEEDS a panel the declaration has not placed; it
 * never overrides one the declaration has placed.
 *
 * `render` TAKES the shell context rather than closing over it, so the registry
 * is one plain list with no dependency on render order.
 */
export type SidebarPanel<Ctx = unknown> = {
  id: SidebarViewId;
  label: string;
  icon: IconSvgElement;
  group: SidebarGroupId;
  render: (ctx: Ctx) => ReactNode;
  badge?: (ctx: Ctx) => number | undefined;
};

/** What the rail needs, once a panel's badge has been resolved. */
export type SidebarRailItem = {
  id: SidebarViewId;
  label: string;
  icon: IconSvgElement;
  badge?: number;
};

/** The whole user-visible sidebar declaration. */
export type SidebarLayout = {
  /** The side `primary` sits on. `secondary` takes the other. */
  primarySide: SidebarSide;
  /** Panel ids per sidebar, in rail order. */
  groups: Record<SidebarGroupId, SidebarViewId[]>;
  /** Showing panel per sidebar; null is folded. */
  active: Record<SidebarGroupId, SidebarViewId | null>;
};
