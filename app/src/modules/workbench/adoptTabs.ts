type TabLike = { id: number; kind: string; spaceId: string };

export type FeatureTabAdoption<K extends string> = {
  /** Views to open in the main area, in tab order, each once. */
  kinds: K[];
  /** The feature tabs to close once their views are open. */
  close: number[];
  /**
   * Spaces left with no tab once those close. A space's last tab cannot close,
   * so each gets a fresh shell first.
   */
  shellsFor: string[];
};

/**
 * What the desktop does with board and graph TABS (the phone's way, restored
 * from a saved space): open them as main-area views and close the tabs.
 * `null` when there are none.
 */
export function adoptFeatureTabs<K extends string>(
  tabs: readonly TabLike[],
  featureKinds: readonly K[],
): FeatureTabAdoption<K> | null {
  const isFeature = (kind: string): kind is K =>
    (featureKinds as readonly string[]).includes(kind);
  const features = tabs.filter((t) => isFeature(t.kind));
  if (features.length === 0) return null;
  const kinds = [...new Set(features.map((t) => t.kind as K))];
  const shellsFor = [...new Set(features.map((t) => t.spaceId))].filter(
    (space) => tabs.every((t) => t.spaceId !== space || isFeature(t.kind)),
  );
  return { kinds, close: features.map((t) => t.id), shellsFor };
}
