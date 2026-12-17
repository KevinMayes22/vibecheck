// Generates THIRD-PARTY-NOTICES.txt: every Rust crate and npm package that ships in the app (with its licence text),
// the bundled fonts, and the ONNX Runtime / DirectML notices kept in docs/third-party/.
// Usage: node scripts/gen-notices.mjs <output-file>
import { execFileSync } from "node:child_process";
import { existsSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const out = process.argv[2];
if (!out) throw new Error("usage: node scripts/gen-notices.mjs <output-file>");

const run = (cmd, args) =>
  execFileSync(cmd, args, { cwd: root, encoding: "utf8", maxBuffer: 1 << 28, shell: process.platform === "win32" && cmd === "pnpm" });
const read = (p) => readFileSync(p, "utf8").replace(/^﻿/, "").replace(/\r\n/g, "\n").trim();
const rule = "=".repeat(78);

/** Licence-ish files directly inside `dir`. */
function licenceFiles(dir) {
  if (!dir || !existsSync(dir)) return [];
  return readdirSync(dir, { withFileTypes: true })
    .filter((e) => e.isFile() && /^(licen[cs]e|copying|unlicense|notice)/i.test(e.name))
    .map((e) => join(dir, e.name));
}

/** Groups `items` ({ label, texts[] }) by identical text. Returns Map<text, label[]>. */
function groupByText(items) {
  const groups = new Map();
  for (const { label, texts } of items) {
    for (const text of texts) {
      if (!groups.has(text)) groups.set(text, []);
      groups.get(text).push(label);
    }
  }
  return groups;
}

function renderGroups(groups) {
  let s = "";
  for (const [text, labels] of groups) {
    s += `${rule}\nApplies to:\n${labels.sort().map((l) => `  ${l}`).join("\n")}\n${rule}\n${text}\n\n`;
  }
  return s;
}

// ---- Rust crates (normal dependencies of the app on Windows x64) -------------------------------------------------
const meta = JSON.parse(run("cargo", ["metadata", "--format-version", "1", "--locked", "--filter-platform", "x86_64-pc-windows-msvc"]));
const byId = new Map(meta.packages.map((p) => [p.id, p]));
const nodes = new Map(meta.resolve.nodes.map((n) => [n.id, n]));
const members = new Set(meta.workspace_members);
const app = meta.packages.find((p) => p.name === "vibecheck").id;
const seen = new Set();
const stack = [app];
while (stack.length) {
  const id = stack.pop();
  if (seen.has(id)) continue;
  seen.add(id);
  for (const dep of nodes.get(id).deps) {
    if (dep.dep_kinds.some((k) => k.kind === null)) stack.push(dep.pkg);
  }
}
const crates = [...seen].filter((id) => !members.has(id)).map((id) => byId.get(id)).sort((a, b) => a.name.localeCompare(b.name));
/** Crates that ship no licence file: say what they declare and where the source (with its licence) lives. */
const missingNote = (p) =>
  `No licence file is included in the ${p.name} crate.
Declared licence: ${p.license ?? "unknown"}
Authors: ${(p.authors ?? []).join(", ") || "see the repository"}
Source: ${p.repository ?? p.homepage ?? `https://crates.io/crates/${p.name}`}`;
const licenceTexts = (p) => {
  const texts = licenceFiles(dirname(p.manifest_path)).map(read);
  if (p.license_file && !texts.length) texts.push(read(join(dirname(p.manifest_path), p.license_file)));
  return texts;
};
const spdxHas = (p, id) => (p.license ?? "").split(/[\s()]+/).includes(id);
const holder = (p) =>
  (p.authors ?? []).map((a) => a.replace(/\s*<[^>]*>/, "").trim()).filter(Boolean).join(", ") ||
  `the ${p.name} authors (${p.repository ?? p.homepage ?? "see the repository"})`;
const MIT = (p) => `MIT License

Copyright (c) ${holder(p)}

Permission is hereby granted, free of charge, to any person obtaining a copy of this software and associated
documentation files (the "Software"), to deal in the Software without restriction, including without limitation the
rights to use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of the Software, and to permit
persons to whom the Software is furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all copies or substantial portions of the
Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE
WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR
COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR
OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.`;
const BSD3 = (p) => `BSD 3-Clause License

Copyright (c) ${holder(p)}
All rights reserved.

Redistribution and use in source and binary forms, with or without modification, are permitted provided that the
following conditions are met:

1. Redistributions of source code must retain the above copyright notice, this list of conditions and the following
   disclaimer.

2. Redistributions in binary form must reproduce the above copyright notice, this list of conditions and the following
   disclaimer in the documentation and/or other materials provided with the distribution.

3. Neither the name of the copyright holder nor the names of its contributors may be used to endorse or promote
   products derived from this software without specific prior written permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS" AND ANY EXPRESS OR IMPLIED WARRANTIES,
INCLUDING, BUT NOT LIMITED TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL,
SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR
SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY,
WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE OF
THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.`;
/** The MPL-2.0 text, taken from a crate in the graph that ships it (so it is the real, current text). */
const mplText = crates.filter((p) => spdxHas(p, "MPL-2.0")).flatMap((p) => licenceTexts(p)).find((t) => /Mozilla Public License/.test(t));
/** Crates that ship no licence file: the standard text for what they declare (MIT is chosen from "MIT OR ..."). */
const fallbackText = (p) => {
  const intro = (id) => `${p.name} ${p.version} ships no licence file. It declares ${p.license}; its ${id} terms apply:\n\n`;
  if (spdxHas(p, "MIT")) return intro("MIT") + MIT(p);
  if (spdxHas(p, "BSD-3-Clause")) return intro("BSD-3-Clause") + BSD3(p);
  if (spdxHas(p, "MPL-2.0") && mplText) {
    return `${intro("MPL-2.0")}Source: ${p.repository ?? `https://crates.io/crates/${p.name}`} (unmodified; also https://crates.io/crates/${p.name}/${p.version})\n\n${mplText}`;
  }
  return missingNote(p);
};
const crateItems = crates.map((p) => {
  const texts = licenceTexts(p);
  return { label: `${p.name} ${p.version}`, texts: texts.length ? texts : [fallbackText(p)] };
});

// MPL-2.0 crates: the licence requires telling recipients where the source is.
const mplCrates = crates.filter((p) => spdxHas(p, "MPL-2.0"));
const symphonia = crates.find((p) => p.name === "symphonia");
if (!symphonia) throw new Error("symphonia is no longer a dependency: update the notices text");
const mplSection = `${rule}
SOURCE CODE OF MPL-2.0 COMPONENTS
${rule}
VibeCheck uses the following crates under the Mozilla Public License 2.0 (full text below, with each crate's licence).
They are used unmodified, compiled into VibeCheck.exe. Their source code is available from the project repositories
and from crates.io (https://static.crates.io/crates/<name>/<name>-<version>.crate), and VibeCheck's own source is at
https://github.com/KevinMayes22/vibecheck.

Audio decoding: symphonia ${symphonia.version} and its codec/format/metadata crates (symphonia-core, symphonia-bundle-*,
symphonia-codec-*, symphonia-format-*, symphonia-metadata, symphonia-common), licence MPL-2.0.
  Repository: ${symphonia.repository ?? "https://github.com/pdeljanov/Symphonia"}
  crates.io:  https://crates.io/crates/symphonia/${symphonia.version}

All MPL-2.0 crates:
${mplCrates.map((p) => `  ${p.name} ${p.version}  ${p.repository ?? `https://crates.io/crates/${p.name}`}`).join("\n")}

`;

// ---- npm packages (production dependencies, bundled by Vite) -----------------------------------------------------
const npm = JSON.parse(run("pnpm", ["licenses", "list", "--prod", "--json"]));
const npmItems = [];
const npmSummary = [];
for (const [licence, pkgs] of Object.entries(npm)) {
  for (const p of pkgs) {
    for (const version of p.versions) {
      const texts = licenceFiles(p.paths?.[0]).map(read);
      npmSummary.push(`${p.name} ${version}  (${licence})`);
      npmItems.push({ label: `${p.name} ${version}`, texts: texts.length ? texts : [`(no licence file in the package; declared licence: ${licence})`] });
    }
  }
}

// ---- assemble ----------------------------------------------------------------------------------------------------
const tp = (f) => read(join(root, "docs", "third-party", f));
let doc = `VibeCheck - third-party notices

VibeCheck is built from the components below. Each is used under its own licence. This file is generated by
scripts/gen-notices.mjs at release time from the dependency graph (Cargo.lock, pnpm-lock.yaml).

Highlights
  symphonia 0.6 (audio decoding)        MPL-2.0. Source: https://github.com/pdeljanov/Symphonia (see "Source code of
                                        MPL-2.0 components" below)
  lofty 0.26 (audio tags)               MIT OR Apache-2.0
  tokenizers / onig / esaxx-rs          Apache-2.0 / MIT (the tokenizer for the CLAP text encoder)
  ONNX Runtime (statically linked)      MIT, plus the third-party notices below (protobuf, abseil, ...)
  DirectML.dll (bundled)                Microsoft DirectML redistributable licence, below
  Archivo font (bundled)                SIL Open Font License 1.1, below
  Microsoft Visual C++ runtime DLLs     msvcp140*.dll / vcruntime140*.dll, redistributed app-locally under the
                                        Microsoft Visual Studio redistributable terms
  Microsoft Edge WebView2               downloaded by the installer if missing; not part of this package

The CLAP audio-text model is downloaded separately by the user and is not part of this installer.

`;
doc += mplSection;
doc += `${rule}\nRUST CRATES (${crates.length})\n${rule}\n${crates.map((p) => `${p.name} ${p.version}  (${p.license ?? p.license_file ?? "unknown"})`).join("\n")}\n\n`;
doc += renderGroups(groupByText(crateItems));
doc += `${rule}\nNPM PACKAGES (${npmSummary.length})\n${rule}\n${npmSummary.sort().join("\n")}\n\n`;
doc += renderGroups(groupByText(npmItems));
doc += `${rule}\nARCHIVO FONT (SIL OFL 1.1)\n${rule}\n${read(join(root, "src", "styles", "fonts", "OFL.txt"))}\n\n`;
doc += `${rule}\nONNX RUNTIME LICENCE\n${rule}\n${tp("OnnxRuntime-LICENSE.txt")}\n\n`;
doc += `${rule}\nONNX RUNTIME THIRD-PARTY NOTICES\n${rule}\n${tp("OnnxRuntime-ThirdPartyNotices.txt")}\n\n`;
doc += `${rule}\nDIRECTML REDISTRIBUTABLE LICENCE (Microsoft.AI.DirectML 1.15.4)\n${rule}\n${tp("DirectML-LICENSE.txt")}\n\n`;
doc += `${rule}\nDIRECTML THIRD-PARTY NOTICES\n${rule}\n${tp("DirectML-ThirdPartyNotices.txt")}\n`;
writeFileSync(out, doc.replace(/\n/g, "\r\n"));
console.log(`wrote ${out}: ${crates.length} crates, ${npmSummary.length} npm packages, ${(doc.length / 1024).toFixed(0)} KiB`);
