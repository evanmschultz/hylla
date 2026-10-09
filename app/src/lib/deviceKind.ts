/** The Apple device a page runs on, by the name its owner calls it. */
export type DeviceKind = "iPhone" | "iPad";

type Nav = Pick<Navigator, "platform" | "maxTouchPoints">;

/**
 * `null` off an iPhone or iPad: on a computer there is no "this phone" to
 * name, and a guess would put the wrong word in front of someone.
 */
export function deviceKind(
  nav: Nav | undefined = typeof navigator === "undefined"
    ? undefined
    : navigator,
): DeviceKind | null {
  if (nav === undefined) return null;
  const platform = nav.platform.trim();
  if (platform === "iPhone" || platform === "iPod") return "iPhone";
  if (platform === "iPad") return "iPad";
  // An iPad asks for desktop pages by calling itself a Mac. A Mac has no
  // touch screen, so one with several touch points is the iPad saying so.
  if (platform === "MacIntel" && nav.maxTouchPoints > 1) return "iPad";
  return null;
}
