import type { NoticeTarget } from "@/modules/notices/api";
import { invoke } from "@tauri-apps/api/core";
import { toast } from "sonner";

/**
 * One system notice; a click opens `target`, or only brings Hylla forward.
 * The desktop shows it (`hylla_system_notice`), so every notice the app posts
 * shares one click path and none takes another's clicks. The desktop asks
 * macOS whether Hylla may show notices and says when it may not, so a notice
 * that did not show is a toast the person sees.
 */
export async function osNotify(
  title: string,
  body: string,
  target?: NoticeTarget,
): Promise<void> {
  try {
    await invoke("hylla_system_notice", {
      title,
      body,
      target: target ?? null,
    });
  } catch (e) {
    const why = e instanceof Error ? e.message : String(e);
    console.warn("[hylla] os notification failed:", why);
    toast.error("This computer's notice did not show.", { description: why });
  }
}
