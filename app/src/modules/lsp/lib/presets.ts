import type { LspCustomServer } from "@/modules/settings/store";

export type LspPreset = {
  id: string;
  name: string;
  command: string;
  args: string[];
  /** languageResolver id -> LSP languageId */
  languages: Record<string, string>;
  rootMarkers: string[];
  initializationOptions?: unknown;
  env?: Record<string, string>;
  maxMemoryMb?: number;
  /** Absent for user-defined servers. */
  install?: { command: string; docsUrl: string };
};

// Presets cover the languages ingest serves (Go, JavaScript, Python, Rust,
// TypeScript) and some non-programming file kinds. Any other language needs
// a custom server.
export const LSP_PRESETS: LspPreset[] = [
  {
    id: "typescript",
    name: "TypeScript",
    // TypeScript 7 serves LSP itself and ships no tsserver, so
    // typescript-language-server cannot drive it.
    command: "tsc",
    args: ["--lsp", "--stdio"],
    languages: {
      ts: "typescript",
      tsx: "typescriptreact",
      js: "javascript",
      jsx: "javascriptreact",
    },
    rootMarkers: ["tsconfig.json", "jsconfig.json", "package.json"],
    install: {
      command: "npm install -g typescript@7",
      docsUrl: "https://github.com/microsoft/TypeScript",
    },
  },
  {
    id: "rust-analyzer",
    name: "Rust",
    command: "rust-analyzer",
    args: [],
    languages: { rs: "rust" },
    rootMarkers: ["Cargo.toml"],
    // Measured: default profile settles at ~3 GB resident, this one at ~1 GB,
    // trading analysis inside proc macros and cargo-check diagnostics.
    initializationOptions: {
      cachePriming: { enable: false },
      lru: { capacity: 32 },
      checkOnSave: false,
      procMacro: { enable: false },
      cargo: { buildScripts: { enable: false } },
      diagnostics: {
        disabled: ["unresolved-proc-macro", "unresolved-macro-call"],
      },
    },
    env: { CARGO_BUILD_JOBS: "2" },
    maxMemoryMb: 3072,
    install: {
      command: "rustup component add rust-analyzer",
      docsUrl: "https://rust-analyzer.github.io/book/installation.html",
    },
  },
  {
    id: "pyright",
    name: "Python",
    command: "pyright-langserver",
    args: ["--stdio"],
    languages: { py: "python" },
    rootMarkers: ["pyproject.toml", "setup.py", "requirements.txt", "Pipfile"],
    install: {
      command: "npm install -g pyright",
      docsUrl: "https://microsoft.github.io/pyright/#/installation",
    },
  },
  {
    id: "ruff",
    name: "Ruff",
    command: "ruff",
    args: ["server"],
    languages: { py: "python" },
    rootMarkers: [
      "pyproject.toml",
      "ruff.toml",
      ".ruff.toml",
      "setup.py",
      "requirements.txt",
    ],
    install: {
      command: "pip install ruff",
      docsUrl: "https://docs.astral.sh/ruff/editors/",
    },
  },
  {
    id: "gopls",
    name: "Go",
    command: "gopls",
    args: [],
    languages: { go: "go" },
    rootMarkers: ["go.mod", "go.work"],
    install: {
      command: "go install golang.org/x/tools/gopls@latest",
      docsUrl: "https://pkg.go.dev/golang.org/x/tools/gopls#section-readme",
    },
  },
  {
    id: "yaml-ls",
    name: "YAML",
    command: "yaml-language-server",
    args: ["--stdio"],
    languages: { yaml: "yaml", yml: "yaml" },
    rootMarkers: [".git"],
    install: {
      command: "npm install -g yaml-language-server",
      docsUrl: "https://github.com/redhat-developer/yaml-language-server",
    },
  },
  {
    id: "bash-ls",
    name: "Shell",
    command: "bash-language-server",
    args: ["start"],
    languages: { sh: "shellscript", bash: "shellscript", zsh: "shellscript" },
    rootMarkers: [".git"],
    install: {
      command: "npm install -g bash-language-server",
      docsUrl: "https://github.com/bash-lsp/bash-language-server",
    },
  },
  {
    id: "json-ls",
    name: "JSON",
    command: "vscode-json-language-server",
    args: ["--stdio"],
    languages: { json: "json" },
    rootMarkers: [".git"],
    install: {
      command: "npm install -g vscode-langservers-extracted",
      docsUrl: "https://github.com/hrsh7th/vscode-langservers-extracted",
    },
  },
  {
    id: "css-ls",
    name: "CSS",
    command: "vscode-css-language-server",
    args: ["--stdio"],
    languages: { css: "css", scss: "scss", less: "less" },
    rootMarkers: ["package.json", ".git"],
    install: {
      command: "npm install -g vscode-langservers-extracted",
      docsUrl: "https://github.com/hrsh7th/vscode-langservers-extracted",
    },
  },
  {
    id: "html-ls",
    name: "HTML",
    command: "vscode-html-language-server",
    args: ["--stdio"],
    languages: { html: "html" },
    rootMarkers: ["package.json", ".git"],
    install: {
      command: "npm install -g vscode-langservers-extracted",
      docsUrl: "https://github.com/hrsh7th/vscode-langservers-extracted",
    },
  },
];

function fromCustom(server: LspCustomServer): LspPreset {
  return {
    id: server.id,
    name: server.name,
    command: server.command,
    args: server.args,
    languages: server.languages,
    rootMarkers: server.rootMarkers,
  };
}

export function allServers(custom: LspCustomServer[]): LspPreset[] {
  return [...LSP_PRESETS, ...custom.map(fromCustom)];
}

export function serversForLanguage(
  langId: string | null,
  custom: LspCustomServer[],
): LspPreset[] {
  if (!langId) return [];
  return allServers(custom).filter((p) => langId in p.languages);
}

// Several presets can claim a language (pyright and ruff both take `py`).
// The enabled one wins; among untouched candidates the first non-dismissed
// is offered by the statusbar hint. Preset order breaks remaining ties.
export function serverForLanguage(
  langId: string | null,
  custom: LspCustomServer[],
  activation?: Record<string, string | undefined>,
): LspPreset | null {
  const candidates = serversForLanguage(langId, custom);
  if (candidates.length === 0) return null;
  if (activation) {
    const enabled = candidates.find((p) => activation[p.id] === "enabled");
    if (enabled) return enabled;
    const fresh = candidates.find((p) => activation[p.id] !== "dismissed");
    if (fresh) return fresh;
  }
  return candidates[0];
}

export function serverById(
  id: string,
  custom: LspCustomServer[],
): LspPreset | null {
  return allServers(custom).find((p) => p.id === id) ?? null;
}
