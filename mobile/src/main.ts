// Shell: declared board URL -> hosted page. No compiled default URL exists
// (INV-001): with nothing declared the declaration view renders and no
// network request leaves the app. The hosted board opens its own relative
// EventSource, so live updates are the board page's property, not the shell's.
import { load, type Store } from "@tauri-apps/plugin-store";
import { parseBoardUrl } from "./board-url";

/** Store file under the app data dir (HM-P1 (f): Library/Application Support/<id>/). */
const STORE_FILE = "settings.json";
/** Store key holding the user-declared board URL. */
const BOARD_URL_KEY = "board_url";

function byId<T extends HTMLElement>(id: string): T {
  const el = document.getElementById(id);
  if (el === null) {
    throw new Error(`index.html is missing #${id}`);
  }
  return el as T;
}

const declareView = byId<HTMLElement>("declare");
const declareForm = byId<HTMLFormElement>("declare-form");
const urlInput = byId<HTMLInputElement>("board-url-input");
const declareMessage = byId<HTMLParagraphElement>("declare-message");
const hostView = byId<HTMLElement>("host");
const declaredUrl = byId<HTMLSpanElement>("declared-url");
const changeButton = byId<HTMLButtonElement>("change");
const boardFrame = byId<HTMLIFrameElement>("board");

function showDeclare(message: string, prefill: string): void {
  // Drop the frame's document so the board's stream closes while not hosted.
  boardFrame.removeAttribute("src");
  hostView.hidden = true;
  declareMessage.textContent = message;
  urlInput.value = prefill;
  declareView.hidden = false;
}

function showHost(url: string): void {
  declareView.hidden = true;
  declaredUrl.textContent = url;
  boardFrame.src = url;
  hostView.hidden = false;
}

async function start(): Promise<void> {
  const store: Store = await load(STORE_FILE, { autoSave: false });
  const stored = await store.get<unknown>(BOARD_URL_KEY);

  if (stored === undefined) {
    showDeclare("No board is declared. Enter the URL your board server prints.", "");
  } else if (typeof stored !== "string") {
    showDeclare(`Stored ${BOARD_URL_KEY} is not a string; declare the board again.`, "");
  } else {
    const parsed = parseBoardUrl(stored);
    if (parsed.ok) {
      showHost(parsed.url);
    } else {
      showDeclare(`Stored ${BOARD_URL_KEY} is invalid: ${parsed.message}`, stored);
    }
  }

  declareForm.addEventListener("submit", (event) => {
    event.preventDefault();
    const parsed = parseBoardUrl(urlInput.value);
    if (!parsed.ok) {
      declareMessage.textContent = parsed.message;
      return;
    }
    void (async () => {
      try {
        await store.set(BOARD_URL_KEY, parsed.url);
        await store.save();
      } catch (err) {
        declareMessage.textContent = `Could not save the board URL: ${String(err)}`;
        return;
      }
      showHost(parsed.url);
    })();
  });

  changeButton.addEventListener("click", () => {
    showDeclare("Enter a new board URL.", declaredUrl.textContent ?? "");
  });
}

start().catch((err: unknown) => {
  // Fail loud: a store that cannot load leaves the declaration view with the reason.
  showDeclare(`Could not load ${STORE_FILE}: ${String(err)}`, "");
});
