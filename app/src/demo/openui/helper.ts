import { useChatStore } from "@/modules/ai";
import { seedMessages } from "@/modules/ai/store/chatStore";
import { HELPER_MESSAGES } from "./fixture";

const SESSION = "demo-helper";

// A new session would otherwise draw the app's empty state, whose suggestions
// aim at a text box this window does not have, and which says nothing of the
// demo. Set before the window draws the session.
useChatStore.subscribe((now, was) => {
  const id = now.activeSessionId;
  if (id && id !== was.activeSessionId) seedMessages.set(id, HELPER_MESSAGES);
});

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
