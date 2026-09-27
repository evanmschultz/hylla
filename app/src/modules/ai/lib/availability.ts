/**
 * False in the phone build (`vite build --mode mobile`). Hylla's AI runs as
 * harness agents; the in-app API chat needs provider keys from the desktop
 * keyring and streams through `ai_http_*`, and neither may cross the phone
 * link. A build-time constant, so the phone bundle drops the chat paths
 * rather than carrying them switched off.
 */
export const AI_CHAT_ON_THIS_BUILD: boolean = import.meta.env.MODE !== "mobile";

export class AiChatUnavailable extends Error {
  override readonly name = "AiChatUnavailable";

  constructor(readonly command: string) {
    super(
      `the AI chat is not part of the phone build: refusing \`${command}\``,
    );
  }
}
