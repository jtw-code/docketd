import { copyFileSync } from "node:fs";
for (const file of [
  "index.html",
  "style.css",
  "people.css",
  "access.css",
  "unified.css",
  "dashboards.css",
])
  copyFileSync("ui/" + file, "dist/" + file);
copyFileSync(
  "node_modules/markdown-it/dist/markdown-it.min.js",
  "dist/markdown-it.min.js",
);
