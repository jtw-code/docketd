declare const markdownit: typeof import("markdown-it");

const parser = markdownit({ html: false, linkify: true, breaks: true });
// Ticket bodies can come from MCP. Never fetch embedded resources.
parser.renderer.rules.image = (tokens, i) =>
  parser.utils.escapeHtml(tokens[i].content || "[image]");

export function renderBody(source: string, openLink: (url: string) => void) {
  const template = document.createElement("template");
  template.innerHTML = parser.render(source);
  const content = template.content;
  // Keep navigation out of the webview, including via the context menu.
  content.querySelectorAll("a").forEach((anchor) => {
    let url: URL;
    try {
      url = new URL(anchor.getAttribute("href") || "");
    } catch {
      anchor.replaceWith(...Array.from(anchor.childNodes));
      return;
    }
    if (url.protocol !== "https:" && url.protocol !== "http:") {
      anchor.replaceWith(...Array.from(anchor.childNodes));
      return;
    }
    const button = document.createElement("button");
    button.type = "button";
    button.className = "md-link";
    button.title = url.href;
    button.onclick = () => openLink(url.href);
    button.append(...Array.from(anchor.childNodes));
    anchor.replaceWith(button);
  });
  content.querySelectorAll("li").forEach((item) => {
    const start = item.querySelector(":scope > p:first-child") || item;
    const text = start.firstChild;
    if (!(text instanceof Text)) return;
    const task = /^\[([ xX])\]\s+/.exec(text.data);
    if (!task) return;
    const box = document.createElement("input");
    box.type = "checkbox";
    box.disabled = true;
    box.checked = task[1] !== " ";
    text.deleteData(0, task[0].length);
    item.classList.add("task");
    text.before(box, " ");
  });
  const body = document.createElement("div");
  body.className = "markdown";
  body.append(content);
  return body;
}
