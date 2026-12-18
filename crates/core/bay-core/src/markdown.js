// Run after the main document finishes. The engine has already handled redirects, cookies,
// encoding and download policy. Never request the URL or parse the response as HTML.
// oxlint-disable-next-line no-unused-vars -- called by the desktop and phone script wrappers
function bayMarkdown(contents) {
  if (window !== window.top || !document.body || !["https:", "http:", "file:"].includes(location.protocol)) return false;
  const mime = document.contentType.toLowerCase().split(";")[0].trim();
  if (mime !== "text/markdown" && mime !== "text/x-markdown" && !(mime === "text/plain" && /\.(md|markdown|mdown|mkd)$/i.test(location.pathname))) return false;
  const key = Symbol.for("bay.markdownDocument");
  if (document[key]) return false;
  const body = document.body;
  const pre = body.querySelector(":scope > pre");
  if (body.childElementCount > (pre ? 1 : 0)) return false;
  const source = (pre || body).textContent;
  if (!source || source.length > 1000000) return false;
  const lines = source.split(/\r\n?|\n/);
  if (lines.length > 20000 || lines.some((line) => line.length > 65536)) return false;

  // Construct only inert elements and literal text. In particular, no media, raw HTML,
  // document-supplied styles, executable URLs or page-to-native command handlers.
  let budget = 30000;
  const sections = new Map();
  const suffixes = new Map();
  const el = (name, text) => {
    if (--budget < 0) throw new RangeError("Markdown document too complex");
    const node = document.createElement(name);
    if (text !== undefined) node.textContent = text;
    return node;
  };
  const inline = (parent, text) => {
    // Bound each match so unmatched delimiters cannot trigger quadratic rescans.
    const tokens = /`([^`\n]{1,4096})`|(!?)\[([^\]\n]{1,512})\]\(([^\s()]{1,4096})\)|\*\*([^*\n]{1,1024})\*\*|\*([^*\n]{1,1024})\*/g;
    let start = 0;
    for (const match of text.matchAll(tokens)) {
      parent.append(text.slice(start, match.index));
      const [raw, code, image, label, target, bold, italic] = match;
      if (target) {
        let url;
        try {
          url = new URL(target, location.href);
        } catch {}
        if (!image && target.startsWith("#")) {
          const link = el("a", label);
          link.href = target;
          link.addEventListener("click", (event) => {
            event.preventDefault();
            let name;
            try {
              name = decodeURIComponent(target.slice(1));
            } catch {
              return;
            }
            sections.get(name)?.scrollIntoView({ block: "start" });
          });
          parent.append(link);
        } else if (!image && url && /^https?:$/.test(url.protocol) && !url.username && !url.password) {
          const link = el("a", label);
          link.href = url.href;
          link.rel = "noreferrer noopener";
          parent.append(link);
        } else {
          parent.append(el("span", label));
        }
      } else {
        parent.append(el(code ? "code" : bold ? "strong" : "em", code || bold || italic));
      }
      start = match.index + raw.length;
    }
    parent.append(text.slice(start));
  };

  const main = el("main");
  const toc = el("details");
  toc.append(el("summary", contents));
  const article = el("article");
  const headings = new Map();
  let list, paragraph;
  try {
    for (let i = 0; i < lines.length; i++) {
      const line = lines[i];
      const fence = /^ {0,3}(`{3,}|~{3,})/.exec(line);
      const atx = /^ {0,3}(#{1,6})[ \t]+(.+)$/.exec(line);
      const underline = line.trim() && /^ {0,3}(=+|-+)\s*$/.exec(lines[i + 1] || "");
      const item = /^ {0,3}([-+*]|\d{1,9}[.)])\s+(.+)$/.exec(line);
      if (fence) {
        const code = [];
        while (++i < lines.length) {
          const end = lines[i].trim();
          if (end.startsWith(fence[1]) && [...end].every((c) => c === fence[1][0])) break;
          code.push(lines[i]);
        }
        const block = el("pre");
        block.append(el("code", code.join("\n")));
        article.append(block);
      } else if (atx || underline) {
        const level = atx ? atx[1].length : underline[1][0] === "=" ? 1 : 2;
        if (!atx) i++;
        const heading = el("h" + level);
        inline(heading, (atx ? atx[2].replace(/\s#+$/, "") : line).trim());
        article.append(heading);
        const title = heading.textContent;
        const count = (headings.get(title) || 0) + 1;
        headings.set(title, count);
        const slug = title
          .toLowerCase()
          .replace(/[^\p{L}\p{N}_ -]/gu, "")
          .replace(/ +/g, "-");
        if (slug) {
          let suffix = suffixes.get(slug) || 0;
          let key = slug;
          while (sections.has(key)) key = slug + "-" + ++suffix;
          suffixes.set(slug, suffix);
          sections.set(key, heading);
        }
        const jump = el("button", count === 1 ? title : title + " (" + count + ")");
        jump.style.paddingInlineStart = level - 1 + "em";
        heading.tabIndex = -1;
        jump.addEventListener("click", () => {
          toc.open = false;
          heading.focus({ preventScroll: true });
          heading.scrollIntoView({ block: "start" });
        });
        toc.append(jump);
      } else if (item) {
        const kind = item[1].length === 1 ? "ul" : "ol";
        if (list?.localName !== kind) {
          list = el(kind);
          if (kind === "ol") list.start = parseInt(item[1], 10);
          article.append(list);
        }
        const li = el("li");
        inline(li, item[2]);
        list.append(li);
        paragraph = null;
        continue;
      } else if (/^>\s?/.test(line)) {
        const quote = el("blockquote");
        inline(quote, line.replace(/^>\s?/, ""));
        article.append(quote);
      } else if (line.trim()) {
        if (!paragraph) {
          paragraph = el("p");
          article.append(paragraph);
        } else paragraph.append("\n");
        inline(paragraph, line);
        list = null;
        continue;
      }
      list = paragraph = null;
    }
  } catch (error) {
    if (error instanceof RangeError) return false;
    throw error;
  }

  if (budget < 2) return false;
  if (headings.size) main.append(toc);
  main.append(article);
  const style = el(
    "style",
    `
    :root{color-scheme:light dark}
    body{margin:0;background:Canvas;color:CanvasText}
    main{font:1.075rem/1.7 system-ui,sans-serif;max-width:44rem;margin:auto;padding:2rem 6vw 6rem;overflow-wrap:anywhere}
    h1,h2,h3,h4,h5,h6{line-height:1.3;letter-spacing:-.018em;margin:1.6em 0 .5em;scroll-margin-top:2rem}
    article>:first-child{margin-top:0}
    pre,code,details{background:rgba(130,135,145,.12);border-radius:.45rem}
    pre{padding:1rem;overflow:auto;line-height:1.5}
    code{font: .92em ui-monospace,monospace;padding:.12em .3em}
    pre code{padding:0;background:none}
    blockquote{border-inline-start:3px solid GrayText;padding-inline-start:1em;margin-inline:0}
    details{padding:.65em 1em;margin-bottom:1.5rem;font-size:.94em}
    summary,button{cursor:pointer}
    button{display:block;border:none;background:none;color:LinkText;text-align:start;font:inherit;padding:.35em 0;overflow-wrap:anywhere;max-width:100%}
    button:hover{text-decoration:underline}
  `,
  );
  if (!document.querySelector('meta[name="viewport"]')) {
    const viewport = el("meta");
    viewport.name = "viewport";
    viewport.content = "width=device-width, initial-scale=1";
    document.head.append(viewport);
  }
  document.head.append(style);
  body.replaceChildren(main);
  document[key] = source;
  return true;
}
