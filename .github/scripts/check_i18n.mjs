// Every t("…") of the UI needs its English in apps/desktop/src/lib/en.ts (the Spanish is the key).
import { readFileSync, readdirSync, statSync } from "node:fs";
import { join } from "node:path";

const src = "apps/desktop/src";
const en = readFileSync(join(src, "lib/en.ts"), "utf8");
const keys = new Set([...en.matchAll(/^\s*("(?:[^"\\]|\\.)*"):/gm)].map((m) => JSON.parse(m[1])));
const files = [];
const walk = (d) => {
  for (const f of readdirSync(d)) {
    const p = join(d, f);
    if (statSync(p).isDirectory()) walk(p);
    else if (/\.tsx?$/.test(f)) files.push(p);
  }
};
walk(src);
const missing = new Set();
for (const f of files) {
  for (const m of readFileSync(f, "utf8").matchAll(/\bt\(\s*"((?:[^"\\]|\\.)*)"/g)) {
    const k = JSON.parse(`"${m[1]}"`);
    if (!keys.has(k)) missing.add(`${f}: ${k}`);
  }
}
if (missing.size) {
  console.error("Missing English for:\n" + [...missing].join("\n"));
  process.exit(1);
}
console.log(`i18n ok (${keys.size} strings)`);
