import type { NoticeTarget } from "@/modules/notices/api";
import { invoke } from "@tauri-apps/api/core";
import {
  isPermissionGranted,
  requestPermission,
} from "@tauri-apps/plugin-notification";

let granted = false;

async function ensurePermission(): Promise<boolean> {
  // Cache only the positive result: a transient denial (e.g. the OS prompt
  // dismissed while unfocused) must not disable notifications for the session.
  if (granted) return true;
  let ok = await isPermissionGranted();
  if (!ok) ok = (await requestPermission()) === "granted";
  granted = ok;
  return ok;
}

/**
 * One system notice; a click opens `target`, or only brings Hylla forward.
 * The desktop shows it (`hylla_system_notice`), so every notice the app posts
 * shares one click path and none takes another's clicks.
 */
export async function osNotify(
  title: string,
  body: string,
  target?: NoticeTarget,
): Promise<void> {
  try {
    if (await ensurePermission()) {
      await invoke("hylla_system_notice", {
        title,
        body,
        target: target ?? null,
      });
    }
  } catch (e) {
    console.warn("[hylla] os notification failed:", e);
  }
}
