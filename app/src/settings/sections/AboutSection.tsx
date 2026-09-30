import { Button } from "@/components/ui/button";
import { listBuiltinThemes } from "@/modules/theme/themes";
import { GithubIcon } from "@hugeicons/core-free-icons";
import { HugeiconsIcon } from "@hugeicons/react";
import { getIdentifier, getName, getVersion } from "@tauri-apps/api/app";
import { openUrl } from "@tauri-apps/plugin-opener";
import { arch, platform } from "@tauri-apps/plugin-os";
import { useEffect, useState } from "react";
import { SectionHeader } from "../components/SectionHeader";
import { CliCommandCard } from "./about/CliCommandCard";
import {
  CAME_WITH_TERAX,
  type Credit,
  OWN_PROJECTS,
  TERAX,
  THEME_CREDITS,
} from "./about/credits";
import { LicenceLists } from "./about/LicenceLists";
import {
  type LicenceView,
  type LoadTexts,
  useLicenceDialog,
} from "./about/LicenceTextDialog";

const REPO_URL = "https://github.com/evanmschultz/hylla";

/** "A, B and C". */
function joinNames(names: string[]): string {
  return names.length < 2
    ? names.join("")
    : `${names.slice(0, -1).join(", ")} and ${names[names.length - 1]}`;
}

const PLATFORM_LABEL: Record<string, string> = {
  macos: "macOS",
  windows: "Windows",
  linux: "Linux",
  ios: "iOS",
  android: "Android",
  freebsd: "FreeBSD",
};

function currentPlatform(): string | null {
  try {
    return platform();
  } catch {
    return null;
  }
}

const LINK_CLASS =
  "rounded-sm underline underline-offset-2 outline-none hover:text-foreground focus-visible:ring-3 focus-visible:ring-ring/30";

type OpenText = (view: LicenceView, from: HTMLElement) => void;

/**
 * A credit's licence: its holder's line over the licence's standard text.
 * Where no licence file gives one, the credit's own note says why and whom we
 * credit, and never calls them the holder: nothing we checked says they are.
 */
function creditView(credit: Credit, texts: "standard" | "terax"): LicenceView {
  const standard = texts === "standard";
  return {
    title: `${credit.name} licence`,
    description: `${credit.name} by ${credit.by}, under ${credit.license}.`,
    copyright: standard ? credit.copyright : undefined,
    holder: standard && !credit.copyright ? credit.noHolder : undefined,
    pick: (t) =>
      texts === "terax"
        ? t.terax
        : [
            {
              file: `Standard ${credit.license} text`,
              id: t.standard[credit.license],
            },
          ],
  };
}

function CreditRow({
  credit,
  openText,
  texts = "standard",
}: {
  credit: Credit;
  openText?: OpenText;
  texts?: "standard" | "terax";
}) {
  return (
    <li className="flex flex-col gap-0.5">
      <span>
        <button
          type="button"
          onClick={() => void openUrl(credit.url)}
          className={`font-medium ${LINK_CLASS}`}
          data-testid="credit-name"
        >
          {credit.name}
        </button>{" "}
        <span className="text-muted-foreground">
          by {credit.by} ·{" "}
          {openText ? (
            <button
              type="button"
              onClick={(e) =>
                openText(creditView(credit, texts), e.currentTarget)
              }
              aria-label={`${credit.license}: licence of ${credit.name}`}
              className={LINK_CLASS}
            >
              {credit.license}
            </button>
          ) : (
            credit.license
          )}
        </span>
      </span>
      {credit.what ? (
        <span className="text-muted-foreground">{credit.what}</span>
      ) : null}
    </li>
  );
}

function Credits({ openText }: { openText: OpenText }) {
  const themes = listBuiltinThemes().flatMap((t) => {
    const credit = THEME_CREDITS[t.id];
    return credit ? [credit] : [];
  });
  const withTerax = listBuiltinThemes()
    .filter((t) => (CAME_WITH_TERAX as readonly string[]).includes(t.id))
    .map((t) => t.name);
  return (
    <section
      aria-labelledby="about-credits-heading"
      className="flex flex-col gap-3 break-words"
      data-testid="about-credits"
    >
      <h2 id="about-credits-heading" className="text-sm font-semibold">
        Credits
      </h2>
      <p className="text-[0.8125rem] text-muted-foreground">
        Hylla is built on other people's work. Thank you.
      </p>
      <ul className="flex flex-col gap-2.5 text-[0.8125rem]">
        <CreditRow credit={TERAX} openText={openText} texts="terax" />
      </ul>
      <h3 className="text-[0.8125rem] font-semibold">Themes</h3>
      <ul className="flex flex-col gap-1.5 text-[0.8125rem]">
        {themes.map((c) => (
          <CreditRow key={c.name} credit={c} openText={openText} />
        ))}
      </ul>
      {withTerax.length > 0 ? (
        <p className="text-[0.8125rem] text-muted-foreground">
          The {joinNames(withTerax)} themes came with Terax. We could not trace
          where they came from before that.
        </p>
      ) : null}
      <h3 className="text-[0.8125rem] font-semibold">Our own projects</h3>
      <ul className="flex flex-col gap-2.5 text-[0.8125rem]">
        {OWN_PROJECTS.map((c) => (
          <CreditRow key={c.name} credit={c} />
        ))}
      </ul>
    </section>
  );
}

const HYLLA_LICENCE: LicenceView = {
  title: "Hylla licence",
  description:
    "Hylla is under Apache 2.0. Its NOTICE names the work it includes.",
  pick: (t) => t.hylla,
};

export function AboutSection({ loadTexts }: { loadTexts?: LoadTexts } = {}) {
  const { open, dialog } = useLicenceDialog(loadTexts);
  const [version, setVersion] = useState("");
  const [name, setName] = useState("Hylla");
  const [identifier, setIdentifier] = useState("");
  const [os] = useState(currentPlatform);
  const [build, setBuild] = useState("");
  useEffect(() => {
    void getVersion().then(setVersion);
    void getName().then(setName);
    void getIdentifier().then(setIdentifier);
    try {
      const p = platform();
      const a = arch();
      const platformLabel = PLATFORM_LABEL[p] ?? p;
      setBuild(`${platformLabel} · ${a}`);
    } catch {
      setBuild("");
    }
  }, []);

  return (
    <div className="flex flex-col gap-8">
      <div className="flex flex-col gap-6">
        <SectionHeader
          title="About & licences"
          description="Version, credits and the open-source software Hylla uses."
        />

        {/* The words move below the logo once a word would not fit beside it. */}
        <div className="flex flex-wrap items-center gap-4 rounded-xl border border-border/60 bg-card/60 p-5">
          <img src="/logo.png" alt="" className="size-12" draggable={false} />
          <div className="flex min-w-0 flex-[1_1_8rem] flex-col break-words">
            <span className="text-[0.9375rem] font-semibold tracking-tight">
              {name}
            </span>
            <span className="text-[0.75rem] text-muted-foreground">
              Local-first knowledge-graph workbench
            </span>
            <span className="mt-1 font-mono text-[0.75rem] text-muted-foreground">
              v{version || "—"}
            </span>
          </div>
        </div>

        {/* minmax(0, 1fr): a long value wraps in its column instead of
            widening the grid past the page. */}
        <dl className="grid grid-cols-[110px_minmax(0,1fr)] gap-y-2.5 text-[0.8125rem] break-words">
          <dt className="text-muted-foreground">Build</dt>
          <dd className="font-mono text-[0.75rem]">
            {build ? `${build} · v${version}` : `v${version}`}
          </dd>

          <dt className="text-muted-foreground">Bundle ID</dt>
          <dd className="font-mono text-[0.75rem]">{identifier || "—"}</dd>

          <dt className="text-muted-foreground">Licence</dt>
          <dd>
            <button
              type="button"
              onClick={(e) => open(HYLLA_LICENCE, e.currentTarget)}
              aria-label="Apache 2.0: Hylla's licence and notice"
              className={LINK_CLASS}
            >
              Apache 2.0
            </button>
          </dd>

          <dt className="text-muted-foreground">Source code</dt>
          <dd>
            <button
              type="button"
              onClick={() => void openUrl(REPO_URL)}
              // Breaks anywhere: the name has no space to wrap at, and the
              // column is what is left of a zoomed phone's width.
              className="inline-flex max-w-full items-center gap-1.5 rounded-md text-left [overflow-wrap:anywhere] underline-offset-2 outline-none hover:text-foreground hover:underline focus-visible:ring-3 focus-visible:ring-ring/30"
            >
              <HugeiconsIcon
                icon={GithubIcon}
                size={12}
                strokeWidth={1.75}
                className="shrink-0"
              />
              evanmschultz/hylla
            </button>
          </dd>
        </dl>

        <div className="flex flex-wrap gap-2">
          <Button
            variant="outline"
            size="sm"
            onClick={() => void openUrl(REPO_URL)}
            className="gap-1.5"
          >
            <HugeiconsIcon icon={GithubIcon} size={12} strokeWidth={1.75} />
            View on GitHub
          </Button>
          <Button
            variant="ghost"
            size="sm"
            onClick={() => void openUrl(`${REPO_URL}/issues/new`)}
          >
            Report an issue
          </Button>
        </div>
      </div>

      {/* The command links the desktop binary; the phone has no terminal PATH. */}
      {os === "macos" ? <CliCommandCard /> : null}

      <Credits openText={open} />

      <LicenceLists loadTexts={loadTexts} />
      {dialog}
    </div>
  );
}
