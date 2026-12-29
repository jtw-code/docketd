import { readFileSync } from "node:fs";
import { checkLinks } from "./links.mjs";

const fields = readFileSync(0, "utf8").split("\0");
const files = new Map();
if (fields.pop() !== "" || fields.length % 2) throw Error("Invalid manifest");
for (let i = 0; i < fields.length; i += 2) files.set(fields[i], fields[i + 1]);
if (!files.has("README.md")) throw Error("Missing repository README");
const { pages, links, errors } = checkLinks(files);
console.log(
  `Checked ${links} repository links across ${pages} Markdown files.`,
);
for (const error of errors) console.error(error);
if (errors.length) process.exitCode = 1;
