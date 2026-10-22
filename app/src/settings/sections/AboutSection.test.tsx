// @vitest-environment jsdom

import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { listBuiltinThemes } from "@/modules/theme/themes";
import committedTexts from "../licence-texts.json";
import committed from "../licences.json";
import { AboutSection } from "./AboutSection";
import { CliCommandCard, type CliStatus } from "./about/CliCommandCard";
import {
  CAME_WITH_TERAX,
  OWN_PROJECTS,
  TERAX,
  THEME_CREDITS,
} from "./about/credits";
import {
  type LicenceFile,
  LicenceLists,
  matches,
  packageView,
} from "./about/LicenceLists";
import type { LicenceTexts } from "./about/licenceTexts";

const NCSA_BLANK = "<Name of Development Group, Name of Institution>";

const texts: LicenceTexts = {
  standard: { MIT: "std-mit", "Apache-2.0": "std-apache", NCSA: "std-ncsa" },
  placeholders: { "std-ncsa": [NCSA_BLANK] },
  hylla: [
    { file: "LICENSE", id: "hylla-licence" },
    { file: "NOTICE", id: "hylla-notice" },
  ],
  terax: [{ file: "LICENSE", id: "terax-licence" }],
  texts: {
    "std-mit": "MIT License\n\nstandard mit text\n",
    "std-apache": "Apache License\n",
    "hylla-licence": "Apache License\n",
    "hylla-notice": "Hylla\nincludes Terax\n",
    "terax-licence": "Apache License\nCopyright 2026 Crynta\n",
    "serde-mit": "serde's own MIT text\n",
    "serde-notice": "serde notice\n",
    "shlex-mit": "MIT License\n\nCopyright (c) 2015 Nicholas Allegra (comex)\n",
    "ai-licence":
      "Copyright 2023 Vercel, Inc.\n\nLicensed under the Apache License\n",
    "os-spdx": "PackageCopyrightText: 2019-2022, The Tauri Programme\n",
    "std-lgpl":
      "GNU LESSER GENERAL PUBLIC LICENSE\nCopyright (C) 1991, 1999 Free Software Foundation, Inc.\n",
    "refi-authors":
      "AUTHORS-MIT:\n        Permission is hereby granted\n\nCOPYRIGHT: (ordered alphabetically)\n        Copyright (C) 2017-2023 Red Hat, Inc.\n",
    "fiat-mit": "Copyright (c) 2015-2020 the fiat-crypto authors\n",
    "fiat-authors": "Andres Erbsen <andreser@mit.edu>\nGoogle Inc.\n",
    "fiat-copyright": "SPDX-License-Identifier: MIT OR Apache-2.0\n",
    "std-ncsa": `University of Illinois/NCSA Open Source License\n\nNeither the names of ${NCSA_BLANK}, nor the names of its contributors may be used.\n`,
  },
};
const loadTexts = async () => texts;

/**
 * Every `<…>` in `text`: from each `<` to the next `>`, or to the end of its
 * line when nothing closes it, so a stray bracket is still seen.
 */
function angleSpans(text: string): string[] {
  const spans: string[] = [];
  for (let at = text.indexOf("<"); at !== -1; at = text.indexOf("<", at + 1)) {
    const end = text.indexOf(">", at);
    const eol = text.indexOf("\n", at);
    spans.push(
      end !== -1
        ? text.slice(at, end + 1)
        : text.slice(at, eol === -1 ? undefined : eol),
    );
  }
  return spans;
}

const LINK = /^<https?:\/\/[^\s<>]+>$/;
const EMAIL = /^<[^\s<>@]+@[^\s<>@]+>$/;

/**
 * Whether a line still holds a template's blank: any `[…]`, a `<…>` that is
 * not an email or a link, or the word year or yyyy. Anything not recognised
 * as filled in counts as a blank.
 */
function hasBlank(line: string): boolean {
  return (
    /\[[^\]]*\]/.test(line) ||
    /\b(year|yyyy)\b/i.test(line) ||
    angleSpans(line).some((s) => !EMAIL.test(s) && !LINK.test(s))
  );
}

/**
 * A line naming a holder: "Copyright" then a sign, a year or a blank; or the
 * sign alone then a year or a blank. A list item such as Apache's "(c) You
 * must retain" or Unicode's heading "COPYRIGHT AND PERMISSION NOTICE" is not.
 */
function isHolderLine(line: string): boolean {
  const dated = /^([0-9<[]|year|yyyy)/i;
  const lower = line.trim().toLowerCase();
  if (lower.startsWith("copyright")) {
    const rest = lower.slice("copyright".length).trimStart();
    return dated.test(rest) || rest.startsWith("(c)") || rest.startsWith("©");
  }
  return ["(c)", "©"].some(
    (p) => lower.startsWith(p) && dated.test(lower.slice(p.length).trimStart()),
  );
}

/** The licence documents' own copyright lines, which name who wrote the licence. */
const DOCUMENT_COPYRIGHT: Record<string, string> = {
  "LGPL-2.1-or-later":
    "Copyright (C) 1991, 1999 Free Software Foundation, Inc.",
  "Unicode-3.0": "Copyright © 1991-2023 Unicode, Inc.",
};

describe("the blank and holder-line detectors", () => {
  it("fire on every blank and holder line, and on no filled line or clause", () => {
    for (const line of [
      "Copyright (c) <year> <copyright holders>",
      "Copyright [yyyy] [name of copyright owner]",
      "Copyright (C) YEAR by AUTHOR EMAIL",
      "Copyright (c) 2021 <Your Name>",
      "Copyright (c) 2021 Someone <",
    ]) {
      expect(hasBlank(line), line).toBe(true);
    }
    for (const line of [
      "Copyright (c) 2021 Catppuccin",
      "Copyright (c) 2016-present Sven Greb <development@svengreb.de> (https://www.svengreb.de)",
      "For more information, please refer to <http://unlicense.org/>",
    ]) {
      expect(hasBlank(line), line).toBe(false);
    }
    for (const line of [
      'Copyright (c) 2004-2010 by Internet Systems Consortium, Inc. ("ISC")',
      "Copyright (c) 1995-2003 by Internet Software Consortium",
      "Copyright (c) <year> <copyright holders>",
      "     Copyright (C) year  name of author",
      "Copyright © 1991-2023 Unicode, Inc.",
      "(c) 2019 The Tauri Programme",
      "© <year> <owner>",
    ]) {
      expect(isHolderLine(line), line).toBe(true);
    }
    for (const line of [
      "COPYRIGHT AND PERMISSION NOTICE",
      "     (c) You must retain, in the Source form of any Derivative Works",
      "(c) under Patent Claims infringed by Covered Software in the absence of",
      "copyright notice and this permission notice appear in all copies.",
    ]) {
      expect(isHolderLine(line), line).toBe(false);
    }
  });
});

/** Every call to the desktop's hylla command, in order. */
let cliCalls: string[];
/** What the desktop's hylla command answers, or throws as its refusal. */
let cli: (cmd: "hylla_cli_status" | "hylla_cli_install") => unknown;

/**
 * The desktop under the About section, at Tauri's own boundary: the OS
 * plugin's values as the host injects them, the app plugin, the opener and
 * the hylla command, through Tauri's IPC mock.
 */
function desktop(platform = "macos") {
  Object.assign(window, {
    __TAURI_OS_PLUGIN_INTERNALS__: {
      platform,
      arch: "aarch64",
      family: "unix",
      os_type: platform,
      version: "26.0",
      eol: "\n",
      exe_extension: "",
    },
  });
  mockWindows("settings");
  mockIPC((cmd) => {
    switch (cmd) {
      case "plugin:app|name":
        return "Hylla";
      case "plugin:app|version":
        return "0.0.1";
      case "plugin:app|identifier":
        return "app.hylla.test.about";
      case "plugin:opener|open_url":
        return null;
      case "hylla_cli_status":
      case "hylla_cli_install":
        cliCalls.push(cmd);
        return cli(cmd);
      default:
        throw `the test's desktop has no ${cmd}`;
    }
  });
}

beforeEach(() => {
  cliCalls = [];
  cli = () => base;
  desktop();
});

afterEach(() => {
  cleanup();
  clearMocks();
});

const base: CliStatus = {
  state: "missing",
  link: "~/.local/bin/hylla",
  linkDir: "~/.local/bin",
  pointsAt: null,
  pathChecked: true,
  onPath: true,
  shadowedBy: null,
  profile: "~/.zprofile",
  pathLine: 'export PATH="$HOME/.local/bin:$PATH"',
};

describe("credits", () => {
  it("names Terax first, then the themes, then bage and lagom", () => {
    render(<AboutSection loadTexts={loadTexts} />);
    const credits = screen.getByTestId("about-credits");
    const names = within(credits)
      .getAllByTestId("credit-name")
      .map((b) => b.textContent);
    expect(names[0]).toBe("Terax");
    expect(names.slice(-2)).toEqual(["bage", "lagom"]);
    expect(names).toContain("Catppuccin");
    expect(names).toContain("Caffeine");
    expect(credits.textContent).toContain(
      "The Terax, Claude, Tide and Sage themes came with Terax. We could not trace where they came from before that.",
    );
  });

  it("names where every credit was checked", () => {
    for (const c of [TERAX, ...Object.values(THEME_CREDITS), ...OWN_PROJECTS]) {
      expect(c.source, c.name).toMatch(/^https:\/\/github\.com\/.+/);
      expect(c.url, c.name).toMatch(/^https:\/\//);
    }
  });

  it("shows a theme's licence as its holder's line over the standard text", async () => {
    render(<AboutSection loadTexts={loadTexts} />);
    const button = screen.getByRole("button", {
      name: "MIT: licence of Catppuccin",
    });
    fireEvent.click(button);
    const text = await screen.findByTestId("licence-text");
    expect(text.textContent).toContain("Copyright (c) 2021 Catppuccin");
    expect(text.textContent).toContain("standard mit text");
  });

  it("every theme credit names its holder, or says why it cannot", () => {
    for (const c of Object.values(THEME_CREDITS)) {
      expect(Boolean(c.copyright) !== Boolean(c.noHolder), c.name).toBe(true);
    }
  });

  // A credit's line is shown above the standard text, so a blank copied from
  // a licence template would read as ours.
  it("no hand-written credit line carries a template's blank", () => {
    for (const c of [TERAX, ...Object.values(THEME_CREDITS), ...OWN_PROJECTS]) {
      for (const line of [c.copyright, c.noHolder]) {
        if (line) expect(hasBlank(line), `${c.name}: ${line}`).toBe(false);
      }
    }
  });

  it("says why a theme names no holder, in that theme's own facts", async () => {
    render(<AboutSection loadTexts={loadTexts} />);
    // Asked of the credits only: once the licence lists load, a role query
    // over the whole page weighs every one of their thousands of rows.
    const credit = (name: string) =>
      within(screen.getByTestId("about-credits")).getByRole("button", { name });
    // Gruvbox has no licence file at all, so "no licence file names one"
    // would hide that. Its README's own words are quoted: X11 is a licence of
    // its own.
    fireEvent.click(credit("MIT: licence of Gruvbox"));
    expect((await screen.findByTestId("licence-holder")).textContent).toBe(
      'Gruvbox has no licence file. Its README says "MIT/X11". Its colour file names morhetz as the author.',
    );
    fireEvent.keyDown(document.activeElement ?? document.body, {
      key: "Escape",
    });
    await waitFor(() =>
      expect(screen.queryByTestId("licence-text")).toBeNull(),
    );
    // tweakcn's LICENSE is the Apache text, whose only holder slot is the
    // sample notice most Apache licences leave unfilled, and nothing in the
    // project names Sahaj Jain: the GitHub account does.
    fireEvent.click(credit("Apache-2.0: licence of Caffeine"));
    expect((await screen.findByTestId("licence-holder")).textContent).toBe(
      "tweakcn's licence file names no copyright holder. The project is on Sahaj Jain's GitHub account (jnsahaj).",
    );
    fireEvent.keyDown(document.activeElement ?? document.body, {
      key: "Escape",
    });
    await waitFor(() =>
      expect(screen.queryByTestId("licence-text")).toBeNull(),
    );
    // A credit whose licence file names its holder shows that line instead.
    fireEvent.click(credit("MIT: licence of Catppuccin"));
    await screen.findByTestId("licence-text");
    expect(screen.queryByTestId("licence-holder")).toBeNull();
  });

  it("shows Terax's own licence and Hylla's licence and notice", async () => {
    render(<AboutSection loadTexts={loadTexts} />);
    // Each role query is asked of its own part of the page, never of the
    // licence lists' thousands of rows.
    fireEvent.click(
      within(screen.getByTestId("about-credits")).getByRole("button", {
        name: "Apache-2.0: licence of Terax",
      }),
    );
    expect((await screen.findByTestId("licence-text")).textContent).toContain(
      "Copyright 2026 Crynta",
    );
    fireEvent.keyDown(document.activeElement ?? document.body, {
      key: "Escape",
    });
    await waitFor(() =>
      expect(screen.queryByTestId("licence-text")).toBeNull(),
    );
    const facts = screen.getByText("Bundle ID").closest("dl");
    if (facts === null) throw new Error("the about facts are not a list");
    fireEvent.click(
      within(facts).getByRole("button", {
        name: "Apache 2.0: Hylla's licence and notice",
      }),
    );
    const hylla = await screen.findByTestId("licence-text");
    expect(hylla.textContent).toContain("NOTICE");
    expect(hylla.textContent).toContain("includes Terax");
  });

  it("credits every built-in theme, by its own name", () => {
    for (const theme of listBuiltinThemes()) {
      const credit = THEME_CREDITS[theme.id];
      const viaTerax = (CAME_WITH_TERAX as readonly string[]).includes(
        theme.id,
      );
      expect(credit !== undefined || viaTerax, theme.id).toBe(true);
      if (credit) expect(credit.name).toBe(theme.name);
    }
  });
});

describe("the hylla command", () => {
  it("installs on one click and then offers only a re-check", async () => {
    cli = (cmd) =>
      cmd === "hylla_cli_install" ? { ...base, state: "installed" } : base;
    render(<CliCommandCard />);
    fireEvent.click(
      await screen.findByRole("button", { name: "Install hylla command" }),
    );
    expect(await screen.findByText(/Installed at/)).toBeTruthy();
    expect(cliCalls).toEqual(["hylla_cli_status", "hylla_cli_install"]);
    expect(
      screen.queryByRole("button", { name: "Install hylla command" }),
    ).toBeNull();
    expect(screen.getByRole("button", { name: "Check again" })).toBeTruthy();
  });

  it("says which line to add when the terminal cannot find it", async () => {
    cli = () => ({ ...base, state: "installed", onPath: false });
    render(<CliCommandCard />);
    const hint = await screen.findByTestId("about-cli-path-hint");
    expect(hint.textContent).toContain("~/.zprofile");
    expect(hint.textContent).toContain(base.pathLine);
  });

  it("says the line was copied, or that it could not be, never nothing", async () => {
    const writeText = vi.fn();
    Object.defineProperty(navigator, "clipboard", {
      value: { writeText },
      configurable: true,
    });
    cli = () => ({ ...base, state: "installed", onPath: false });
    render(<CliCommandCard />);
    const copy = await screen.findByRole("button", {
      name: "Copy the PATH line",
    });

    writeText.mockResolvedValueOnce(undefined);
    fireEvent.click(copy);
    await waitFor(() => expect(writeText).toHaveBeenCalledWith(base.pathLine));
    expect(
      (await screen.findByTestId("about-cli-copy-status")).textContent,
    ).toBe("Copied.");

    writeText.mockRejectedValueOnce(new Error("denied"));
    fireEvent.click(copy);
    await waitFor(() =>
      expect(screen.getByTestId("about-cli-copy-status").textContent).toBe(
        "Could not copy. Select the line and copy it yourself.",
      ),
    );
    expect(
      screen.getByTestId("about-cli-copy-status").getAttribute("role"),
    ).toBe("status");
  });

  it("names a hylla that runs first", async () => {
    cli = () => ({
      ...base,
      state: "installed",
      shadowedBy: "~/.cargo/bin/hylla",
    });
    render(<CliCommandCard />);
    expect(
      (await screen.findByTestId("about-cli-shadowed")).textContent,
    ).toContain("~/.cargo/bin/hylla");
  });

  it("shows a refusal as an error, with its reason", async () => {
    cli = (cmd) => {
      if (cmd === "hylla_cli_install")
        throw "~/.local/bin/hylla already exists and is not from Hylla. Remove it, then try again.";
      return base;
    };
    render(<CliCommandCard />);
    fireEvent.click(
      await screen.findByRole("button", { name: "Install hylla command" }),
    );
    const alert = await screen.findByRole("alert");
    expect(alert.getAttribute("data-tone")).toBe("error");
    expect(alert.textContent).toContain("Remove it");
  });

  it("offers no install over another program's hylla", async () => {
    cli = () => ({
      ...base,
      state: "foreign",
      pointsAt: "~/.cargo/bin/hylla",
    });
    render(<CliCommandCard />);
    expect(
      (await screen.findByTestId("about-cli-status")).textContent,
    ).toContain("taken by another program");
    expect(
      screen.queryByRole("button", { name: "Install hylla command" }),
    ).toBeNull();
    expect(screen.getByRole("button", { name: "Check again" })).toBeTruthy();
  });

  it("offers to take the command over from another Hylla app", async () => {
    cli = () => ({
      ...base,
      state: "other_hylla",
      pointsAt: "/Applications/Hylla Dev.app/Contents/MacOS/Hylla",
    });
    render(<CliCommandCard />);
    const status = await screen.findByTestId("about-cli-status");
    expect(status.textContent).toContain("opens another Hylla app");
    expect(status.textContent).toContain("Hylla Dev.app");
    expect(
      screen.getByRole("button", { name: "Install hylla command" }),
    ).toBeTruthy();
  });

  it("is not offered off macOS", () => {
    desktop("ios");
    render(<AboutSection />);
    expect(screen.queryByTestId("about-cli")).toBeNull();
    expect(cliCalls).toEqual([]);
  });
});

describe("licence lists", () => {
  const file: LicenceFile = {
    rust: [
      {
        name: "serde",
        version: "1.0.0",
        license: "MIT OR Apache-2.0",
        texts: [
          { file: "LICENSE-MIT", id: "serde-mit" },
          { file: "NOTICE", id: "serde-notice" },
        ],
      },
      {
        name: "ring",
        version: "0.17.0",
        license: "Apache-2.0 AND ISC",
        texts: [{ file: "LICENSE", id: "std-apache" }],
      },
      {
        name: "shlex",
        version: "2.0.1",
        license: "MIT OR Apache-2.0",
        texts: [
          { file: "LICENSE-MIT", id: "shlex-mit" },
          { file: "Apache-2.0", id: "std-apache", standard: true },
        ],
        authors: ["comex"],
      },
      {
        name: "r-efi",
        version: "5.3.0",
        license: "MIT OR Apache-2.0 OR LGPL-2.1-or-later",
        texts: [
          { file: "AUTHORS", id: "refi-authors", attribution: true },
          { file: "Apache-2.0", id: "std-apache", standard: true },
          { file: "LGPL-2.1-or-later", id: "std-lgpl", standard: true },
        ],
        authors: [],
      },
      {
        name: "fiat-crypto",
        version: "0.2.9",
        license: "MIT OR Apache-2.0",
        texts: [
          { file: "LICENSE-MIT", id: "fiat-mit" },
          { file: "AUTHORS", id: "fiat-authors", attribution: true },
          { file: "COPYRIGHT", id: "fiat-copyright", attribution: true },
          { file: "Apache-2.0", id: "std-apache", standard: true },
        ],
        authors: ["Fiat Crypto library authors <jgross@mit.edu>"],
      },
      {
        name: "libfuzzer-sys",
        version: "0.4.13",
        license: "(MIT OR Apache-2.0) AND NCSA",
        texts: [
          { file: "LICENSE-MIT", id: "serde-mit" },
          { file: "NCSA", id: "std-ncsa", standard: true },
        ],
        authors: [],
      },
    ],
    npm: [
      {
        name: "react",
        version: "19.0.0",
        license: "MIT",
        texts: [{ file: "MIT", id: "std-mit", standard: true }],
        authors: ["Kenny Wong <k@example.test>", "Wilson Page"],
      },
      {
        name: "ai",
        version: "6.0.207",
        license: "Apache-2.0",
        texts: [
          { file: "LICENSE", id: "ai-licence" },
          { file: "Apache-2.0", id: "std-apache", standard: true },
        ],
        authors: [],
      },
      {
        name: "plugin-os",
        version: "2.3.0",
        license: "MIT OR Apache-2.0",
        texts: [
          { file: "LICENSE.spdx", id: "os-spdx" },
          { file: "MIT", id: "std-mit", standard: true },
          { file: "Apache-2.0", id: "std-apache", standard: true },
        ],
        authors: [],
      },
      {
        name: "anon",
        version: "1.0.0",
        license: "MIT",
        texts: [{ file: "MIT", id: "std-mit", standard: true }],
        authors: [],
      },
    ],
  };

  it("opens a package's own licence and notice texts, and gives focus back", async () => {
    render(<LicenceLists load={async () => file} loadTexts={loadTexts} />);
    fireEvent.change(
      await screen.findByLabelText("Find a package or licence"),
      {
        target: { value: "serde" },
      },
    );
    const button = screen.getByRole("button", {
      name: "MIT OR Apache-2.0: licence text of serde 1.0.0",
    });
    button.focus();
    fireEvent.click(button);
    const text = await screen.findByTestId("licence-text");
    expect(text.textContent).toContain("LICENSE-MIT");
    expect(text.textContent).toContain("serde's own MIT text");
    expect(text.textContent).toContain("serde notice");
    fireEvent.keyDown(text, { key: "Escape" });
    await waitFor(() => expect(document.activeElement).toBe(button));
  });

  it("says which licence's text is the standard one", async () => {
    render(<LicenceLists load={async () => file} loadTexts={loadTexts} />);
    fireEvent.change(
      await screen.findByLabelText("Find a package or licence"),
      {
        target: { value: "react" },
      },
    );
    fireEvent.click(
      screen.getByRole("button", { name: "MIT: licence text of react 19.0.0" }),
    );
    const dialog = await screen.findByRole("dialog");
    expect(dialog.textContent).toContain(
      "MIT. For MIT, the standard text is shown.",
    );
    expect(
      within(dialog)
        .getAllByRole("heading", { level: 3 })
        .map((h) => h.textContent),
    ).toEqual(["Standard MIT text"]);
    expect(dialog.textContent).toContain("standard mit text");
  });

  /** Opens one list from its bar, as a person does with no search typed. */
  async function openList(title: "Rust crates" | "npm packages") {
    fireEvent.click(
      await screen.findByRole("button", {
        name: new RegExp(`^Show ${title} `),
      }),
    );
  }

  it("shows a package's own text and the standard text of a licence it ships none of, each labelled", async () => {
    render(<LicenceLists load={async () => file} loadTexts={loadTexts} />);
    await openList("Rust crates");
    fireEvent.click(
      await screen.findByRole("button", {
        name: "MIT OR Apache-2.0: licence text of shlex 2.0.1",
      }),
    );
    const dialog = await screen.findByRole("dialog");
    expect(dialog.textContent).toContain(
      "MIT OR Apache-2.0. For Apache-2.0, the standard text is shown.",
    );
    expect(
      within(dialog)
        .getAllByRole("heading", { level: 3 })
        .map((h) => h.textContent),
    ).toEqual(["LICENSE-MIT", "Standard Apache-2.0 text"]);
    const text = screen.getByTestId("licence-text");
    expect(text.textContent).toContain("Copyright (c) 2015 Nicholas Allegra");
    expect(text.textContent).toContain("Apache License");
  });

  /** Each text's heading, paired with the holder lines inside its section. */
  function holderLinesBySection(dialog: HTMLElement): [string, string[]][] {
    return within(dialog)
      .getAllByRole("heading", { level: 3 })
      .map((h) => {
        const section = h.closest("section");
        if (!section) throw new Error(`no section around ${h.textContent}`);
        return [
          h.textContent ?? "",
          within(section)
            .queryAllByTestId("standard-holder")
            .map((p) => p.textContent ?? ""),
        ];
      });
  }

  async function openPackage(name: string): Promise<HTMLElement> {
    render(<LicenceLists load={async () => file} loadTexts={loadTexts} />);
    fireEvent.change(
      await screen.findByLabelText("Find a package or licence"),
      { target: { value: name } },
    );
    fireEvent.click(
      screen.getByRole("button", {
        name: new RegExp(`licence text of ${name} `),
      }),
    );
    await screen.findByTestId("licence-text");
    return screen.getByRole("dialog");
  }

  it("shows no holder line for a package that ships its own texts only", async () => {
    const dialog = await openPackage("serde");
    expect(holderLinesBySection(dialog)).toEqual([
      ["LICENSE-MIT", []],
      ["NOTICE", []],
    ]);
    expect(within(dialog).queryByTestId("standard-holder")).toBeNull();
    expect(within(dialog).queryByTestId("licence-holder")).toBeNull();
  });

  it("puts the declared-authors line on the standard text only, never on the package's own file", async () => {
    const dialog = await openPackage("shlex");
    expect(holderLinesBySection(dialog)).toEqual([
      ["LICENSE-MIT", []],
      [
        "Standard Apache-2.0 text",
        [
          "This standard text does not name this package's copyright holder. Its manifest names: comex.",
        ],
      ],
    ]);
    // The own file's holder line stays as written, with nothing set against it.
    expect(dialog.textContent).toContain(
      "Copyright (c) 2015 Nicholas Allegra (comex)",
    );
    expect(within(dialog).queryByTestId("licence-holder")).toBeNull();
  });

  it("never says the package names no holder beside an own file that names one", async () => {
    const dialog = await openPackage("ai");
    expect(holderLinesBySection(dialog)).toEqual([
      ["LICENSE", []],
      [
        "Standard Apache-2.0 text",
        [
          "This standard text does not name this package's copyright holder. Its manifest names no authors.",
        ],
      ],
    ]);
    expect(dialog.textContent).toContain("Copyright 2023 Vercel, Inc.");
    expect(dialog.textContent).not.toMatch(
      /names no copyright holder|not stated in this package|ships no text of its own/i,
    );
    expect(within(dialog).queryByTestId("licence-holder")).toBeNull();
  });

  it("gives each standard text of a dual licence its own line, and the own file none", async () => {
    const dialog = await openPackage("plugin-os");
    const line =
      "This standard text does not name this package's copyright holder. Its manifest names no authors.";
    expect(holderLinesBySection(dialog)).toEqual([
      ["LICENSE.spdx", []],
      ["Standard MIT text", [line]],
      ["Standard Apache-2.0 text", [line]],
    ]);
    expect(within(dialog).queryByTestId("licence-holder")).toBeNull();
  });

  it("names a no-file package's declared authors without calling them holders, and says when it declares none", async () => {
    render(<LicenceLists load={async () => file} loadTexts={loadTexts} />);
    await openList("npm packages");
    fireEvent.click(
      await screen.findByRole("button", {
        name: "MIT: licence text of react 19.0.0",
      }),
    );
    expect((await screen.findByTestId("standard-holder")).textContent).toBe(
      "This standard text does not name this package's copyright holder. Its manifest names: Kenny Wong <k@example.test>, Wilson Page.",
    );
    fireEvent.keyDown(screen.getByTestId("licence-text"), { key: "Escape" });
    await waitFor(() =>
      expect(screen.queryByTestId("licence-text")).toBeNull(),
    );

    fireEvent.click(
      screen.getByRole("button", { name: "MIT: licence text of anon 1.0.0" }),
    );
    expect((await screen.findByTestId("standard-holder")).textContent).toBe(
      "This standard text does not name this package's copyright holder. Its manifest names no authors.",
    );
  });

  it("opens every list while a search is typed, and folds them again when it is cleared", async () => {
    render(<LicenceLists load={async () => file} loadTexts={loadTexts} />);
    const box = await screen.findByLabelText("Find a package or licence");
    const bars = () =>
      screen
        .getAllByRole("button", {
          name: /^(Show|Hide) (Rust crates|npm packages) /,
        })
        .map((b) => b.getAttribute("aria-expanded"));
    expect(bars()).toEqual(["false", "false"]);
    fireEvent.change(box, { target: { value: "MIT" } });
    expect(bars()).toEqual(["true", "true"]);
    fireEvent.change(box, { target: { value: "" } });
    expect(bars()).toEqual(["false", "false"]);
  });

  it("keeps a list opened the moment the lists appear, on a machine too slow to settle them first", async () => {
    // React's scheduler yields once its time slice is spent, so on a loaded
    // machine the lists can be on the page, and pressed, before the work
    // React runs after drawing them. Each reading of the clock here spends a
    // slice, so that work is always left until after the press.
    const now = performance.now.bind(performance);
    let spent = 0;
    const clock = vi.spyOn(performance, "now").mockImplementation(() => {
      spent += 50;
      return now() + spent;
    });
    try {
      render(<LicenceLists load={async () => file} loadTexts={loadTexts} />);
      await openList("npm packages");
      expect(
        await screen.findByRole("button", {
          name: "MIT: licence text of react 19.0.0",
        }),
      ).toBeTruthy();
      expect(
        screen.getByRole("button", { name: /^Hide npm packages / }),
      ).toBeTruthy();
    } finally {
      clock.mockRestore();
    }
  });

  it("shows a root AUTHORS file as the package's own, and points to it instead of saying nobody is named", async () => {
    const dialog = await openPackage("r-efi");
    expect(dialog.textContent).toContain(
      "For Apache-2.0 and LGPL-2.1-or-later, the standard texts are shown.",
    );
    const line =
      "This standard text does not name this package's copyright holder. See its AUTHORS file.";
    expect(holderLinesBySection(dialog)).toEqual([
      ["AUTHORS", []],
      ["Standard Apache-2.0 text", [line]],
      ["Standard LGPL-2.1-or-later text", [line]],
    ]);
    expect(dialog.textContent).toContain(
      "Copyright (C) 2017-2023 Red Hat, Inc.",
    );
    expect(dialog.textContent).not.toMatch(
      /declares no authors|names no authors|ships no text of its own/i,
    );
  });

  it("names the manifest's authors and every attribution file together", async () => {
    const dialog = await openPackage("fiat-crypto");
    expect(holderLinesBySection(dialog)).toEqual([
      ["LICENSE-MIT", []],
      ["AUTHORS", []],
      ["COPYRIGHT", []],
      [
        "Standard Apache-2.0 text",
        [
          "This standard text does not name this package's copyright holder. Its manifest names: Fiat Crypto library authors <jgross@mit.edu>. See also its AUTHORS and COPYRIGHT files.",
        ],
      ],
    ]);
  });

  it("says beside a standard text that a blank in it is the licence as published", async () => {
    const dialog = await openPackage("libfuzzer-sys");
    const blanks = within(dialog).getAllByTestId("kept-blank");
    expect(blanks.map((b) => b.textContent)).toEqual([
      `This licence, as published, leaves a blank: ${NCSA_BLANK}. We show it unchanged.`,
    ]);
    // Beside that text only, never beside the package's own file.
    expect(blanks[0].closest("section")?.querySelector("h3")?.textContent).toBe(
      "Standard NCSA text",
    );
    expect(dialog.textContent).toContain(`Neither the names of ${NCSA_BLANK}`);
  });

  it("names no blank beside a text that keeps none", async () => {
    const dialog = await openPackage("shlex");
    expect(within(dialog).queryByTestId("kept-blank")).toBeNull();
  });

  it("a text that is missing or will not load is an error, not a blank", async () => {
    const broken: LicenceFile = {
      rust: [{ ...file.rust[0], texts: [{ file: "LICENSE", id: "gone" }] }],
      npm: [],
    };
    render(<LicenceLists load={async () => broken} loadTexts={loadTexts} />);
    await openList("Rust crates");
    fireEvent.click(
      await screen.findByRole("button", {
        name: "MIT OR Apache-2.0: licence text of serde 1.0.0",
      }),
    );
    const alert = await screen.findByRole("alert");
    expect(alert.getAttribute("data-tone")).toBe("error");
    expect(alert.textContent).toContain("missing");
  });

  it("filters by name or licence and says how many match", async () => {
    render(<LicenceLists load={async () => file} />);
    const box = await screen.findByLabelText("Find a package or licence");
    fireEvent.change(box, { target: { value: "isc" } });
    const rust = screen.getByTestId("about-licences-rust");
    expect(rust.textContent).toContain("(1 of 6)");
    expect(rust.textContent).toContain("ring");
    expect(rust.textContent).not.toContain("serde");
    expect(screen.getByTestId("about-licences-npm").textContent).toContain(
      "No match.",
    );
  });

  it("matches ignore case and surrounding space", () => {
    expect(matches(file.npm[0], "  REACT ")).toBe(true);
    expect(matches(file.npm[0], "apache")).toBe(false);
  });

  it("the committed lists carry a licence and its texts for every package", () => {
    const lists = committed as LicenceFile;
    const store = committedTexts as LicenceTexts;
    expect(lists.rust.length).toBeGreaterThan(100);
    expect(lists.npm.length).toBeGreaterThan(50);
    for (const p of [...lists.rust, ...lists.npm]) {
      expect(p.license, p.name).toBeTruthy();
      expect(p.texts.length, p.name).toBeGreaterThan(0);
      for (const t of p.texts) {
        expect(store.texts[t.id], `${p.name} ${t.file}`).toBeTruthy();
      }
    }
    for (const t of [...store.hylla, ...store.terax]) {
      expect(store.texts[t.id], t.file).toBeTruthy();
    }
    // Every theme credit's licence has a standard text to show.
    for (const c of [TERAX, ...Object.values(THEME_CREDITS)]) {
      expect(store.texts[store.standard[c.license]], c.name).toBeTruthy();
    }
  });

  it("the committed standard texts carry no holder line but the licence's own, keep their how-to-apply whole, and every package shown one lists its authors", () => {
    const lists = committed as LicenceFile;
    const store = committedTexts as LicenceTexts;
    // A how-to-apply section is part of the licence, sample notice and all;
    // only the holder lines above the terms are left out, filled ones too
    // (both of ISC's), since they never name the package's holder.
    const howToApply = [
      "APPENDIX: How to apply the Apache License to your work.",
      "How to Apply These Terms to Your New Libraries",
      "Exhibit A - Source Code Form License Notice",
    ];
    for (const [spdx, id] of Object.entries(store.standard)) {
      for (const line of store.texts[id].split("\n")) {
        if (howToApply.includes(line.trim())) break;
        expect(/^\s*developed by/i.test(line), `${spdx}: ${line}`).toBe(false);
        if (isHolderLine(line)) {
          expect(line.trim(), `${spdx} keeps a holder line`).toBe(
            DOCUMENT_COPYRIGHT[spdx],
          );
        }
      }
    }
    expect(store.texts[store.standard["Apache-2.0"]]).toContain(
      "Copyright [yyyy] [name of copyright owner]",
    );
    for (const p of [...lists.rust, ...lists.npm]) {
      const standard = p.texts.filter((t) => t.standard);
      expect(Array.isArray(p.authors), p.name).toBe(standard.length > 0);
      // A text labelled standard is the standard text of the licence it names.
      for (const t of standard) {
        expect(t.id, `${p.name} ${t.file}`).toBe(store.standard[t.file]);
      }
    }
  });

  it("every <…> a committed standard text shows is a link or a blank the page names", () => {
    const store = committedTexts as LicenceTexts;
    for (const [spdx, id] of Object.entries(store.standard)) {
      const body = store.texts[id];
      const declared = store.placeholders[id] ?? [];
      for (const span of angleSpans(body)) {
        expect(
          declared.includes(span) || LINK.test(span),
          `${spdx}: ${span}`,
        ).toBe(true);
      }
      // The page never names a blank the text does not hold.
      for (const blank of declared) expect(body, spdx).toContain(blank);
    }
    expect(store.placeholders[store.standard.NCSA]).toEqual([NCSA_BLANK]);
  });

  it("the committed lists ship each package's root attribution files, and never say nobody is named beside one", () => {
    const lists = committed as LicenceFile;
    const store = committedTexts as LicenceTexts;
    // r-efi ships no LICENSE; its AUTHORS names its holders and holds its MIT text.
    const refi = lists.rust.filter((p) => p.name === "r-efi");
    expect(refi.length).toBeGreaterThan(0);
    for (const p of refi) {
      const authors = p.texts.find((t) => t.file === "AUTHORS");
      expect(authors?.attribution, p.version).toBe(true);
      expect(store.texts[authors?.id ?? ""]).toContain("Red Hat, Inc.");
      expect(
        p.texts.filter((t) => t.standard).map((t) => t.file),
        p.version,
      ).toEqual(["Apache-2.0", "LGPL-2.1-or-later"]);
    }
    for (const p of [...lists.rust, ...lists.npm]) {
      const view = packageView(p);
      const said = `${view.description} ${view.standardHolder ?? ""}`;
      // A negative claim about the package's files is false wherever it
      // quotes or vendors the same words (cesu8, libsql-ffi, rquickjs-sys).
      expect(said, p.name).not.toMatch(/ships no|no licence file|holds no/i);
      if (p.texts.some((t) => t.attribution)) {
        expect(said, p.name).not.toMatch(/names no authors|declares no/i);
      }
    }
  });

  it("a load failure is an error, not an empty list", async () => {
    render(
      <LicenceLists
        load={async () => {
          throw new Error("chunk missing");
        }}
      />,
    );
    await waitFor(() =>
      expect(screen.getByRole("alert").textContent).toContain("chunk missing"),
    );
  });
});
