// Puts the files of the page that are not compiled into dist/, next to the compiled ones, and
// stamps dist/ as built: build.rs of gloss-gui refuses a dist/ older than src/.

import { copyFileSync, readdirSync, writeFileSync } from "node:fs";

for (const name of readdirSync("src")) {
  if (!name.endsWith(".ts")) copyFileSync(`src/${name}`, `dist/${name}`);
}
writeFileSync("dist/.built", "");
