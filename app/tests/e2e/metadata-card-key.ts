import { randomUUID } from "node:crypto";
import type { TestInfo } from "@playwright/test";

export const metadataCases = [
  {
    fixture: "distinct native fixture",
    height: 600,
    zoom: 1,
    overflow: false,
  },
  {
    fixture: "duplicate-words control",
    height: 600,
    zoom: 1,
    overflow: false,
  },
  {
    fixture: "distinct native fixture; short 800x480 at 150% layout",
    height: 480,
    zoom: 1.5,
    overflow: true,
  },
  {
    fixture:
      "distinct native fixture; open note resizes 533x320 to 800x600 and back",
    height: 320,
    zoom: 1,
    overflow: true,
  },
  {
    fixture: "entropy placement; open note resizes with an unsent draft",
    height: 320,
    zoom: 1,
    overflow: true,
  },
  {
    fixture:
      "entropy dismissal; metadata and title controls with an unsent draft",
    height: 320,
    zoom: 1,
    overflow: true,
  },
] as const;

export function metadataCardKey(
  testInfo: Pick<TestInfo, "project" | "retry">,
  { height, zoom }: (typeof metadataCases)[number],
): string {
  return `e2e-header-tip-${testInfo.project.name}-${height}-${zoom}-${testInfo.retry}-${Date.now().toString(36)}-${randomUUID()}`;
}
