// Builds the static VC-14 design mocks into docs/design/mocks/*.html.
// Run from the repo root: `node docs/design/tools/build-mocks.mjs` (then `shoot-mocks.sh` for PNGs).
// Tokens are read from src/styles/theme.css so the mocks and the app share one source of truth.
// Every mock is self-contained: CSS, the Archivo font (base64) and Lucide icons (inline SVG) are inlined.
// All track, pack and file names below are synthetic demonstration data.

import { readFileSync, writeFileSync, mkdirSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import * as Lucide from "lucide-react";

const here = dirname(fileURLToPath(import.meta.url));
const root = join(here, "..", "..", "..");
const outDir = join(here, "..", "mocks");
mkdirSync(outDir, { recursive: true });

// ---------- tokens + font ----------
const theme = readFileSync(join(root, "src/styles/theme.css"), "utf8");
const themeBlock = theme.match(/@theme\s*{([\s\S]*?)\n}/)?.[1] ?? "";
const tokenLines = themeBlock
  .split("\n")
  .map((l) => l.replace(/\/\*.*?\*\//g, "").trim())
  .filter((l) => l.startsWith("--") && !l.includes("initial"))
  .join("\n  ");
const font = readFileSync(join(root, "src/styles/fonts/archivo-latin-wdth-wght.woff2")).toString("base64");

// ---------- helpers ----------
const esc = (s) => String(s).replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;");
const icon = (name, size = 16, extra = {}) => {
  const C = Lucide[name];
  if (!C) throw new Error(`missing icon ${name}`);
  return renderToStaticMarkup(createElement(C, { size, strokeWidth: 1.75, "aria-hidden": true, ...extra }));
};
const cap = (t, cls = "") => `<span class="cap ${cls}">${esc(t)}</span>`;

const CSS = `
@font-face{font-family:"Archivo";font-weight:100 900;font-stretch:62% 125%;font-display:block;
  src:url(data:font/woff2;base64,${font}) format("woff2")}
:root{
  ${tokenLines}
  color-scheme:dark;
}
*{box-sizing:border-box}
html,body{margin:0;height:100%;overflow:hidden}
body{background:var(--color-oxide-950);color:var(--color-bone-100);font-family:var(--font-sans);
  font-size:13px;line-height:20px;font-synthesis:none;-webkit-font-smoothing:antialiased;caret-color:var(--color-bone-100)}
::selection{background:oklch(0.94 0.014 85 / .22)}
button{font:inherit;color:inherit;background:none;border:0;padding:0;cursor:pointer}
input{font:inherit;color:inherit}
svg{flex:none;display:block}
.num{font-variant-numeric:tabular-nums}
.cap{font-size:11px;line-height:16px;font-stretch:75%;font-weight:600;letter-spacing:.06em;text-transform:uppercase;color:var(--color-bone-500)}
.muted{color:var(--color-bone-500)} .soft{color:var(--color-bone-300)}
.ok{color:var(--color-leader-green)} .bad{color:var(--color-leader-red)} .busy{color:var(--color-leader-amber)} .mark{color:var(--color-mark)}
.ellip{overflow:hidden;text-overflow:ellipsis;white-space:nowrap;min-width:0}
.row{display:flex;align-items:center;gap:8px}
.grow{flex:1;min-width:0}

/* wordmark */
.wordmark{display:flex;align-items:center;gap:8px;font-stretch:62%;font-weight:800;font-size:18px;letter-spacing:var(--tracking-mark);text-transform:uppercase}
.wordmark .reel{width:20px;height:20px}

/* buttons */
.btn{display:inline-flex;align-items:center;gap:6px;height:28px;padding:0 10px;border:1px solid var(--color-bone-700);
  border-radius:var(--radius-sm);font-size:13px;font-weight:500;color:var(--color-bone-100);white-space:nowrap}
.btn:hover,.btn.is-hover{border-color:var(--color-bone-300);background:var(--color-oxide-850)}
.btn.primary{background:var(--color-bone-100);border-color:var(--color-bone-100);color:var(--color-oxide-950)}
.btn.lg{height:36px;padding:0 16px;font-size:13px}
.btn.ghost{border-color:transparent;color:var(--color-bone-300)}
.btn.ghost:hover{background:var(--color-oxide-850);color:var(--color-bone-100)}
.btn.danger{border-color:oklch(0.68 0.17 28 / .6);color:var(--color-leader-red)}
.btn[disabled]{color:var(--color-bone-700);border-color:var(--color-rule-strong);cursor:not-allowed}
.btn.ghost[disabled]{border-color:transparent}
.icon-btn{display:inline-grid;place-items:center;width:28px;height:28px;border-radius:var(--radius-sm);color:var(--color-bone-300)}
.icon-btn:hover,.icon-btn.is-hover{background:var(--color-oxide-850);color:var(--color-bone-100)}
.focus-ring{outline:2px solid var(--color-bone-100);outline-offset:2px}

/* switch */
.switch{display:inline-flex;align-items:center;gap:8px;font-size:12px;color:var(--color-bone-300)}
.switch i{position:relative;width:28px;height:16px;border-radius:999px;background:var(--color-oxide-800);border:1px solid var(--color-bone-700)}
.switch i::after{content:"";position:absolute;top:2px;left:2px;width:10px;height:10px;border-radius:999px;background:var(--color-bone-500);transition:transform var(--duration-quick) var(--ease-out-expo)}
.switch.on i{background:var(--color-bone-100);border-color:var(--color-bone-100)}
.switch.on i::after{transform:translateX(12px);background:var(--color-oxide-950)}

/* label badge: printed field (condensed caps) + written entry */
.label{display:inline-flex;align-items:center;gap:5px;height:20px;padding:0 6px;border:1px solid var(--color-rule-strong);
  border-radius:var(--radius-xs);font-size:12px;line-height:16px;color:var(--color-bone-300);max-width:100%;min-width:0}
.label .pack{font-size:11px;font-stretch:75%;font-weight:600;letter-spacing:.05em;text-transform:uppercase;color:var(--color-bone-500);white-space:nowrap}
.label .sep{color:var(--color-bone-700)}
.label svg{color:var(--color-bone-500)}

/* ---------- app shell ---------- */
.app{display:grid;grid-template-columns:var(--spacing-shelf) minmax(0,1fr);grid-template-rows:minmax(0,1fr) var(--spacing-player);height:100vh}
.shelf{background:var(--color-oxide-900);border-right:1px solid var(--color-rule);display:flex;flex-direction:column;min-height:0;overflow:hidden}
.shelf-mid{flex:1;min-height:0;overflow:hidden}
.shelf-head,.shelf-foot{flex:none}
.shelf-head{height:56px;display:flex;align-items:center;padding:0 16px;border-bottom:1px solid var(--color-rule)}
.nav{padding:8px}
.nav a{display:flex;align-items:center;gap:10px;height:32px;padding:0 8px;border-radius:var(--radius-sm);color:var(--color-bone-300);text-decoration:none;font-weight:500}
.nav a.on{background:var(--color-oxide-800);color:var(--color-bone-100)}
.nav a .count{margin-left:auto;color:var(--color-bone-500);font-weight:400}
.nav a .count.bad{color:var(--color-leader-red);font-weight:600}
.sec-head{display:flex;align-items:center;justify-content:space-between;padding:12px 16px 4px}
.roots{padding:0 8px}
.root{padding:8px;border-radius:var(--radius-sm);display:grid;gap:2px}
.root:hover,.root.is-hover{background:var(--color-oxide-850)}
.root .l1{display:flex;align-items:center;gap:8px;font-weight:500}
.root .ra{margin-left:auto;display:flex;gap:2px;margin-block:-4px}
.root .l1 .count{margin-left:auto;color:var(--color-bone-500);font-weight:400}
.root .l2{display:flex;align-items:center;gap:6px;font-size:12px;line-height:16px;color:var(--color-bone-500);min-width:0}
.root.offline .l1{color:var(--color-bone-500)}
.tag-off{display:inline-flex;align-items:center;gap:4px;height:16px;padding:0 5px;border:1px solid var(--color-rule-strong);border-radius:var(--radius-xs)}
.bar{height:2px;background:var(--color-rule);border-radius:1px;overflow:hidden}
.bar b{display:block;height:100%;background:var(--color-leader-amber)}
.bar.thick{height:4px;border-radius:2px}
.ico{position:relative;display:inline-grid}
.ico .dot{display:none;position:absolute;right:-8px;top:-7px;min-width:16px;height:15px;padding:0 3px;border-radius:999px;background:var(--color-oxide-800);border:1px solid var(--color-rule-strong);font-size:10px;line-height:13px;text-align:center;font-weight:600;font-variant-numeric:tabular-nums;color:var(--color-bone-300)}
.ico .dot.bad{color:var(--color-leader-red)}
.ico .spin{display:none;position:absolute;right:-6px;bottom:-5px;color:var(--color-leader-amber);background:var(--color-oxide-900);border-radius:999px}
.bar.ok b{background:var(--color-leader-green)}
.shelf-foot{margin-top:auto;border-top:1px solid var(--color-rule);padding:8px}
.shelf-foot .device{display:flex;align-items:center;gap:8px;padding:6px 8px;font-size:12px;color:var(--color-bone-500)}

.work{display:flex;flex-direction:column;min-width:0;min-height:0;position:relative}
.search-head{padding:12px 20px 0;border-bottom:1px solid var(--color-rule)}
.search{display:flex;align-items:center;gap:10px;height:40px;padding:0 8px 0 12px;background:var(--color-oxide-850);
  border:1px solid var(--color-bone-700);border-radius:var(--radius-sm)}
.search.focus{border-color:var(--color-bone-300)}
.search .q{flex:1;font-size:15px;font-weight:500;color:var(--color-bone-100)}
.search .q .caret{display:inline-block;width:1px;height:18px;background:var(--color-bone-100);vertical-align:-3px;margin-left:1px}
.kbd{font-size:11px;font-stretch:75%;font-weight:600;letter-spacing:.04em;padding:0 5px;height:18px;line-height:16px;border:1px solid var(--color-rule-strong);border-radius:var(--radius-xs);color:var(--color-bone-500)}
.chips{display:flex;align-items:center;gap:6px;height:44px;overflow:hidden}
.chip{display:inline-flex;align-items:center;height:26px;padding:0 10px;border:1px solid var(--color-rule-strong);border-radius:var(--radius-xs);
  font-size:12px;color:var(--color-bone-300);white-space:nowrap}
.chip:hover{border-color:var(--color-bone-500);color:var(--color-bone-100)}
.chip.on{background:var(--color-bone-100);border-color:var(--color-bone-100);color:var(--color-oxide-950);font-weight:500}
.toolbar{display:flex;align-items:center;gap:8px;height:44px;padding:0 20px;border-bottom:1px solid var(--color-rule)}
.seg{display:inline-flex;height:28px;border:1px solid var(--color-bone-700);border-radius:var(--radius-sm);padding:2px;gap:2px}
.seg button{padding:0 10px;border-radius:2px;font-size:12px;font-weight:500;color:var(--color-bone-500)}
.seg button.on{background:var(--color-oxide-800);color:var(--color-bone-100);box-shadow:inset 0 0 0 1px var(--color-rule-strong)}
.filter{display:inline-flex;align-items:center;gap:6px;height:28px;padding:0 8px 0 10px;border:1px solid var(--color-rule-strong);border-radius:var(--radius-sm);font-size:12px;color:var(--color-bone-300)}
.filter b{font-weight:500;color:var(--color-bone-100)}
.vrule{width:1px;height:20px;background:var(--color-rule)}
.summary{font-size:12px;color:var(--color-bone-500)}
.summary b{color:var(--color-bone-100);font-weight:500}

/* results: fixed column grid; state restyles a row, never moves it */
.results{flex:1;min-height:0;overflow:hidden;position:relative}
.grid{display:grid;grid-template-columns:40px 36px minmax(0,1fr) 64px 52px 52px 84px 104px;align-items:center;column-gap:8px;padding:0 20px 0 12px}
.thead{height:32px;border-bottom:1px solid var(--color-rule-strong);position:sticky;top:0;background:var(--color-oxide-950)}
.thead .r{text-align:right}
.tr{height:var(--spacing-row);border-bottom:1px solid var(--color-rule);position:relative}
.tr:hover,.tr.is-hover{background:var(--color-oxide-900)}
.tr.playing{background:var(--color-oxide-850)}
.tr.open{background:var(--color-oxide-900);border-bottom-color:transparent}
.tr .rank{text-align:right;color:var(--color-bone-500);font-variant-numeric:tabular-nums}
.tr.playing .rank{color:var(--color-mark)}
.play{display:grid;place-items:center;width:28px;height:28px;border-radius:var(--radius-sm);color:var(--color-bone-300)}
.tr:hover .play,.tr.is-hover .play{background:var(--color-oxide-800);color:var(--color-bone-100)}
.tr.playing .play{color:var(--color-mark)}
.name{display:grid;gap:2px;min-width:0}
.name .t{font-weight:500;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.name .m{display:flex;align-items:center;gap:8px;min-width:0;font-size:12px;line-height:16px;color:var(--color-bone-500)}
.tr .kind{color:var(--color-bone-300)}
.tr .dur,.tr .best{text-align:right;font-variant-numeric:tabular-nums;color:var(--color-bone-300)}
.tr .best{color:var(--color-bone-500)}
.pill{position:relative;display:grid;place-items:center;width:64px;height:20px;border-radius:999px;background:var(--color-oxide-850);
  border:1px solid var(--color-rule-strong);overflow:hidden;font-size:12px;font-weight:600;font-variant-numeric:tabular-nums;justify-self:end}
.pill b{position:absolute;inset:0 auto 0 0;background:oklch(0.94 0.014 85 / .17)}
.pill span{position:relative}
.tr.playing .pill{border-color:var(--color-bone-500)}
.ver{justify-self:end;display:inline-flex;align-items:center;gap:4px;height:24px;padding:0 6px;border-radius:var(--radius-sm);font-size:12px;color:var(--color-bone-300);white-space:nowrap}
.ver:hover,.tr.open .ver{background:var(--color-oxide-800);color:var(--color-bone-100)}
.name{position:relative}
.acts{position:absolute;right:0;top:50%;transform:translateY(-50%);display:flex;gap:2px;padding-left:12px;background:var(--color-oxide-900)}
.sub{height:var(--spacing-subrow);background:var(--color-oxide-900);position:relative}
.sub.last{border-bottom:1px solid var(--color-rule)}
.sub .t{font-size:13px;color:var(--color-bone-300);display:flex;align-items:center;gap:8px;min-width:0}
.sub .play{width:24px;height:24px;justify-self:end}
.sub .drag{justify-self:end;display:inline-flex;align-items:center;gap:6px;color:var(--color-bone-500);font-size:12px}
.sub::before{content:"";position:absolute;left:66px;top:0;bottom:0;width:1px;background:var(--color-rule-strong)}
.tr.offline .name .t,.tr.offline .kind,.tr.offline .dur{color:var(--color-bone-500)}
.tr.offline .pill{color:var(--color-bone-500);border-color:var(--color-rule)}
.tr.offline .pill b{background:oklch(0.94 0.014 85 / .07)}
.tr.offline .play{color:var(--color-bone-500)}
.tip{position:absolute;z-index:5;padding:8px 10px;background:var(--color-oxide-800);border:1px solid var(--color-rule-strong);border-radius:var(--radius-md);
  box-shadow:var(--shadow-float);font-size:12px;line-height:16px;color:var(--color-bone-300);white-space:nowrap}
.tip b{color:var(--color-bone-100);font-weight:600}
.toast{position:absolute;z-index:6;right:20px;bottom:16px;display:flex;align-items:center;gap:10px;padding:10px 12px 10px 14px;background:var(--color-oxide-800);
  border:1px solid var(--color-rule-strong);border-radius:var(--radius-md);box-shadow:var(--shadow-float)}
.toast .x{color:var(--color-bone-500)}

/* ---------- player + splice strip (signature) ---------- */
.player{grid-column:1/-1;display:grid;grid-template-columns:300px minmax(0,1fr) 312px;align-items:center;column-gap:24px;padding:0 20px;
  background:var(--color-oxide-900);border-top:1px solid var(--color-rule)}
.np{display:flex;align-items:center;gap:10px;min-width:0}
.np .meta{display:grid;gap:3px;min-width:0}
.np .t{font-weight:600;font-size:13px}
.transport{display:grid;grid-template-columns:auto minmax(0,1fr);align-items:center;gap:16px}
.tbtns{display:flex;align-items:center;gap:6px}
.bigplay{display:grid;place-items:center;width:36px;height:36px;border-radius:999px;background:var(--color-bone-100);color:var(--color-oxide-950)}
.strip-wrap{display:grid;grid-template-columns:auto minmax(0,1fr) auto;align-items:center;gap:10px}
.strip{position:relative;display:flex;align-items:flex-end;gap:1px;height:34px;padding:7px 0 5px}
.strip .w{flex:1;height:calc(5px + 17px * var(--s));border-radius:1px;background:oklch(0.94 0.014 85 / calc(.16 + .34 * var(--s)))}
.strip .w.played{background:oklch(0.94 0.014 85 / calc(.34 + .5 * var(--s)))}
.strip .w{position:relative}
.strip .w.best::after{content:"";position:absolute;left:0;right:0;bottom:-4px;height:2px;border-radius:1px;background:var(--color-mark)}
.strip .tick{position:absolute;top:0;width:0;height:0;border-left:5px solid transparent;border-right:5px solid transparent;border-top:6px solid var(--color-mark);transform:translateX(-5px)}
.strip .head{position:absolute;top:4px;bottom:0;width:2px;background:var(--color-mark);border-radius:1px;transform:translateX(-1px)}
.time{font-size:12px;color:var(--color-bone-300);font-variant-numeric:tabular-nums}
.tools{display:flex;align-items:center;justify-content:flex-end;gap:4px}
.vol{display:flex;align-items:center;gap:6px;margin-right:6px;color:var(--color-bone-300)}
.vol .track{width:72px;height:4px;border-radius:2px;background:var(--color-rule-strong);position:relative}
.vol .track b{position:absolute;inset:0 30% 0 0;background:var(--color-bone-300);border-radius:2px}
.vol .track i{position:absolute;left:70%;top:-4px;width:12px;height:12px;border-radius:999px;background:var(--color-bone-100);transform:translateX(-6px)}
.dragout{display:inline-flex;align-items:center;gap:6px;height:30px;padding:0 10px 0 6px;border:1px dashed var(--color-bone-500);border-radius:var(--radius-sm);
  font-size:12px;font-weight:500;color:var(--color-bone-100);cursor:grab;white-space:nowrap}
.prep{display:flex;align-items:center;gap:10px;font-size:12px;color:var(--color-bone-300)}

/* ---------- panels ---------- */
.banner{display:flex;align-items:center;gap:10px;min-height:40px;padding:0 20px;border-bottom:1px solid var(--color-rule);font-size:12px;color:var(--color-bone-300);background:var(--color-oxide-900)}
.banner.warn svg{color:var(--color-leader-amber)}
.banner.alert svg{color:var(--color-leader-red)}
.chip[disabled]{color:var(--color-bone-700);border-color:var(--color-rule);cursor:not-allowed}
.drawer{position:absolute;z-index:7;top:0;right:0;bottom:0;width:540px;background:var(--color-oxide-900);border-left:1px solid var(--color-rule-strong);
  box-shadow:var(--shadow-float);display:flex;flex-direction:column}
.drawer-head{flex:none;display:flex;align-items:center;gap:10px;height:56px;padding:0 12px 0 20px;border-bottom:1px solid var(--color-rule)}
.drawer h2,.page h1,.setup h1{margin:0;font-weight:600}
.drawer h2{font-size:15px;line-height:20px}
.err{display:grid;grid-template-columns:20px minmax(0,1fr) auto;gap:4px 10px;padding:12px 20px;border-bottom:1px solid var(--color-rule)}
.err .why{font-weight:500;color:var(--color-bone-100)}
.err .path{font-size:12px;line-height:16px;color:var(--color-bone-500);display:flex;flex-wrap:wrap;gap:0 4px;word-break:break-all}
.err .path .z{color:var(--color-bone-300)}
.err .path .sep{color:var(--color-bone-700)}
.err .acts2{display:flex;gap:2px;grid-row:1/3;grid-column:3;align-self:start}
.drawer-list{flex:1;min-height:0;overflow:hidden}
.drawer-foot{flex:none;margin-top:auto;display:flex;align-items:center;gap:8px;padding:12px 20px;border-top:1px solid var(--color-rule)}

/* scan block */
.scan{margin:8px 0 0;padding:12px 16px;border-top:1px solid var(--color-rule);border-bottom:1px solid var(--color-rule);display:grid;gap:8px}
.scan .kv{display:grid;grid-template-columns:auto 1fr;gap:2px 10px;font-size:12px;line-height:16px}
.scan .kv dt{color:var(--color-bone-500)} .scan .kv dd{margin:0;color:var(--color-bone-300);text-align:right;font-variant-numeric:tabular-nums}
.scan .kv dd.bad{color:var(--color-leader-red)}
.scan .file{display:grid;font-size:12px;line-height:16px;color:var(--color-bone-500)}

/* ---------- settings page ---------- */
.page{flex:1;min-height:0;overflow:hidden;padding:0 0 0 0;display:flex;flex-direction:column}
.page-head{flex:none;height:56px;display:flex;align-items:center;padding:0 32px;border-bottom:1px solid var(--color-rule)}
.page h1{font-size:18px;line-height:24px}
.page-body{display:flex;gap:40px;padding:8px 32px 32px;min-height:0;overflow:hidden}
.toc{width:140px;padding-top:24px;display:grid;gap:2px;align-content:start;flex:none}
.toc a{font-size:12px;color:var(--color-bone-500);text-decoration:none;height:26px;display:flex;align-items:center;padding:0 8px;border-radius:var(--radius-xs)}
.toc a.on{color:var(--color-bone-100);background:var(--color-oxide-850)}
.form{flex:1;max-width:760px;min-width:0}
.fsec{display:grid;grid-template-columns:180px minmax(0,1fr);gap:16px 24px;padding:20px 0;border-bottom:1px solid var(--color-rule)}
.fsec>.cap{padding-top:6px}
.field{display:grid;gap:6px}
.field .lbl{font-weight:500}
.field .help{font-size:12px;line-height:16px;color:var(--color-bone-500);max-width:62ch}
.select{display:inline-flex;align-items:center;justify-content:space-between;gap:12px;height:32px;min-width:260px;padding:0 8px 0 10px;background:var(--color-oxide-850);border:1px solid var(--color-bone-700);border-radius:var(--radius-sm)}
.textin{display:flex;align-items:center;gap:8px;height:32px;padding:0 10px;background:var(--color-oxide-850);border:1px solid var(--color-bone-700);border-radius:var(--radius-sm);min-width:0}
.textin.focus{border-color:var(--color-bone-300);box-shadow:0 0 0 1px var(--color-bone-300)}
.code{font-size:12px;padding:6px 10px;background:var(--color-oxide-900);border:1px solid var(--color-rule);border-radius:var(--radius-xs);color:var(--color-bone-300)}
.code em{font-style:normal;color:var(--color-bone-100);font-weight:600}
.state{display:inline-flex;align-items:center;gap:6px;font-size:12px;font-weight:500;white-space:nowrap}

/* ---------- model table (setup + settings) ---------- */
.models{border-top:1px solid var(--color-rule-strong)}
.mrow{display:grid;grid-template-columns:minmax(0,1fr) 92px 252px;align-items:center;column-gap:16px;min-height:56px;padding:8px 0;border-bottom:1px solid var(--color-rule)}
.mrow .nm{display:grid;gap:2px;min-width:0}
.mrow .nm b{font-weight:500}
.mrow .nm span{font-size:12px;line-height:16px;color:var(--color-bone-500)}
.mrow .sz{text-align:right;font-variant-numeric:tabular-nums;color:var(--color-bone-300)}
.mrow .st{display:grid;gap:6px;justify-items:end}
.mrow .st .bar{width:100%}
.mhead{display:grid;grid-template-columns:minmax(0,1fr) 92px 252px;column-gap:16px;height:28px;align-items:center}
.mhead .r{text-align:right}
.form .mrow,.form .mhead{grid-template-columns:minmax(0,1fr) 92px 140px}
.ask{grid-column:1/-1;margin:8px 0 4px 8px;padding:4px 0 4px 16px;border-left:1px solid var(--color-bone-500);display:grid;gap:12px}

/* ---------- setup ---------- */
.setup{height:100vh;display:grid;grid-template-rows:56px minmax(0,1fr) 48px}
.setup-top{display:flex;align-items:center;padding:0 24px;border-bottom:1px solid var(--color-rule)}
.setup-main{display:grid;justify-content:center;align-content:start;padding:56px 24px 0;overflow:hidden}
.setup-col{width:720px;display:grid;gap:24px}
.setup h1{font-size:24px;line-height:30px}
.setup .lede{margin:8px 0 0;color:var(--color-bone-300);max-width:62ch}
.setup-foot{display:flex;align-items:center;gap:8px;padding:0 24px;border-top:1px solid var(--color-rule);font-size:12px;color:var(--color-bone-500)}
.actions{display:flex;align-items:center;gap:8px}
.overall{display:grid;gap:8px;padding:0 0 4px}

/* ---------- narrow window (< 1024 px): shelf collapses to a rail ---------- */
@media (max-width:1023px){
  .app{grid-template-columns:var(--spacing-rail) minmax(0,1fr)}
  .shelf .hide-rail{display:none}
  .shelf-head{padding:0;justify-content:center}
  .wordmark .txt{display:none}
  .nav a{justify-content:center;padding:0}
  .roots .root{justify-items:center}
  .grid{grid-template-columns:36px minmax(0,1fr) 44px 76px 92px;padding:0 12px 0 8px}
  .sub::before{left:26px}
  .grid .rank,.grid .kind,.grid .best,.thead .c-rank,.thead .c-kind,.thead .c-best{display:none}
  .player{grid-template-columns:200px minmax(0,1fr) auto;column-gap:16px;padding:0 12px}
  .tools .lbl,.vol .track{display:none}
  .vol{margin-right:0}
  .ico .dot,.ico .spin{display:block}
  .np .label .pack{max-width:96px;overflow:hidden;text-overflow:ellipsis}
  .np .label>.ellip:last-child{flex:none;overflow:visible}
  .chips .chip:nth-child(n+4){display:none}
  .toolbar .filter.f2,.toolbar .filter.f3{display:none}
}
`;

const page = (title, body) => `<!doctype html>
<html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<title>${esc(title)} — VibeCheck mock</title><style>${CSS}</style></head>
<body>${body}</body></html>`;

// authored mark: a tape reel, icon-scale
const reel = `<svg class="reel" viewBox="0 0 20 20" aria-hidden="true"><circle cx="10" cy="10" r="8.5" fill="none" stroke="currentColor" stroke-width="1.5"/>
<circle cx="10" cy="10" r="2" fill="currentColor"/><path d="M10 3.6v2.6M15.5 13.2l-2.25-1.3M4.5 13.2l2.25-1.3" stroke="currentColor" stroke-width="2.6" stroke-linecap="round"/></svg>`;
const wordmark = `<div class="wordmark">${reel}<span class="txt">VibeCheck</span></div>`;

// ---------- shared data (synthetic) ----------
const PRESETS = ["Summery upbeat acoustic", "Rainy day in a graveyard", "Tense sci-fi synth pulse", "Cozy lo-fi coffee shop", "Epic orchestral boss battle"];

const ROWS = [
  { name: "Graveyard Mist Main", pack: "Gothic Horror Vol. 1", song: "Graveyard Mist", zip: true, kind: "Music", dur: "3:24", best: "1:40", m: 100, cos: 0.412, more: "+4 versions", playing: true },
  { name: "Rain on Tombstones Main", pack: "Gothic Horror Vol. 1", song: "Rain on Tombstones", zip: true, kind: "Music", dur: "2:58", best: "0:50", m: 94, cos: 0.405, more: "+4 versions", open: true,
    subs: [["Intensity 1", "2:58"], ["Intensity 2", "2:58"], ["Cut 60", "1:00"], ["Cut 30", "0:30"]] },
  { name: "Thunder Crack", pack: "Storm & Weather SFX", song: "Thunder", kind: "SFX", dur: "0:07", best: "0:00", m: 88, cos: 0.398, more: "5 takes", tags: "Best take C" },
  { name: "Lament for the Lost Main", pack: "Cinematic Sorrow Vol. 2", song: "Lament for the Lost", zip: true, kind: "Music", dur: "4:12", best: "2:10", m: 85, cos: 0.394, more: "+4 versions", hover: true, tags: "72 BPM" },
  { name: "Heavy Rain on Stone", pack: "Storm & Weather SFX", song: "Rain", kind: "SFX", dur: "1:00", best: "0:20", m: 81, cos: 0.389, more: "3 takes" },
  { name: "Crow Calls Distant", pack: "Nature Field Recordings", song: "Birds", kind: "SFX", dur: "0:14", best: "0:00", m: 79, cos: 0.386, more: "4 takes", offline: "SFX Archive (F:)" },
  { name: "Hollow Chapel Main", pack: "Gothic Horror Vol. 2", song: "Hollow Chapel", zip: true, kind: "Music", dur: "3:05", best: "1:10", m: 76, cos: 0.382, more: "+4 versions" },
  { name: "Midnight Procession Main", pack: "Dark Fantasy Vol. 3", song: "Midnight Procession", zip: true, kind: "Music", dur: "2:41", best: "0:40", m: 72, cos: 0.377, more: "+4 versions" },
  { name: "Wind Through Ruins", pack: "Ambient Textures", song: "Wind", kind: "SFX", dur: "0:45", best: "0:10", m: 70, cos: 0.374, more: "" },
  { name: "Requiem in Grey Main", pack: "Cinematic Sorrow Vol. 1", song: "Requiem in Grey", zip: true, kind: "Music", dur: "3:48", best: "3:00", m: 66, cos: 0.369, more: "+4 versions" },
];

// per-window match for the playing track: 3:24 -> 21 windows of 10 s, best = window 10 (1:40)
const WIN = [0.31, 0.12, 0.44, 0.38, 0.22, 0.57, 0.49, 0.71, 0.4, 0.83, 1, 0.64, 0.79, 0.35, 0.52, 0.27, 0.6, 0.46, 0.18, 0.33, 0.09];

// ---------- fragments ----------
function shelf({ scan = "compact", errorsOpen = false, settings = false } = {}) {
  const scanBlock =
    scan === "full"
      ? `<div class="scan hide-rail">
      <div class="row">${icon("LoaderCircle", 14, { className: "busy" })}<b style="font-weight:600">Scanning Ovani Music</b><span class="grow"></span><span class="num soft">39%</span></div>
      <div class="bar thick"><b style="width:39%"></b></div>
      <dl class="kv"><dt>Indexed</dt><dd>4,812 / ~12,400</dd><dt>Unchanged, skipped</dt><dd>2,931</dd><dt>Errors</dt><dd class="bad">3</dd><dt>Speed</dt><dd>41 tracks/min</dd></dl>
      <div class="file"><span class="ellip soft">Gothic Horror Vol. 2.zip › Audio.zip</span><span class="ellip">Hollow Chapel Main.wav</span></div>
      <div class="row" style="font-size:12px;color:var(--color-bone-500)">${icon("Archive", 14)}<span class="ellip">Inner zip · 640 / 1,120 MB spooled</span></div>
      <div class="row" style="font-size:12px;color:var(--color-bone-500)">${icon("Clock", 14)}Queued next: Music (D:)</div>
      <button class="btn" style="justify-self:start">${icon("CircleStop", 14)}Stop after current file</button>
    </div>`
      : "";
  const music =
    scan === "compact"
      ? `<div class="root"><div class="l1"><span class="ico">${icon("HardDrive", 16, { className: "soft" })}<span class="spin">${icon("LoaderCircle", 11)}</span></span><span class="hide-rail ellip">Music</span><span class="count num hide-rail">812 / 1,206</span></div>
      <div class="l2 hide-rail" style="padding-left:24px">${icon("LoaderCircle", 12, { className: "busy" })}<span class="ellip">Scanning · D:\\Audio\\Music</span></div>
      <div class="bar hide-rail" style="margin:4px 0 0 24px"><b style="width:67%"></b></div></div>`
      : `<div class="root"><div class="l1">${icon("HardDrive", 16, { className: "soft" })}<span class="hide-rail ellip">Music</span><span class="count num hide-rail">${scan === "full" ? "queued" : "1,206"}</span></div>
      <div class="l2 hide-rail" style="padding-left:24px"><span class="ellip">D:\\Audio\\Music</span></div></div>`;
  const ovani =
    scan === "full"
      ? `<div class="root"><div class="l1">${icon("HardDrive", 16, { className: "soft" })}<span class="hide-rail ellip">Ovani Music</span><span class="count num hide-rail">4,812</span></div>
      <div class="l2 hide-rail" style="padding-left:24px">${icon("LoaderCircle", 12, { className: "busy" })}<span class="ellip">Scanning · Expansion Drive (E:)</span></div></div>`
      : `<div class="root ${scan === "compact" ? "is-hover" : ""}"><div class="l1">${icon("HardDrive", 16, { className: "soft" })}<span class="hide-rail ellip">Ovani Music</span>${scan === "compact" ? `<span class="ra hide-rail"><button class="icon-btn" title="Rescan">${icon("RefreshCw", 14)}</button><button class="icon-btn" title="Remove from library">${icon("Trash2", 14)}</button></span>` : `<span class="count num hide-rail">12,418</span>`}</div>
      <div class="l2 hide-rail" style="padding-left:24px"><span class="ellip">Expansion Drive (E:) · \\Ovani Music</span></div></div>`;
  return `<aside class="shelf">
  <div class="shelf-head">${wordmark}</div>
  <nav class="nav"><a class="${settings ? "" : "on"}" href="#">${icon("Search")}<span class="hide-rail">Search</span></a>
    <a href="#"><span class="ico">${icon("Star")}<span class="dot num">23</span></span><span class="hide-rail">Shortlist</span><span class="count num hide-rail">23</span></a></nav>
  <div class="shelf-mid"><div class="sec-head hide-rail">${cap("Library")}<button class="icon-btn" title="Add folder">${icon("FolderPlus")}</button></div>
  <div class="roots">${ovani}
    <div class="root offline"><div class="l1">${icon("Unplug", 16)}<span class="hide-rail ellip">SFX Archive</span><span class="count num hide-rail">3,902</span></div>
      <div class="l2 hide-rail" style="padding-left:24px"><span class="tag-off cap">Offline</span><span class="ellip">Connect drive F:</span></div></div>
    ${music}
  </div>
  ${scanBlock}
  <nav class="nav"><a class="${errorsOpen ? "on" : ""}" href="#"><span class="ico">${icon("TriangleAlert", 16, { className: "bad" })}<span class="dot bad num">7</span></span><span class="hide-rail">Scan errors</span><span class="count num hide-rail bad">7</span></a></nav></div>
  <div class="shelf-foot">
    <div class="device hide-rail">${icon("Cpu", 14)}<span class="ellip">DirectML · RTX 5070 Laptop GPU</span></div>
    <nav class="nav" style="padding:0"><a class="${settings ? "on" : ""}" href="#">${icon("Settings")}<span class="hide-rail">Settings</span></a></nav>
  </div>
</aside>`;
}

function searchHead({ query = "rainy day in a graveyard", active = 1, disabled = false } = {}) {
  return `<header class="search-head">
  <div class="search ${disabled ? "" : "focus"}" ${disabled ? 'style="opacity:.55"' : ""}>${icon("Search", 18, { className: "soft" })}
    <div class="q">${disabled ? '<span class="muted" style="font-weight:400">Search is off until the text encoder is downloaded</span>' : esc(query) + '<span class="caret"></span>'}</div>
    ${disabled ? "" : `<button class="icon-btn" title="Clear">${icon("X")}</button>`}<span class="kbd">Ctrl K</span></div>
  <div class="chips">${PRESETS.map((p, i) => `<button class="chip ${i === active ? "on" : ""}" ${disabled ? "disabled" : ""}>${esc(p)}</button>`).join("")}</div>
</header>`;
}

function toolbar({ count = "128", offline = "4", indexed } = {}) {
  return `<div class="toolbar">
  <div class="seg" role="tablist"><button class="on">All</button><button>Music</button><button>SFX</button></div>
  <button class="filter f1">Duration <b>Any</b>${icon("ChevronDown", 14)}</button>
  <button class="filter f2">Pack <b>All packs</b>${icon("ChevronDown", 14)}</button>
  <button class="filter f3">Folder <b>All</b>${icon("ChevronDown", 14)}</button>
  <span class="grow"></span>
  <span class="summary"><b class="num">${count}</b> results${indexed ? ` · searching ${indexed}` : ` · <span class="num">${offline}</span> on offline drives`}</span>
  <span class="vrule"></span>
  <span class="switch"><i></i>Online only</span>
</div>`;
}

function resultRow(r, i) {
  const cls = ["tr", "grid", r.playing && "playing", r.open && "open", r.hover && "is-hover", r.offline && "offline"].filter(Boolean).join(" ");
  const playIcon = r.offline ? icon("Unplug", 16) : r.playing ? icon("AudioLines", 16) : icon("Play", 16);
  const meta = r.offline
    ? `<span class="label">${icon("HardDrive", 12)}<span class="pack">Offline</span><span class="sep">·</span>${esc(r.offline)}</span><span class="ellip">${esc(r.pack)} › ${esc(r.song)}</span>`
    : `<span class="label">${r.zip ? icon("Archive", 12) : ""}<span class="pack ellip">${esc(r.pack)}</span><span class="sep">›</span><span class="ellip">${esc(r.song)}</span></span>${r.tags ? `<span>${esc(r.tags)}</span>` : ""}`;
  const verIcon = r.more ? (r.open ? icon("ChevronUp", 14) : icon("ChevronDown", 14)) : "";
  let html = `<div class="${cls}" title="${r.offline ? `Connect ${r.offline.split(" (")[0]} to play` : ""}">
  <span class="rank">${i + 1}</span>
  <button class="play" aria-label="Play">${playIcon}</button>
  <div class="name"><span class="t">${esc(r.name)}</span><div class="m">${meta}</div>${r.hover ? `<div class="acts"><button class="icon-btn is-hover" title="More like this">${icon("Radar")}</button><button class="icon-btn" title="Star">${icon("Star")}</button><button class="icon-btn" title="Reveal in Explorer">${icon("FolderOpen")}</button></div>` : ""}</div>
  <span class="kind cap" style="color:var(--color-bone-300)">${r.kind}</span>
  <span class="dur num">${r.dur}</span>
  <span class="best num">${r.best}</span>
  <span class="pill" title="Raw cosine ${r.cos.toFixed(3)}"><b style="width:${r.m}%"></b><span>${r.m}%</span></span>
  ${r.more ? `<button class="ver">${esc(r.more)}${verIcon}</button>` : "<span></span>"}
</div>`;
  if (r.open && r.subs) {
    html += r.subs
      .map(
        ([n, d], k) => `<div class="sub grid ${k === r.subs.length - 1 ? "last" : ""}"><span class="rank"></span>
  <button class="play" aria-label="Play ${esc(n)}">${icon("Play", 14)}</button>
  <span class="t"><span class="ellip">${esc(r.song)} ${esc(n)}</span><span class="cap">${n.startsWith("Cut") ? "Loop of Main" : "Version"}</span></span><span class="cap kind" style="color:var(--color-bone-300)">${r.kind}</span><span class="dur num" style="text-align:right;color:var(--color-bone-300)">${d}</span><span class="best"></span><span></span>
  <span class="drag"><button class="icon-btn" title="Reveal in Explorer">${icon("FolderOpen", 14)}</button><span class="row" style="gap:4px" title="Drag into your DAW">${icon("GripVertical", 14)}Drag</span></span></div>`,
      )
      .join("");
  }
  return html;
}

function resultsTable(rows, { tooltip = true, toast = true } = {}) {
  return `<div class="results">
  <div class="thead grid"><span class="cap r c-rank">#</span><span></span><span class="cap">Title · Pack › Song</span><span class="cap c-kind">Kind</span><span class="cap r">Time</span><span class="cap r c-best">Best</span><span class="cap r">Vibe Match</span><span></span></div>
  ${rows.map(resultRow).join("")}
  ${tooltip ? `<div class="tip" style="right:132px;top:${32 + 48 * 3 + 36 * 4 + 40}px"><b>85% Vibe Match</b> · raw cosine 0.394<br>Scaled within these 128 results</div>` : ""}
  ${toast ? `<div class="toast">${icon("Unplug", 16, { className: "soft" })}<span>Connect <b style="font-weight:600">SFX Archive</b> to play</span><button class="icon-btn x" title="Dismiss">${icon("X", 14)}</button></div>` : ""}
</div>`;
}

function splice({ win = WIN, played = 0.549, best = 10 } = {}) {
  const n = win.length;
  const segs = win
    .map((s, i) => `<span class="w ${i < Math.floor(played * n) ? "played" : ""} ${i === best ? "best" : ""}" style="--s:${s.toFixed(2)}"></span>`)
    .join("");
  const tickLeft = ((best + 0.5) / n) * 100;
  return `<div class="strip" role="slider" aria-label="Seek" aria-valuetext="1:52 of 3:24">${segs}
  <span class="tick" style="left:${tickLeft.toFixed(2)}%" title="Best window 1:40–1:50"></span><span class="head" style="left:${(played * 100).toFixed(2)}%"></span></div>`;
}

function player({ preparing = false } = {}) {
  const center = preparing
    ? `<div class="transport"><div class="tbtns"><button class="icon-btn">${icon("SkipBack")}</button><button class="bigplay" style="background:var(--color-oxide-800);color:var(--color-bone-300)">${icon("LoaderCircle", 18)}</button><button class="icon-btn">${icon("SkipForward")}</button></div>
      <div class="prep">${icon("Archive", 16, { className: "busy" })}<span class="grow"><span class="ellip" style="display:block"><b style="font-weight:500;color:var(--color-bone-100)">Preparing pack…</b> Gothic Horror Vol. 2 · first play from this pack only</span><div class="bar" style="margin-top:6px"><b style="width:46%"></b></div></span><span class="num">46%</span><button class="btn ghost">Cancel</button></div></div>`
    : `<div class="transport"><div class="tbtns"><button class="icon-btn" title="Previous result">${icon("SkipBack")}</button><button class="bigplay" title="Pause">${icon("Pause", 18)}</button><button class="icon-btn" title="Next result">${icon("SkipForward")}</button></div>
      <div class="strip-wrap"><span class="time">1:52</span>${splice()}<span class="time muted">3:24</span></div></div>`;
  const np = preparing
    ? `<div class="np"><div class="meta"><span class="t ellip">Hollow Chapel Main</span><span class="label"><span class="pack ellip">Gothic Horror Vol. 2</span><span class="sep">›</span><span class="ellip">Hollow Chapel</span></span></div></div>`
    : `<div class="np"><button class="icon-btn" title="Remove from shortlist">${icon("Star", 18, { fill: "currentColor", style: { color: "var(--color-bone-100)" } })}</button>
      <div class="meta"><span class="t ellip">Graveyard Mist Main</span><span class="label">${icon("Archive", 12)}<span class="pack ellip">Gothic Horror Vol. 1</span><span class="sep">›</span><span class="ellip">Graveyard Mist</span></span></div></div>`;
  return `<footer class="player">${np}${center}
  <div class="tools">
    <button class="btn ghost" title="Jump to best window" ${preparing ? "disabled" : ""}>${icon("Crosshair", 16, { className: preparing ? "" : "mark" })}<span class="lbl">Best 1:40</span></button>
    <div class="vol">${icon("Volume2")}<span class="track"><b></b><i></i></span></div>
    <button class="icon-btn" title="Reveal in Explorer">${icon("FolderOpen")}</button>
    <button class="icon-btn" title="Extract to…">${icon("FileOutput")}</button>
    <span class="dragout" title="Drag into your DAW or NLE">${icon("GripVertical", 14)}<span class="lbl">Drag out</span></span>
  </div>
</footer>`;
}

// ---------- screens ----------
const screens = {};

screens.workspace = page(
  "Workspace",
  `<div class="app">${shelf()}
<main class="work">${searchHead()}${toolbar()}${resultsTable(ROWS)}</main>
${player()}</div>`,
);

screens["workspace-narrow"] = screens.workspace;

screens.scan = page(
  "Scan in progress",
  `<div class="app">${shelf({ scan: "full" })}
<main class="work">${searchHead({ query: "tense sci-fi synth pulse", active: 2 })}
<div class="banner warn">${icon("LoaderCircle", 16)}<span>Indexing Ovani Music — results cover <b class="num" style="color:var(--color-bone-100);font-weight:500">4,812</b> of about 12,400 tracks so far and update as the scan continues.</span></div>
${toolbar({ count: "61", indexed: "4,812 tracks" })}
${resultsTable(
  [
    { name: "Hyperspace Relay Main", pack: "Sci-Fi Frontier Vol. 1", song: "Hyperspace Relay", zip: true, kind: "Music", dur: "2:36", best: "0:30", m: 100, cos: 0.433, more: "+4 versions" },
    { name: "Reactor Pulse Loop", pack: "Sci-Fi Machines SFX", song: "Reactor", zip: true, kind: "SFX", dur: "0:32", best: "0:10", m: 93, cos: 0.425, more: "3 takes" },
    { name: "Cold Orbit Main", pack: "Sci-Fi Frontier Vol. 1", song: "Cold Orbit", zip: true, kind: "Music", dur: "3:12", best: "1:20", m: 90, cos: 0.421, more: "+4 versions" },
    { name: "Hollow Chapel Main", pack: "Gothic Horror Vol. 2", song: "Hollow Chapel", zip: true, kind: "Music", dur: "3:05", best: "2:40", m: 71, cos: 0.398, more: "+4 versions", playing: true },
    { name: "Data Stream Glitch", pack: "Sci-Fi Interfaces SFX", song: "Glitch", zip: true, kind: "SFX", dur: "0:04", best: "0:00", m: 68, cos: 0.394, more: "6 takes" },
    { name: "Signal Lost Main", pack: "Cyber Noir Vol. 2", song: "Signal Lost", zip: true, kind: "Music", dur: "2:50", best: "1:00", m: 64, cos: 0.389, more: "+4 versions" },
    { name: "Airlock Cycle", pack: "Sci-Fi Machines SFX", song: "Airlock", zip: true, kind: "SFX", dur: "0:09", best: "0:00", m: 61, cos: 0.386, more: "2 takes" },
    { name: "Neon Undercity Main", pack: "Cyber Noir Vol. 1", song: "Neon Undercity", zip: true, kind: "Music", dur: "3:31", best: "2:10", m: 57, cos: 0.381, more: "+4 versions" },
    { name: "Terminal Beeps", pack: "Sci-Fi Interfaces SFX", song: "Beeps", zip: true, kind: "SFX", dur: "0:02", best: "0:00", m: 52, cos: 0.375, more: "8 takes" },
  ],
  { tooltip: false, toast: false },
)}</main>
${player({ preparing: true })}</div>`,
);

const ERRORS = [
  ["Ban", "Zip nested more than one level deep", "Skipped. Only one zip inside a zip is read.", ["Gothic Horror Vol. 4.zip", "Bonus.zip", "Stems.zip"]],
  ["Lock", "Encrypted zip entry", "Skipped. Password-protected entries can’t be read.", ["Sci-Fi Interfaces SFX.zip", "UI Beep 07.wav"]],
  ["FileAudio", "Couldn’t decode the audio", "Invalid MP3 frame at 0:12. Re-download the file from the vendor.", ["Extracted", "Tavern Night", "Tavern Night Cut 30.mp3"]],
  ["FileAudio", "File is cut short", "Expected 2.4 MB, found 1.1 MB. The copy may be incomplete.", ["Cave Ambience SFX", "Cave Drips 02.ogg"]],
  ["CircleX", "Unsupported codec", "Opus audio in an .m4a file isn’t supported.", ["Vehicles SFX", "Engine Idle Low.m4a"]],
  ["Archive", "Damaged archive", "The zip’s directory can’t be read, so none of its entries were scanned.", ["Field Notes Vol. 1.zip"]],
  ["FileAudio", "No audio in file", "The file decodes to 0 seconds of sound.", ["Ambient Textures", "Wind Loop Silent.wav"]],
];
screens["scan-errors"] = page(
  "Scan errors",
  `<div class="app">${shelf({ scan: "none", errorsOpen: true })}
<main class="work">${searchHead()}${toolbar()}${resultsTable(ROWS, { tooltip: false, toast: false })}
<section class="drawer" aria-label="Scan errors">
  <div class="drawer-head">${icon("TriangleAlert", 18, { className: "bad" })}<h2>Scan errors</h2><span class="num muted">7 files</span><span class="grow"></span>
    <button class="filter">Root <b>Ovani Music</b>${icon("ChevronDown", 14)}</button><button class="icon-btn" title="Close">${icon("X")}</button></div>
  <div style="flex:none;padding:10px 20px;border-bottom:1px solid var(--color-rule);font-size:12px;line-height:16px;color:var(--color-bone-500)">From the scan of <span class="soft">Ovani Music</span> today at 18:02. These files were skipped; everything else is indexed and searchable.</div>
  <div class="drawer-list">${ERRORS.map(
    ([ic, why, detail, parts]) => `<div class="err">${icon(ic, 16, { className: ic === "Ban" || ic === "Lock" ? "soft" : "bad", style: { marginTop: "2px" } })}
    <div style="display:grid;gap:2px;min-width:0"><span class="why">${esc(why)}</span><span style="font-size:12px;line-height:16px;color:var(--color-bone-300)">${esc(detail)}</span>
    <span class="path"><span>E:\\Ovani Music</span>${parts.map((p) => `<span class="sep">${p.endsWith(".zip") || parts.indexOf(p) > 0 ? "›" : "\\"}</span><span class="${p.endsWith(".zip") ? "z" : ""}">${esc(p)}</span>`).join("")}</span></div>
    <div class="acts2"><button class="icon-btn" title="Copy path">${icon("Copy", 15)}</button><button class="icon-btn" title="Reveal in Explorer">${icon("FolderOpen", 15)}</button></div></div>`,
  ).join("")}</div>
  <div class="drawer-foot"><button class="btn">${icon("RefreshCw", 14)}Rescan Ovani Music</button><span class="grow"></span><button class="btn ghost">${icon("Copy", 14)}Copy list</button></div>
</section></main>
${player()}</div>`,
);

// models table, shared by setup and settings
const MODELS = {
  audio: ["Audio encoder", "audio_model.onnx · clap-htsat-unfused", "117.6 MB"],
  text: ["Text encoder", "text_model.onnx · clap-htsat-unfused", "498.2 MB"],
  tok: ["Tokenizer", "tokenizer.json", "2.1 MB"],
  pre: ["Audio preprocessor settings", "preprocessor_config.json", "1 KB"],
};
const ST = {
  missing: `<span class="state muted">${icon("Download", 14)}Missing</span>`,
  ready: `<span class="state ok">${icon("CircleCheck", 14)}Ready</span>`,
  verifying: `<span class="state busy">${icon("LoaderCircle", 14)}Verifying</span>`,
  corrupt: `<button class="btn danger">${icon("RefreshCw", 14)}Corrupt — click to re-download</button>`,
  access: `<span class="state" style="color:var(--color-bone-100)">${icon("Lock", 14)}Needs access</span>`,
  downloading: `<span class="state busy">${icon("Download", 14)}Downloading · <span class="num">54%</span></span><div class="bar"><b style="width:54%"></b></div><span class="num" style="font-size:12px;color:var(--color-bone-500)">269.1 of 498.2 MB · 38.6 MB/s</span>`,
};
const modelTable = (states, extra = {}) => `<div>
  <div class="mhead">${cap("Part")}<span class="cap r">Size</span><span class="cap r">Status</span></div>
  <div class="models">${Object.entries(MODELS)
    .map(
      ([k, [n, f, s]]) => `<div class="mrow"><div class="nm"><b>${n}</b><span class="ellip">${f}</span></div><span class="sz">${s}</span><div class="st">${ST[states[k]]}</div>${extra[k] ?? ""}</div>`,
    )
    .join("")}</div></div>`;

const setupShell = (inner, foot = "") => `<div class="setup">
  <div class="setup-top">${wordmark}<span class="grow"></span><span class="row muted" style="font-size:12px">${icon("Cpu", 14)}Will run on DirectML · NVIDIA GeForce RTX 5070 Laptop GPU</span></div>
  <div class="setup-main"><div class="setup-col">${inner}</div></div>
  <div class="setup-foot">${icon("ShieldCheck", 14)}<span>Audio, searches and your library stay on this PC. VibeCheck goes online only to fetch the files above, when you click.</span><span class="grow"></span>${foot}</div>
</div>`;

screens["setup-missing"] = page(
  "Setup — models missing",
  setupShell(`<div><h1>Set up VibeCheck</h1>
  <p class="lede">VibeCheck listens to your library with two AI models: one hears audio, one reads your search. They’re downloaded once from Hugging Face and run entirely on this PC.</p></div>
  ${modelTable({ audio: "missing", text: "missing", tok: "missing", pre: "missing" })}
  <div class="actions"><button class="btn primary lg">${icon("Download", 16)}Download missing models (≈ 618 MB)</button><button class="btn lg">${icon("Upload", 16)}Import from file…</button>
  <span class="grow"></span><span class="muted" style="font-size:12px">Saved to %LOCALAPPDATA%\\VibeCheck\\models</span></div>`),
);

screens["setup-downloading"] = page(
  "Setup — downloading",
  setupShell(`<div><h1>Downloading models</h1>
  <p class="lede">You can keep this window open or close it — the download resumes where it stopped next time.</p></div>
  <div class="overall"><div class="row"><b style="font-weight:600">Overall</b><span class="grow"></span><span class="num soft">390.8 of 617.9 MB · about 1 min left</span></div>
    <div class="bar thick"><b style="width:63%"></b></div></div>
  ${modelTable({ audio: "corrupt", text: "downloading", tok: "verifying", pre: "ready" }, {
    audio: `<div style="grid-column:1/-1;font-size:12px;line-height:16px;color:var(--color-bone-500);margin-top:6px">Checksum didn’t match the pinned SHA-256 — the file was discarded. Re-downloading resumes cleanly.</div>`,
  })}
  <div class="actions"><button class="btn lg">${icon("CircleStop", 16)}Cancel download</button><button class="btn ghost lg">${icon("Upload", 16)}Import from file…</button></div>`),
);

screens["setup-token"] = page(
  "Setup — Hugging Face access",
  setupShell(`<div><h1>One model needs access</h1>
  <p class="lede">Hugging Face refused the text encoder (403). Accept its terms on the model page, or enter a token for an account that has.</p></div>
  ${modelTable({ audio: "ready", text: "access", tok: "ready", pre: "ready" }, {
    text: `<div class="ask">
      <div class="row" style="align-items:flex-start">${icon("Lock", 16, { className: "soft", style: { marginTop: "2px" } })}<div class="grow"><b style="font-weight:500">Text encoder requires accepting its terms on Hugging Face</b>
      <div style="font-size:12px;color:var(--color-bone-500)">huggingface.co/Xenova/clap-htsat-unfused</div></div><button class="btn">${icon("ExternalLink", 14)}Open model page</button></div>
      <div class="field"><span class="cap">Hugging Face token</span>
        <div class="row"><div class="textin focus grow">${icon("KeyRound", 14, { className: "muted" })}<span class="num" style="letter-spacing:.12em">hf_••••••••••••••••••••••••</span><span class="caret" style="display:inline-block;width:1px;height:16px;background:var(--color-bone-100)"></span></div>
        <button class="btn primary">Save and retry</button><button class="btn ghost">Cancel</button></div>
        <span class="help">Stored in Windows Credential Manager. Sent only to huggingface.co, never logged.</span></div></div>`,
  })}
  <div class="actions"><button class="btn ghost lg">${icon("Upload", 16)}Import from file…</button></div>`),
);

screens["setup-ready"] = page(
  "Setup — ready",
  setupShell(`<div><h1>Models ready</h1>
  <p class="lede">All four parts are downloaded and verified. Next, point VibeCheck at a folder or drive with your music and sound effects — nothing in it is changed or moved.</p></div>
  ${modelTable({ audio: "ready", text: "ready", tok: "ready", pre: "ready" })}
  <div class="actions"><button class="btn primary lg">${icon("FolderPlus", 16)}Add a library folder…</button><button class="btn ghost lg">Skip for now</button></div>`),
);

screens["workspace-model-missing"] = page(
  "Workspace — model missing",
  `<div class="app">${shelf({ scan: "none" })}
<main class="work"><button class="banner alert" style="width:100%;text-align:left;cursor:pointer">${icon("CircleAlert", 16)}<span>Missing <b style="color:var(--color-bone-100);font-weight:500">text encoder</b> — click here to download (498 MB). Search and scanning are off until then; your shortlist and playback still work.</span><span class="grow"></span>${icon("ChevronRight", 16, { className: "muted" })}</button>
${searchHead({ disabled: true, active: -1 })}
<div style="flex:1;display:grid;place-content:center;justify-items:center;gap:10px;text-align:center;color:var(--color-bone-500)">${icon("Star", 28, { className: "soft" })}
<b style="color:var(--color-bone-100);font-weight:600;font-size:15px">Your 23 shortlisted tracks are still here</b><span style="max-width:44ch">Open Shortlist to audition and drag them out while the model downloads.</span><button class="btn" style="margin-top:6px">${icon("Star", 14)}Open Shortlist</button></div></main>
${player()}</div>`,
);

screens.settings = page(
  "Settings",
  `<div class="app">${shelf({ scan: "none", settings: true })}
<main class="work page"><div class="page-head"><h1>Settings</h1></div>
<div class="page-body">
  <nav class="toc"><a class="on" href="#">Inference</a><a href="#">Models</a><a href="#">Hugging Face</a><a href="#">Search</a><a href="#">Library</a><a href="#">Logs</a></nav>
  <div class="form">
    <section class="fsec">${cap("Inference")}<div class="field"><span class="lbl">Device</span>
      <span class="select" style="justify-self:start"><span>Automatic</span>${icon("ChevronDown", 14, { className: "muted" })}</span><span class="state ok">${icon("CircleCheck", 14)}Active: DirectML · NVIDIA GeForce RTX 5070 Laptop GPU</span>
      <span class="help">Automatic uses DirectML and falls back to CPU if the GPU can’t start. Choose CPU to free the GPU for your editor.</span></div></section>
    <section class="fsec">${cap("Models")}<div class="field">${modelTable({ audio: "ready", text: "ready", tok: "ready", pre: "ready" })}
      <div class="row" style="margin-top:4px"><span class="muted" style="font-size:12px">%LOCALAPPDATA%\\VibeCheck\\models · 617.9 MB</span><span class="grow"></span><button class="btn ghost">${icon("FolderOpen", 14)}Open folder</button><button class="btn">${icon("Upload", 14)}Import from file…</button></div></div></section>
    <section class="fsec">${cap("Hugging Face")}<div class="field"><span class="lbl">Access token <span class="muted" style="font-weight:400">(optional)</span></span>
      <div class="row"><div class="textin grow" style="max-width:340px">${icon("KeyRound", 14, { className: "muted" })}<span class="muted">Not set</span></div><button class="btn">Save token</button></div>
      <span class="help">Only needed for models that require accepting terms. Stored in Windows Credential Manager and sent only to huggingface.co.</span></div></section>
    <section class="fsec">${cap("Search")}<div class="field"><div class="row"><span class="lbl grow">Describe queries as music</span><span class="switch on"><i></i></span></div>
      <div class="code">This is a piece of music that sounds like: <em>{query}</em></div>
      <span class="help">Wraps what you type in a caption the model was trained on, which usually ranks better. Turn off to search with your exact words.</span></div></section>
    <section class="fsec">${cap("Library")}<div class="field"><div class="row"><span class="lbl grow">Rescan on start and when a drive reconnects</span><span class="switch on"><i></i></span></div>
      <span class="help">Only changed files are read again, so a rescan of an unchanged drive takes seconds.</span></div></section>
    <section class="fsec">${cap("Logs")}<div class="field"><div class="row"><span class="lbl grow">Diagnostic logs <span class="muted" style="font-weight:400">· never include your token or audio</span></span><button class="btn">${icon("ScrollText", 14)}Open logs folder</button></div></div></section>
  </div>
</div></main>
${player()}</div>`,
);

for (const [name, html] of Object.entries(screens)) {
  if (name === "workspace-narrow") continue;
  writeFileSync(join(outDir, `${name}.html`), html);
}
console.log(`wrote ${Object.keys(screens).length - 1} mocks to ${outDir}`);
