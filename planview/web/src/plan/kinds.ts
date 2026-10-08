import type { PlanData, PlanNode } from "./api";
import { kindPalette } from "@/features/graph/toCosmos";

/** The colour key: what a node is, from the reader's side. */
export type NodeKind = "read first" | "section" | "decision" | "needs you" | "answered";

export function nodeKind(n: PlanNode): NodeKind {
  if (n.kind === "context") return "read first";
  if (n.answer.length > 0) return "answered";
  // A section can be a call only you make too (Naming): it is counted, and marked, like a decision.
  if (n.needsYou) return "needs you";
  return n.kind === "group" ? "section" : "decision";
}

/** Same ranking toCosmos uses, so the flow boxes and the graph points agree. */
export function planPalette(data: PlanData): Map<string, string> {
  const counts = new Map<string, number>();
  for (const n of data.nodes) {
    const k = nodeKind(n);
    counts.set(k, (counts.get(k) ?? 0) + 1);
  }
  return kindPalette(counts);
}

/** What a node is called on screen: "F1 · How a link crosses stores". */
export function nodeLabel(n: PlanNode): string {
  return n.title;
}
