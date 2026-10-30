import { useChatStore } from "@/modules/ai";
import { seedMessages } from "@/modules/ai/store/chatStore";
import { HELPER_MESSAGES } from "./fixture";

const SESSION = "demo-helper";

/**
 * The helper window's one conversation, seeded before it mounts. No model
 * answered it and no tool ran: the words show what the helper is for, not
 * that a route exists.
 */
export function seedHelper(): void {
  seedMessages.set(SESSION, HELPER_MESSAGES);
  useChatStore.setState({
    sessions: [
      { id: SESSION, title: "Help with this app", createdAt: 1, updatedAt: 1 },
    ],
    activeSessionId: SESSION,
  });
}
