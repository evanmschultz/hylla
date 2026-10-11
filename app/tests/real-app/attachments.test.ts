import { randomUUID } from "node:crypto";
import {
  chmodSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  realpathSync,
  rmSync,
  symlinkSync,
  unlinkSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import {
  DEFAULT_MAX_BYTES,
  FakeAttachments,
  HOME_DIRECTORY,
} from "../../src/features/attachments/attachmentBoundary.test-support";
import { WebDriver } from "./webdriver";

/**
 * THE ATTACHMENT COMMANDS ON THE REAL DESKTOP APP, against what the app's
 * tests answer for them (`attachmentBoundary.test-support.ts`): where a new
 * file goes, choosing a folder for it, saving it, and copying in one dropped
 * from this computer. Each call is made on
 * the real desktop and on the fake, and the answers must be the same.
 *
 * Opt-in, as every test that opens a window is: it needs a desktop built with
 * the `wdio` feature, running in the background with its HOME set to a folder
 * this test may write in. Without that it reports SKIP.
 *
 *   HYLLA_REALAPP_WEBDRIVER  the app's WebDriver, http://127.0.0.1:<port>
 *   HYLLA_REALAPP_HOME       the app's HOME, a folder open in it
 */

const WEBDRIVER = process.env.HYLLA_REALAPP_WEBDRIVER;
const HOME = process.env.HYLLA_REALAPP_HOME;
const declared = WEBDRIVER !== undefined && HOME !== undefined;

const PNG = new Uint8Array([
  0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x01, 0x02,
]);

describe.skipIf(!declared)("the real desktop app's attachment commands", () => {
  let wd: WebDriver;
  const made: string[] = [];

  /** A new folder under the app's HOME, by its real path, as the desktop names it. */
  function folder(kind: string, git = false): string {
    const dir = path.join(
      HOME as string,
      `${kind}-${randomUUID().slice(0, 8)}`,
    );
    mkdirSync(git ? path.join(dir, ".git") : dir, { recursive: true });
    made.push(dir);
    return realpathSync(dir);
  }

  /** What the real command answered, or rejected with, as the fake says it. */
  function fakeSays(call: () => unknown): { ok: unknown } | { err: unknown } {
    try {
      return { ok: call() };
    } catch (err) {
      return { err };
    }
  }

  /**
   * The words of a refusal and the branch the client takes on it. The reason
   * behind "More" is the desktop's own, from the system or its policy, so a
   * comparison that holds the fake to the desktop compares only these.
   */
  function words(r: unknown) {
    const err = (r as { err?: { error?: string; choose_project?: boolean } })
      .err;
    return { error: err?.error, choose_project: err?.choose_project };
  }

  /** One file sent whole, as the client sends it, on the desktop. */
  function save(
    dir: string,
    name: string,
    bytes: Uint8Array,
    total?: number,
    send?: string,
  ) {
    const part = {
      upload: randomUUID().replaceAll("-", ""),
      dir,
      name,
      offset: 0,
      total: total ?? bytes.byteLength,
      ...(send !== undefined ? { send } : {}),
    };
    return {
      part,
      real: () =>
        wd.invokeRaw("hylla_attachment_save", bytes, {
          "x-hylla-part": JSON.stringify(part),
        }),
    };
  }

  beforeAll(async () => {
    wd = await WebDriver.open(WEBDRIVER as string);
    await wd.until("the IPC bridge in the page", async () =>
      (await wd.run<boolean>(
        "return typeof window.__TAURI_INTERNALS__?.invoke === 'function'",
      ))
        ? true
        : null,
    );
  }, 60_000);

  afterAll(async () => {
    await wd?.close();
    for (const dir of made) rmSync(dir, { recursive: true, force: true });
  });

  it("outside a repository: asks for a folder, takes one in .hylla, and saves there", async () => {
    const project = folder("notes");
    const fake = new FakeAttachments(project, false);
    const same = async (
      real: Promise<{ ok: unknown } | { err: unknown }>,
      assumed: () => unknown,
      what: string,
    ) => {
      const got = await real;
      expect(got, what).toEqual(fakeSays(assumed));
      return got;
    };

    await same(
      wd.invoke("hylla_attachment_place", { dir: project }),
      () => fake.place(),
      "where files go before any choice",
    );

    const first = save(project, "shot.png", PNG);
    await same(
      first.real(),
      () => fake.save(first.part, PNG),
      "a save with nowhere to go",
    );

    // A folder outside the project's .hylla folder is refused.
    await same(
      wd.invoke("hylla_attachment_place_choose", { project, folder: project }),
      () => fake.choose(project, project),
      "the project's root, refused",
    );

    const own = `${project}/.hylla/attachments`;
    await same(
      wd.invoke("hylla_attachment_place_choose", { project, folder: own }),
      () => fake.choose(project, own),
      "the attachments folder, chosen",
    );

    const second = save(project, "shot.png", PNG);
    const saved = await same(
      second.real(),
      () => fake.save(second.part, PNG),
      "a save into the chosen folder",
    );
    expect(Array.from(readFileSync(`${own}/shot.png`))).toEqual(
      Array.from(PNG),
    );
    expect(saved).toMatchObject({ ok: { saved: { media_type: "image/png" } } });

    // A second file of the same name is numbered, never replaces the first.
    const text = new TextEncoder().encode("notes\n");
    const third = save(project, "shot.png", text);
    await same(
      third.real(),
      () => fake.save(third.part, text),
      "a second file of one name",
    );
    expect(existsSync(`${own}/shot (2).png`)).toBe(true);

    // Over the declared limit: refused before a byte is kept.
    const big = save(project, "big.mov", PNG, DEFAULT_MAX_BYTES + 1);
    await same(
      big.real(),
      () => fake.save(big.part, PNG),
      "a file over the limit",
    );
    expect(existsSync(`${own}/big.mov`)).toBe(false);

    // Back to the default: in no repository, that is no folder at all.
    await same(
      wd.invoke("hylla_attachment_place_choose", { project, folder: null }),
      () => fake.choose(project, null),
      "the choice removed",
    );
  });

  it("a file saved for a comment and sent again for it is the file already saved", async () => {
    const project = folder("send", true);
    const own = `${project}/.hylla/attachments`;
    const fake = new FakeAttachments(project, true);
    const send = randomUUID();
    const same = async (
      call: ReturnType<typeof save>,
      bytes: Uint8Array,
      what: string,
    ) => {
      expect(await call.real(), what).toEqual(
        fakeSays(() => fake.save(call.part, bytes)),
      );
    };

    await same(
      save(project, "shot-markup.png", PNG, undefined, send),
      PNG,
      "saved for the comment",
    );
    // A send dropped before its comment landed, tried again under a new upload.
    await same(
      save(project, "shot-markup.png", PNG, undefined, send),
      PNG,
      "sent again: the same file",
    );
    expect(existsSync(`${own}/shot-markup (2).png`)).toBe(false);
    // The saved bytes and more, as a save cut short leaves them and as an
    // app that appends its saves writes them: the saved file, finished.
    const more = new Uint8Array([...PNG, 0x09]);
    await same(
      save(project, "shot-markup.png", more, undefined, send),
      more,
      "the saved bytes and more",
    );
    expect(Array.from(readFileSync(`${own}/shot-markup.png`))).toEqual(
      Array.from(more),
    );
    expect(existsSync(`${own}/shot-markup (2).png`)).toBe(false);
    // Changed bytes are a new file, as any second file of one name is.
    const changed = new Uint8Array([...PNG.slice(0, -1), 0x7f]);
    await same(
      save(project, "shot-markup.png", changed, undefined, send),
      changed,
      "changed bytes",
    );
    expect(existsSync(`${own}/shot-markup (2).png`)).toBe(true);
  });

  it("in a repository: the project's attachments folder, from any folder in it", async () => {
    const project = folder("repo", true);
    const inner = path.join(project, "src");
    mkdirSync(inner);
    const fake = new FakeAttachments(project, true);
    expect(await wd.invoke("hylla_attachment_place", { dir: inner })).toEqual(
      fakeSays(() => fake.place()),
    );
  });

  it("the open project: a folder in a repository opens it, the home folder is no project", async () => {
    const project = folder("repo", true);
    const inner = path.join(project, "src");
    mkdirSync(inner);
    // The app's own home, where `HYLLA_REALAPP_HOME` is made: open in Hylla,
    // and refused as a project, as a home folder always is. (The folder the
    // spec works in is no home: outside a repository, it is a project.)
    const home = realpathSync(path.dirname(HOME as string));
    const fake = new FakeAttachments(project, true, { noProject: [home] });
    expect(await wd.invoke("hylla_open_project_set", { dir: inner })).toEqual(
      fakeSays(() => fake.openProjectSet(inner)),
    );
    expect(await wd.invoke("hylla_open_project", {})).toEqual({
      ok: fake.openProject(),
    });
    const real = await wd.invoke("hylla_open_project_set", { dir: home });
    const said = fakeSays(() => fake.openProjectSet(home));
    expect(words(real)).toEqual(words(said));
    expect(await wd.invoke("hylla_open_project", {})).toEqual({
      ok: { project },
    });
  });

  it("a terminal opens only a repository; a loose folder opens when chosen; a folder Hylla cannot write in never", async () => {
    const loose = folder("loose");
    const locked = folder("locked");
    const home = realpathSync(path.dirname(HOME as string));
    const fake = new FakeAttachments(loose, false, {
      unwritable: [locked],
      home,
    });
    const before = await wd.invoke("hylla_open_project", {});
    expect(
      await wd.invoke("hylla_open_project_set", { dir: loose }),
      "a terminal in a folder outside any repository",
    ).toEqual(fakeSays(() => fake.openProjectSet(loose)));
    expect(
      await wd.invoke("hylla_open_project", {}),
      "the open project, after a terminal passed through a loose folder",
    ).toEqual(before);
    expect(
      await wd.invoke("hylla_open_project_set", { dir: loose, chosen: true }),
      "the same folder, chosen in the project picker",
    ).toEqual(fakeSays(() => fake.openProjectSet(loose, true)));
    expect(await wd.invoke("hylla_open_project", {})).toEqual({
      ok: fake.openProject(),
    });

    chmodSync(locked, 0o555);
    try {
      for (const chosen of [false, true]) {
        const real = await wd.invoke("hylla_open_project_set", {
          dir: locked,
          chosen,
        });
        expect(
          words(real),
          `a folder Hylla cannot write in, chosen ${chosen}`,
        ).toEqual(words(fakeSays(() => fake.openProjectSet(locked, chosen))));
        expect((real as { err?: { detail?: string } }).err?.detail).toContain(
          `Hylla cannot write in ${locked}`,
        );
      }
    } finally {
      chmodSync(locked, 0o755);
    }
    expect(await wd.invoke("hylla_open_project", {})).toEqual({
      ok: { project: loose },
    });

    // The home folder the project picker goes up to, as it asks for it.
    const asked = await wd.invoke("plugin:path|resolve_directory", {
      directory: HOME_DIRECTORY,
    });
    const named = await wd.invoke("workspace_authorize", {
      path: (asked as { ok: string }).ok,
    });
    expect(named).toEqual({
      ok: fake.handle("workspace_authorize", {
        path: fake.handle("plugin:path|resolve_directory", {
          directory: HOME_DIRECTORY,
        }),
      }),
    });
  });

  it("the open project's folder gone: no place, no open project, and opening it again refused", async () => {
    const project = folder("gone", true);
    const fake = new FakeAttachments(project, true);
    expect(await wd.invoke("hylla_open_project_set", { dir: project })).toEqual(
      fakeSays(() => fake.openProjectSet(project)),
    );
    rmSync(project, { recursive: true, force: true });
    fake.gone = true;
    expect(
      await wd.invoke("hylla_attachment_place", { dir: project }),
      "where files go, in a folder that has gone",
    ).toEqual(
      fakeSays(() => fake.handle("hylla_attachment_place", { dir: project })),
    );
    expect(
      await wd.invoke("hylla_open_project", {}),
      "the open project, once its folder has gone",
    ).toEqual({ ok: fake.openProject() });
    expect(
      await wd.invoke("hylla_open_project_set", { dir: project }),
      "opening a folder that has gone",
    ).toEqual(fakeSays(() => fake.openProjectSet(project)));
  });

  it("a file dropped from this computer is copied in as a save of it would be", async () => {
    const dropped = path.join(folder("finder"), "drop me.png");
    writeFileSync(dropped, PNG);
    const source = realpathSync(dropped);

    const loose = folder("loose");
    const nowhere = new FakeAttachments(loose, false);
    nowhere.offer(source, PNG);
    expect(
      await wd.invoke("hylla_attachment_copy_in", { dir: loose, source }),
      "a copy-in with nowhere to go",
    ).toEqual(fakeSays(() => nowhere.copyIn(source, loose)));

    const project = folder("repo", true);
    const fake = new FakeAttachments(project, true);
    fake.offer(source, PNG);
    for (const what of ["the first copy", "a second copy, numbered"]) {
      expect(
        await wd.invoke("hylla_attachment_copy_in", { dir: project, source }),
        what,
      ).toEqual(fakeSays(() => fake.copyIn(source, project)));
    }
    expect(
      Array.from(readFileSync(`${project}/.hylla/attachments/drop me (2).png`)),
    ).toEqual(Array.from(PNG));
    expect(existsSync(source), "the dropped file is left where it was").toBe(
      true,
    );
  });

  it("a file dropped for a comment and dropped again for it is the file already copied in", async () => {
    const dropped = path.join(folder("finder"), "drop again.png");
    writeFileSync(dropped, PNG);
    const source = realpathSync(dropped);
    const project = folder("repo", true);
    const own = `${project}/.hylla/attachments`;
    const fake = new FakeAttachments(project, true);
    fake.offer(source, PNG);
    const send = randomUUID();
    const copy = async (what: string, key?: string) =>
      expect(
        await wd.invoke("hylla_attachment_copy_in", {
          dir: project,
          source,
          ...(key !== undefined ? { send: key } : {}),
        }),
        what,
      ).toEqual(fakeSays(() => fake.copyIn(source, project, key)));

    await copy("copied in for the comment", send);
    // A send dropped before its comment landed, tried again.
    await copy("dropped again for the same comment: the same file", send);
    expect(existsSync(`${own}/drop again (2).png`)).toBe(false);
    // Another comment's drop of the same file is a file of its own.
    await copy("dropped for another comment", randomUUID());
    expect(existsSync(`${own}/drop again (2).png`)).toBe(true);
  });

  it("a dropped file the desktop held for the drop is read where it was held, then removed", async () => {
    const data = process.env.HYLLA_REALAPP_DATA;
    expect(data, "the real-app tier names the app's data folder").toBeTruthy();
    const drops = path.join(realpathSync(data as string), "drops");
    const holding = path.join(drops, `1-${randomUUID().slice(0, 8)}`);
    mkdirSync(holding, { recursive: true });
    const held = path.join(holding, "Screenshot held.png");
    writeFileSync(held, PNG);
    const project = folder("repo", true);
    const fake = new FakeAttachments(project, true, { heldIn: drops });
    fake.offer(held, PNG);
    expect(
      await wd.invoke("hylla_attachment_copy_in", {
        dir: project,
        source: held,
      }),
      "a held copy, copied in",
    ).toEqual(fakeSays(() => fake.copyIn(held, project)));
    expect(existsSync(held), "the held copy goes once saved").toBe(false);
    expect(fake.offered(held), "the fake's held copy goes too").toBe(false);
  });

  it("a folder outside the folders open in Hylla is refused by every command that names one", async () => {
    // The app's own home is what it has open; the system's temporary folder
    // is outside it.
    const appHome = realpathSync(path.dirname(HOME as string));
    const outside = realpathSync(
      mkdtempSync(path.join(realpathSync(tmpdir()), "hylla-outside-")),
    );
    made.push(outside);
    mkdirSync(path.join(outside, ".git"));
    const dropped = path.join(folder("finder"), "outside.png");
    writeFileSync(dropped, PNG);
    const source = realpathSync(dropped);
    const fake = new FakeAttachments(outside, true, { open: [appHome] });
    fake.offer(source, PNG);
    expect(
      await wd.invoke("hylla_attachment_place", { dir: outside }),
      "where files go",
    ).toEqual(
      fakeSays(() => fake.handle("hylla_attachment_place", { dir: outside })),
    );
    for (const chosen of [false, true]) {
      expect(
        await wd.invoke("hylla_open_project_set", { dir: outside, chosen }),
        `opening it, chosen ${chosen}`,
      ).toEqual(fakeSays(() => fake.openProjectSet(outside, chosen)));
    }
    expect(
      await wd.invoke("hylla_attachment_copy_in", { dir: outside, source }),
      "copying a file in there",
    ).toEqual(fakeSays(() => fake.copyIn(source, outside)));

    // Choosing a folder names two: the project and the folder in it. Either
    // one outside is refused, by its own name.
    const inside = folder("inside", true);
    const outsideOwn = `${outside}/.hylla/attachments`;
    for (const [project, chosen, what] of [
      [outside, outsideOwn, "choosing a folder, both outside"],
      [outside, null, "returning a project outside to its default"],
      [inside, outsideOwn, "choosing a folder outside for a project inside"],
    ] as const) {
      expect(
        await wd.invoke("hylla_attachment_place_choose", {
          project,
          folder: chosen,
        }),
        what,
      ).toEqual(fakeSays(() => fake.choose(project, chosen)));
    }

    const saving = save(outside, "outside.png", PNG);
    expect(await saving.real(), "saving a file there").toEqual(
      fakeSays(() => fake.save(saving.part, PNG)),
    );
    expect(existsSync(path.join(outside, ".hylla"))).toBe(false);
    expect(existsSync(path.join(inside, ".hylla"))).toBe(false);
  });

  it("an open project Hylla comes to refuse as no project is no longer open", async () => {
    const data = process.env.HYLLA_REALAPP_DATA;
    expect(data, "the real-app tier names the app's data folder").toBeTruthy();
    const project = folder("refused", true);
    const fake = new FakeAttachments(project, true);
    expect(await wd.invoke("hylla_open_project_set", { dir: project })).toEqual(
      fakeSays(() => fake.openProjectSet(project)),
    );
    // Its .hylla folder becomes a link into Hylla's own data folder, a place
    // Hylla never saves in, so the project is one it refuses from now on.
    const own = path.join(project, ".hylla");
    symlinkSync(realpathSync(data as string), own);
    try {
      fake.noProject.push(project);
      expect(
        await wd.invoke("hylla_open_project", {}),
        "the open project, once Hylla refuses it as no project",
      ).toEqual({ ok: fake.openProject() });
      expect(fake.openProject()).toEqual({ project: null });
      const real = await wd.invoke("hylla_open_project_set", { dir: project });
      expect(words(real), "opening it again").toEqual(
        words(fakeSays(() => fake.openProjectSet(project))),
      );
      expect((real as { err?: { detail?: string } }).err?.detail).toContain(
        `${project} is not a project Hylla can save attachments in`,
      );
      expect(await wd.invoke("hylla_open_project", {})).toEqual({
        ok: { project: null },
      });
    } finally {
      unlinkSync(own);
    }
  });

  it("the open project Hylla can no longer write in is no longer open", async () => {
    const project = folder("locked", true);
    const fake = new FakeAttachments(project, true);
    expect(await wd.invoke("hylla_open_project_set", { dir: project })).toEqual(
      fakeSays(() => fake.openProjectSet(project)),
    );
    chmodSync(project, 0o555);
    try {
      fake.unwritable.push(project);
      expect(
        await wd.invoke("hylla_open_project", {}),
        "the open project, once Hylla cannot write in it",
      ).toEqual({ ok: fake.openProject() });
      expect(fake.openProject()).toEqual({ project: null });
    } finally {
      chmodSync(project, 0o755);
    }
  });
});
