import type { RpcClient } from "@/lib/remote/rpcClient";
import { invoke } from "@tauri-apps/api/core";

/** `PushRegistration` in `mobile/src-tauri/src/push.rs`. */
type PushRegistration = {
  token: string;
  environment: "sandbox" | "production";
  /** This build's bundle id, the topic a push to the token must name. */
  topic: string;
};

/** The phone shell's command for this install's token. */
export const PUSH_TOKEN = "push_device_token";
/** The desktop's command that keeps it for this phone. */
export const PUSH_REGISTER = "phone_push_register";

/**
 * Registers this phone for Apple push with the desktop on `link`: the phone
 * shell asks iOS for the device token (and, the first time, the person), then
 * the desktop keeps it for this phone. Run on every link: Apple may hand out a
 * new token at any launch, and the desktop forgets a dead one.
 *
 * Never throws. The person's own "no", and a build with no native side, are
 * quiet; any other failure is logged, and the desktop's next alert names the
 * missing registration where the person sees it.
 */
export async function registerPush(
  link: Pick<RpcClient, "invoke">,
): Promise<void> {
  try {
    const registration = await invoke<PushRegistration>(PUSH_TOKEN);
    await link.invoke<null>(PUSH_REGISTER, registration);
  } catch (e) {
    const kind = (e as { kind?: unknown } | null)?.kind;
    if (kind === "denied" || kind === "unsupported") return;
    console.error("hylla: registering this phone for Apple push failed:", e);
  }
}
