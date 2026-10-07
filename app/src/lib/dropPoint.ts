import { IS_WINDOWS } from "@/lib/platform";
import { appliedZoom } from "@/lib/useZoom";

/** What every drop target says when a drag arrives with no file path in it. */
export const NO_PATH_DROP =
  "The drop carried no file path. Drop a saved file, for example from Finder.";

/**
 * Where a native file drop landed, in the CSS px that hit-testing needs.
 *
 * wry reports the point in the window's own units: logical points on macOS
 * (`draggingLocation`) and Linux (GTK widget coordinates), physical pixels on
 * Windows (`ScreenToClient`). Page zoom scales CSS px and neither of those, so
 * a logical point is divided by the zoom. A physical pixel is divided by
 * `devicePixelRatio`, which page zoom already folds in.
 */
export function dropPointToCss(
  position: { x: number; y: number },
  physical: boolean = IS_WINDOWS,
): { x: number; y: number } {
  const factor = physical ? window.devicePixelRatio || 1 : appliedZoom();
  return { x: position.x / factor, y: position.y / factor };
}
