/**
 * One fixed run of calls through the phone's real markup client
 * (`phoneMarkup.ts`), and the answers the phone's commands owe it.
 * `FakePhoneMarkup` is held to them in `phoneMarkupContract.test.ts`, and the
 * real commands in `mobile/src-tauri/src/markup.rs` in
 * `phoneMarkupContract.phone-markup.test.ts`, so the fake the board's phone
 * specs rest on can only answer what the phone answers: keeping a file, the
 * refusals of a kept id, a bad id, a hidden name and a blank field, opening a
 * file and what is refused or offered while it is open, a copy the viewer
 * saved, what a relaunch offers and forgets, reading a copy, and discarding.
 *
 * Apple's viewer is the one part outside the run. The person's part in it is
 * three test commands: `test_viewer_shown` waits for the viewer to show,
 * `test_viewer_saves` writes a copy where the viewer writes one, and
 * `test_viewer_closes` closes it. A path the phone chooses is held to the
 * shape of the refusal that names it, never its value.
 */

import type { KanbanAttachment } from "@/lib/hylla";
import { invoke } from "@tauri-apps/api/core";
import {
  discardMarkup,
  openMarkup,
  pendingMarkups,
  readCopy,
  stageMarkup,
} from "./phoneMarkup";

export const ID = "0f1e2d3c-4b5a-4968-8776-655443322110";
export const OTHER = "11111111-2222-4333-8444-555555555555";
const CARD = "hylla.work@main/card/shots";
const FOLDER = "/work/hylla/.hylla/attachments";

function file(name: string): KanbanAttachment {
  return {
    attachment_id: `hylla.work@main/attachment/${name}`,
    file_name: name,
    size: 3,
    sha256: "a".repeat(64),
    media_type: "image/png",
    author: "orchestrator",
    folder: FOLDER,
  };
}

export type Outcome = { ok: unknown } | { err: string };

/** A refusal naming a path the phone chose, held to its shape. */
function shaped(err: string): string {
  return err.replace(/^could not (\w+) .*$/s, "could not $1 <a path>");
}

async function outcome(call: Promise<unknown>): Promise<Outcome> {
  try {
    return { ok: await call };
  } catch (e) {
    return {
      err: shaped(
        typeof e === "string" ? e : e instanceof Error ? e.message : String(e),
      ),
    };
  }
}

/** What the viewer does when the person saves: a copy in the markup's folder. */
export async function viewerSaves(
  id: string,
  name: string,
  text: string,
): Promise<void> {
  await invoke("test_viewer_saves", {
    id,
    name,
    bytes: Array.from(new TextEncoder().encode(text)),
  });
}

const bytes = (text: string): ArrayBuffer =>
  new TextEncoder().encode(text).buffer as ArrayBuffer;

export async function runContract(): Promise<Record<string, Outcome>> {
  const shot = file("shot.png");
  const c: Record<string, Outcome> = {};
  c.stage = await outcome(stageMarkup(ID, CARD, shot, bytes("png")));
  c.stageAgain = await outcome(stageMarkup(ID, CARD, shot, bytes("png")));
  c.stageBadId = await outcome(stageMarkup("../x", CARD, shot, bytes("png")));
  c.stageHiddenName = await outcome(
    stageMarkup(OTHER, CARD, file(".hidden"), bytes("png")),
  );
  c.stageBlankCard = await outcome(stageMarkup(OTHER, "", shot, bytes("png")));
  c.openBadId = await outcome(openMarkup("../x"));
  c.openUnkept = await outcome(openMarkup(OTHER));
  // The viewer stays open, and the person saves a copy in it, while the app
  // is asked for more.
  const opening = outcome(openMarkup(ID));
  c.viewerShown = await outcome(invoke("test_viewer_shown", { id: ID }));
  c.viewerSaves = await outcome(viewerSaves(ID, "shot-markup.png", "inked"));
  c.stageUnmarked = await outcome(
    stageMarkup(OTHER, CARD, file("plain.png"), bytes("png")),
  );
  c.openWhileOpen = await outcome(openMarkup(OTHER));
  // What a relaunch would offer meanwhile leaves the open file alone and
  // forgets the one never marked.
  c.pendingWhileOpen = await outcome(pendingMarkups());
  c.viewerCloses = await outcome(invoke("test_viewer_closes"));
  c.open = await opening;
  c.restageForgotten = await outcome(
    stageMarkup(OTHER, CARD, file("plain.png"), bytes("png")),
  );
  // A relaunch offers the marked file and forgets the one never marked.
  c.pending = await outcome(pendingMarkups());
  c.restageForgottenAgain = await outcome(
    stageMarkup(OTHER, CARD, file("plain.png"), bytes("png")),
  );
  c.read = await outcome(
    readCopy(ID, "shot-markup.png").then(async (blob) => ({
      type: blob.type,
      text: await blob.text(),
    })),
  );
  c.readMissing = await outcome(readCopy(ID, "nope.png"));
  c.readOutside = await outcome(readCopy(ID, "../meta.json"));
  c.discard = await outcome(discardMarkup(ID));
  c.discardAgain = await outcome(discardMarkup(ID));
  c.discardBadId = await outcome(discardMarkup("x"));
  c.pendingAfter = await outcome(pendingMarkups());
  return c;
}

const kept = (
  id: string,
  name: string,
  copies: { name: string; size: number }[],
) => ({
  id,
  card_id: CARD,
  attachment_id: `hylla.work@main/attachment/${name}`,
  file_name: name,
  media_type: "image/png",
  folder: FOLDER,
  copies,
});

/**
 * What the phone owes {@link runContract}, word for word. A call the client
 * answers with nothing is held to answering, not to a value it drops.
 */
export const CONTRACT: Record<string, Outcome> = {
  stage: { ok: kept(ID, "shot.png", []) },
  stageAgain: { err: `markup ${ID} is already kept` },
  stageBadId: { err: '"../x" is not a markup id' },
  stageHiddenName: { err: '".hidden" is not a plain file name' },
  stageBlankCard: { err: "card_id must not be blank" },
  openBadId: { err: '"../x" is not a markup id' },
  openUnkept: { err: "could not read <a path>" },
  viewerShown: { ok: null },
  viewerSaves: { ok: undefined },
  stageUnmarked: { ok: kept(OTHER, "plain.png", []) },
  openWhileOpen: { err: "A file is already open for markup." },
  pendingWhileOpen: { ok: [] },
  viewerCloses: { ok: null },
  open: { ok: kept(ID, "shot.png", [{ name: "shot-markup.png", size: 5 }]) },
  restageForgotten: { ok: kept(OTHER, "plain.png", []) },
  pending: {
    ok: [kept(ID, "shot.png", [{ name: "shot-markup.png", size: 5 }])],
  },
  restageForgottenAgain: { ok: kept(OTHER, "plain.png", []) },
  read: { ok: { type: "image/png", text: "inked" } },
  readMissing: { err: "could not read <a path>" },
  readOutside: { err: '"../meta.json" is not a plain file name' },
  discard: { ok: undefined },
  discardAgain: { ok: undefined },
  discardBadId: { err: '"x" is not a markup id' },
  pendingAfter: { ok: [] },
};
