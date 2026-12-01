/**
 * A CSS colour as the canvas paints it, in 0-1 RGBA channels.
 *
 * The browser's own 2D context parses the colour, so every spelling a theme
 * may use (oklch among them) reads exactly as the rest of the window paints
 * it. Null where the document gives no 2D context, or for an empty value.
 */
export function resolveCanvasBackground(
  cssColor: string,
): [number, number, number, number] | null {
  const context = document.createElement("canvas").getContext("2d", {
    willReadFrequently: true,
  });
  if (context === null || cssColor.trim() === "") return null;
  context.fillStyle = "#000000";
  context.fillStyle = cssColor;
  context.fillRect(0, 0, 1, 1);
  const [r, g, b, a] = context.getImageData(0, 0, 1, 1).data;
  return [r / 255, g / 255, b / 255, a / 255];
}
