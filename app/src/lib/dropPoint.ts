import { IS_WINDOWS } from "@/lib/platform";
import { appliedZoom } from "@/lib/useZoom";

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
