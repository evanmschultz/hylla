import type { Terminal } from "@xterm/xterm";

/**
 * On the phone each typed character goes through ONE path: its keydown.
 *
 * xterm 6.0.0 cancels the keydown of a lowercase letter, but leaves the
 * space, capitals and punctuation to an uncancelled keypress. The browser
 * then also puts the character in xterm's hidden field and fires `input`,
 * which xterm sends again if it lands after keyup — an order iOS chooses. The
 * field also keeps every such character for iOS to act on (hold-space
 * trackpad mode moves a caret through it). A cancelled keydown leaves the
 * browser nothing to insert, whatever the order.
 */

const sentFromKeydown = new WeakSet<Terminal>();

/** The one character a keydown types, or null for anything else. */
function typedCharacter(event: KeyboardEvent): string | null {
  // An IME composing, or iOS saying so with 229: the composed text arrives
  // through xterm's own composition handling.
  if (event.isComposing || event.keyCode === 229) return null;
  // Chords are xterm's to encode.
  if (event.ctrlKey || event.altKey || event.metaKey) return null;
  // Named keys ("Enter", "Backspace", "Dead", "Unidentified") are longer.
  if ([...event.key].length !== 1) return null;
  return event.key;
}

/**
 * For the terminal's custom key handler: true when this event was the phone's
 * to take, and the handler must then return false so xterm does nothing more.
 */
export function takePhoneKey(term: Terminal, event: KeyboardEvent): boolean {
  if (event.type === "keydown") {
    const text = typedCharacter(event);
    if (text === null) {
      sentFromKeydown.delete(term);
      return false;
    }
    event.preventDefault();
    sentFromKeydown.add(term);
    term.input(text, true);
    return true;
  }
  // A keypress after a cancelled keydown is not supposed to come; if a
  // browser sends one anyway, the character already went.
  if (event.type === "keypress") return sentFromKeydown.has(term);
  if (event.type === "keyup") sentFromKeydown.delete(term);
  return false;
}
