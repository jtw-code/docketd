import { posix as path } from "node:path";
import MarkdownIt from "markdown-it";

const markdown = new MarkdownIt();

// Match the heading convention used in these guides, including duplicate titles.
function addHeading(ids, children) {
  const base = children
    .map((token) => token.content)
    .join("")
    .toLowerCase()
    .replace(/[^\p{Letter}\p{Number}_ -]/gu, "")
    .replaceAll(" ", "-");
  let id = base;
  for (let i = 1; ids.has(id); i++) id = base + "-" + i;
  ids.add(id);
}

export function checkLinks(files) {
  const headings = new Map();
  const directories = new Set(["."]);
  const links = [];
  for (const [file, content] of files) {
    for (let dir = path.dirname(file); dir !== "."; dir = path.dirname(dir))
      directories.add(dir);
    if (!file.endsWith(".md")) continue;
    const ids = new Set();
    headings.set(file, ids);
    const tokens = markdown.parse(content, {});
    let line = 1;
    tokens.forEach((block, i) => {
      // Table cells inherit the containing row's source location.
      if (block.map) line = block.map[0] + 1;
      if (block.type !== "inline") return;
      if (tokens[i - 1]?.type === "heading_open")
        addHeading(ids, block.children);
      for (const token of block.children) {
        const href = token.attrGet("href") ?? token.attrGet("src");
        if (href && !/^(?:[a-z][a-z0-9+.-]*:|\/\/)/i.test(href))
          links.push({ file, line, href });
      }
    });
  }

  const errors = [];
  for (const { file, line, href } of links) {
    const message = `${file}:${line} ${href}`;
    try {
      const [url, hash = ""] = href.split("#");
      const relative = decodeURIComponent(url.split("?")[0]);
      const target = relative
        ? path.join(path.dirname(file), relative).replace(/\/$/, "")
        : file;
      if (
        path.isAbsolute(relative) ||
        (!files.has(target) && !directories.has(target))
      )
        errors.push(message + " (missing repository path)");
      else if (
        hash &&
        headings.has(target) &&
        !headings.get(target).has(decodeURIComponent(hash))
      )
        errors.push(message + " (missing heading)");
    } catch {
      errors.push(message + " (invalid URL encoding)");
    }
  }
  return { pages: headings.size, links: links.length, errors };
}
