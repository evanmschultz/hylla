import { type DeviceKind, deviceKind } from "@/lib/deviceKind";

/**
 * Where iOS keeps the switch that lets this app reach the home Wi-Fi, by the
 * path Settings shows on this device. `app` is this app as Settings lists it.
 */
export function localNetworkFix(
  app: string,
  kind: DeviceKind | null = deviceKind(),
): string {
  return `On this ${kind ?? "device"}, turn on Settings › Privacy & Security › Local Network › ${app}.`;
}
