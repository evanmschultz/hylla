// Build: node -e "const fs=require('node:fs');const {stripTypeScriptTypes}=require('node:module');fs.writeFileSync('switcher.js',stripTypeScriptTypes(fs.readFileSync('switcher.ts','utf8')))"  (run in this folder; the pages load switcher.js)
/* Shared menu for the five Hylla storage explainers. No dependency.
   Its styles live in a closed shadow root, so they cannot clash with a page.
   While the menu is open, a clear layer covers the page: a press outside the menu lands on it,
   so that press only closes the menu and never reaches the page. */
(function () {
  "use strict";
  type Option = { f: string; n: string; l: string };
  const w = window as Window & { __hyllaSwitcher?: boolean };
  if (w.__hyllaSwitcher) return;
  w.__hyllaSwitcher = true;

  const OPTIONS: Option[] = [
    {
      "f": "option-1-learn",
      "n": "The clear path",
      "l": "The whole graph on one screen; tap a part and walk it one idea at a time, with lessons and progress."
    },
    {
      "f": "option-2-atlas",
      "n": "The atlas",
      "l": "One map of three lands: zoom is meaning, roads are the links, each tap goes one step deeper."
    },
    {
      "f": "option-3-walk",
      "n": "The walk",
      "l": "Stand on one node like a metro station: parent above, children below, links to the sides."
    },
    {
      "f": "option-4-machine",
      "n": "The machine",
      "l": "Storage as a working machine: inputs, files and readers; press play and watch a run."
    },
    {
      "f": "option-5-wild",
      "n": "The surprise",
      "l": "One index card in the hand, tabs as the ways out, and the whole shelf below it."
    }
  ];

  function currentFolder(): string {
    const parts = location.pathname.split("/").filter(Boolean);
    const last = parts[parts.length - 1] || "";
    if (/\.html?$/i.test(last)) parts.pop();
    return parts[parts.length - 1] || "";
  }

  const CSS: string = [
    ":host{all:initial}",
    ".wrap{--bg:rgba(255,255,255,.86);--panel:#fbfaf8;--fg:#1d1d1f;--muted:#6b6b70;--line:rgba(0,0,0,.09);--accent:#3a5bd9;--hover:rgba(58,91,217,.07);--shadow:0 18px 48px rgba(20,20,40,.16),0 2px 6px rgba(20,20,40,.08);",
    "font:15px/1.4 -apple-system,BlinkMacSystemFont,'SF Pro Text','Segoe UI',system-ui,sans-serif;color:var(--fg);-webkit-font-smoothing:antialiased}",
    ".wrap.dark{--bg:rgba(32,32,36,.82);--panel:#1c1c20;--fg:#ececf0;--muted:#9a9aa3;--line:rgba(255,255,255,.1);--accent:#8ea4ff;--hover:rgba(142,164,255,.1);--shadow:0 18px 48px rgba(0,0,0,.5),0 2px 6px rgba(0,0,0,.4)}",
    ".scrim{display:none;position:fixed;inset:0;z-index:2147483645;background:transparent;-webkit-tap-highlight-color:transparent;touch-action:none}",
    ".open .scrim{display:block}",
    "button.btn{position:fixed;top:max(10px,env(safe-area-inset-top));right:max(10px,env(safe-area-inset-right));z-index:2147483646;width:44px;height:44px;border-radius:50%;border:1px solid var(--line);background:var(--bg);-webkit-backdrop-filter:blur(14px);backdrop-filter:blur(14px);box-shadow:0 2px 10px rgba(0,0,0,.08);display:grid;place-items:center;cursor:pointer;padding:0;color:var(--fg);-webkit-tap-highlight-color:transparent;transition:box-shadow .2s ease}",
    "button.btn:focus-visible,a:focus-visible{outline:2px solid var(--accent);outline-offset:3px}",
    "button.btn svg{width:18px;height:18px;display:block}",
    "button.btn line{stroke:currentColor;stroke-width:1.8;stroke-linecap:round;transition:transform .25s ease,opacity .2s ease;transform-origin:center;transform-box:fill-box}",
    ".open button.btn .l1{transform:translateY(5px) rotate(45deg)}",
    ".open button.btn .l2{opacity:0}",
    ".open button.btn .l3{transform:translateY(-5px) rotate(-45deg)}",
    ".panel{position:fixed;top:calc(max(10px,env(safe-area-inset-top)) + 52px);right:max(10px,env(safe-area-inset-right));z-index:2147483647;width:min(340px,calc(100vw - 20px));max-height:calc(100dvh - max(10px,env(safe-area-inset-top)) - 62px - env(safe-area-inset-bottom));overflow:auto;overscroll-behavior:contain;background:var(--panel);border:1px solid var(--line);border-radius:18px;box-shadow:var(--shadow);padding:10px;box-sizing:border-box;opacity:0;transform:translateY(-6px) scale(.98);transform-origin:top right;pointer-events:none;visibility:hidden;transition:opacity .18s ease,transform .22s cubic-bezier(.2,.8,.2,1),visibility 0s linear .22s}",
    ".open .panel{opacity:1;transform:none;pointer-events:auto;visibility:visible;transition:opacity .18s ease,transform .22s cubic-bezier(.2,.8,.2,1),visibility 0s}",
    ".head{font-size:11px;letter-spacing:.08em;text-transform:uppercase;color:var(--muted);padding:6px 12px 8px}",
    "ul{list-style:none;margin:0;padding:0}",
    "a{display:block;min-height:44px;box-sizing:border-box;padding:10px 12px;border-radius:12px;color:var(--fg);text-decoration:none;-webkit-tap-highlight-color:transparent;transition:background .15s ease}",
    "a .n{display:flex;align-items:center;gap:8px;font-weight:600;font-size:15px}",
    "a .l{display:block;color:var(--muted);font-size:13px;margin-top:2px}",
    "a[aria-current=page]{background:var(--hover)}",
    "a[aria-current=page] .n::after{content:'';flex:none;width:6px;height:6px;border-radius:50%;background:var(--accent);margin-left:auto}",
    ".home{border-top:1px solid var(--line);margin-top:6px;padding-top:6px}",
    ".home a{font-size:13px;color:var(--muted);min-height:44px;display:flex;align-items:center}",
    "@media (hover:hover) and (pointer:fine){button.btn:hover{box-shadow:0 4px 16px rgba(0,0,0,.14)}a:hover{background:var(--hover)}}",
    // a phone: every text at least 16px, every target at least 44px
    "@media (max-width:600px),(max-height:500px){.wrap{font-size:16px}.head{font-size:16px;letter-spacing:.04em}a .n,a .l,.home a{font-size:16px}a .l{line-height:1.35}}",
    "@media (prefers-reduced-motion:reduce){*{transition:none!important}}"
  ].join("\n");

  function el<K extends keyof HTMLElementTagNameMap>(tag: K, attrs?: Record<string, string> | null, text?: string | null): HTMLElementTagNameMap[K] {
    const e = document.createElement(tag);
    if (attrs) for (const k in attrs) e.setAttribute(k, attrs[k]);
    if (text != null) e.textContent = text;
    return e;
  }

  function mount(): void {
    if (!document.body) return;
    const host = el("div", { "data-hylla-switcher": "" });
    host.style.cssText = "all:initial;position:fixed;top:0;right:0;width:0;height:0;z-index:2147483647";
    const root: ShadowRoot | HTMLElement = host.attachShadow ? host.attachShadow({ mode: "closed" }) : host;
    const style = el("style", null, CSS);
    const wrap = el("div", { "class": "wrap" });
    const scheme = matchMedia('(prefers-color-scheme: dark)');
    function syncScheme(): void {
      const theme = document.documentElement.dataset.theme;
      const dark = theme === 'dark' || (theme !== 'light' && scheme.matches);
      wrap.classList.toggle('dark', dark);
      host.style.colorScheme = dark ? 'dark' : 'light';
    }
    syncScheme();
    new MutationObserver(syncScheme).observe(document.documentElement, { attributes: true, attributeFilter: ['data-theme'] });
    scheme.addEventListener('change', syncScheme);
    const scrim = el("div", { "class": "scrim", "aria-hidden": "true" });

    const btn = el("button", { "class": "btn", type: "button", "aria-label": "Switch explainer", "aria-expanded": "false", "aria-controls": "hylla-switcher-panel", "aria-haspopup": "true" });
    btn.innerHTML = '<svg viewBox="0 0 18 18" aria-hidden="true" focusable="false"><line class="l1" x1="3" y1="4" x2="15" y2="4"/><line class="l2" x1="3" y1="9" x2="15" y2="9"/><line class="l3" x1="3" y1="14" x2="15" y2="14"/></svg>';

    const panel = el("nav", { "class": "panel", id: "hylla-switcher-panel", "aria-label": "Explainers" });
    panel.appendChild(el("div", { "class": "head", "aria-hidden": "true" }, "Five ways to read it"));
    const ul = el("ul");
    const here = currentFolder();
    const links: HTMLAnchorElement[] = [];
    OPTIONS.forEach(function (o) {
      const li = el("li");
      const a = el("a", { href: "../" + o.f + "/index.html", "data-folder": o.f });
      if (o.f === here) a.setAttribute("aria-current", "page");
      a.appendChild(el("span", { "class": "n" }, o.n));
      a.appendChild(el("span", { "class": "l" }, o.l));
      li.appendChild(a); ul.appendChild(li); links.push(a);
    });
    panel.appendChild(ul);
    const home = el("div", { "class": "home" });
    const homeA = el("a", { href: "../index.html" }, "All five, side by side");
    home.appendChild(homeA);
    panel.appendChild(home);
    panel.appendChild(el('slot', { name: 'appearance' }));

    function syncHash(): void {
      links.forEach(function (a) { a.href = "../" + a.getAttribute("data-folder") + "/index.html" + (location.hash || ""); });
    }
    function isOpen(): boolean { return wrap.classList.contains("open"); }
    function setOpen(open: boolean, focusBtn: boolean): void {
      wrap.classList.toggle("open", open);
      btn.setAttribute("aria-expanded", open ? "true" : "false");
      if (open) { syncHash(); const cur = panel.querySelector<HTMLAnchorElement>("a[aria-current]") || links[0]; if (cur) cur.focus({ preventScroll: true }); }
      else if (focusBtn) btn.focus({ preventScroll: true });
    }

    btn.addEventListener("click", function (e) { e.stopPropagation(); setOpen(!isOpen(), false); });
    panel.addEventListener("click", function (e) { e.stopPropagation(); });
    // the press outside lands on the scrim, not the page; the click after it closes the menu
    scrim.addEventListener("click", function (e) { e.preventDefault(); e.stopPropagation(); setOpen(false, false); });
    scrim.addEventListener("contextmenu", function (e) { e.preventDefault(); setOpen(false, false); });
    links.forEach(function (a) { a.addEventListener("click", syncHash); a.addEventListener("pointerdown", syncHash); });
    // a choice closes the menu, also when it names the page already open
    links.concat([homeA]).forEach(function (a) { a.addEventListener("click", function () { setOpen(false, false); }); });
    document.addEventListener("keydown", function (e) {
      if (e.key === "Escape" && isOpen()) { e.stopPropagation(); setOpen(false, true); }
    }, true);
    window.addEventListener("hashchange", syncHash);

    wrap.appendChild(scrim); wrap.appendChild(btn); wrap.appendChild(panel);
    root.appendChild(style); root.appendChild(wrap);
    document.body.appendChild(host);
  }

  if (document.readyState === "loading") document.addEventListener("DOMContentLoaded", mount);
  else mount();
})();
