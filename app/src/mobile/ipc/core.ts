/**
 * Mobile-mode stand-in for `@tauri-apps/api/core`: the Vite redirect points
 * every importer here, so `invoke` must be routed at module level — the iOS
 * runtime makes `__TAURI_INTERNALS__.invoke` non-writable.
 * This file's own import of the real module is the one the redirect skips.
 */
import {
  type InvokeArgs,
  type InvokeOptions,
  invoke as realInvoke,
} from "@tauri-apps/api/core";
import { route } from "./routes";

export type {
  InvokeArgs,
  InvokeOptions,
  PermissionState,
} from "@tauri-apps/api/core";
export {
  addPluginListener,
  Channel,
  checkPermissions,
  convertFileSrc,
  isTauri,
  PluginListener,
  Resource,
  requestPermissions,
  SERIALIZE_TO_IPC_FN,
  transformCallback,
} from "@tauri-apps/api/core";

export function invoke<T>(
  cmd: string,
  args?: InvokeArgs,
  options?: InvokeOptions,
): Promise<T> {
  return route<T>(realInvoke, cmd, args, options);
}
