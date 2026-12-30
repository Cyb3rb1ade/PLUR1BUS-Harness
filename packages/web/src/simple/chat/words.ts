// The answer of an agent as safe elements. The Markdown renderer of the help pages does the work: it builds elements out of text, knows no
// HTML and loads no picture. Around it stands only what a conversation needs and a handbook does not:
//  - a link leads out of the app or it is plain text. An address inside the app can start something as it opens, and that must not come
//    from the text of an agent;
//  - a line break stays one, a numbered list keeps its numbers when something stands between its points, points below a point are set in;
//  - a heading is a bold line: the outline of the page belongs to the page;
//  - every block runs in its own direction (Arabic, Hebrew), code always from left to right.
import { cloneElement, h, toChildArray, type VNode } from "preact";
import { useMemo } from "preact/hooks";
import { t } from "../../i18n.ts";
import { parseMarkdown, renderMarkdown, resolveHref, type InlineNode, type MarkdownNode } from "../../pages/help/markdown.ts";
import type { View } from "../../view.ts";

export type Block = {
  node: MarkdownNode;
  /** How many points this stands below; 0 at the margin. */
  depth: number;
  /** The first number of a numbered list. */
  start?: number;
  look?: "title" | "quote";
};

/** Stands for a line break while a text passes through the renderer, which joins the lines of a paragraph with a space. */
const BREAK = "\uE000";
const FENCE = /^(\s*)(`{3,}|~{3,})/;
const POINT = /^(\s*)(?:[-*+]|(\d{1,9})[.)])\s+(.*)$/;
const QUOTE = /^(?:\s*>)+ ?/;
/** A line of dashes separates; the renderer would take the line above it for a heading. */
const RULE = /^\s*(?:-{1,2}\s*|(?:-\s*){3,}|(?:\*\s*){3,}|(?:_\s*){3,})$/;
const PLAIN = /^(?!\s*$|#{1,6}\s|\s*\||\s*=+\s*$)/;

const indentOf = (line: string): number => /^\s*/.exec(line)![0].replaceAll("\t", "    ").length;
const paragraph = (text: string): MarkdownNode => ({ kind: "p", children: [{ kind: "text", text }] });

function inlines(list: readonly InlineNode[]): InlineNode[] {
  return list.map((n, i): InlineNode => {
    const text = n.text.replaceAll(`${BREAK} `, "\n").replaceAll(BREAK, "");
    if (n.kind === "link") {
      if (resolveHref(n.href)?.external !== true) return { kind: "text", text };
      return { kind: "link", href: n.href, text: text.trim() === "" ? n.href : text };
    }
    // `![name](address)` is a picture: it is named and linked, never loaded.
    if (n.kind === "text" && list[i + 1]?.kind === "link" && text.endsWith("!")) return { kind: "text", text: text.slice(0, -1) };
    return { ...n, text };
  });
}

function blockOf(node: MarkdownNode, depth: number): Block {
  switch (node.kind) {
    case "h": {
      const inner = parseMarkdown(node.text)[0];
      return { node: inner?.kind === "p" ? { kind: "p", children: inlines(inner.children) } : paragraph(node.text), depth, look: "title" };
    }
    case "p": return { node: { kind: "p", children: inlines(node.children) }, depth };
    case "ul": case "ol": return { node: { kind: node.kind, items: node.items.map(inlines) }, depth };
    case "table": return { node: { kind: "table", headers: node.headers.map(inlines), rows: node.rows.map((r) => r.map(inlines)) }, depth };
    // The name of the language would become a class of the element, and it is the agent's text.
    case "codeblock": return { node: { kind: "codeblock", code: node.code }, depth };
  }
}

/** Lines that are neither code, point nor quote, for the renderer: it sees the same text, only that a line break inside a paragraph survives. */
const joined = (lines: readonly string[]): string =>
  lines.map((l, i) => (PLAIN.test(l) && PLAIN.test(lines[i + 1] ?? "") ? `${l.trimEnd()}${BREAK}` : l)).join("\n");

/** The blocks of an answer, in order. */
export function blocksOf(text: string): Block[] {
  const lines = text.replaceAll(BREAK, "").replace(/\r\n?/g, "\n").split("\n");
  const out: Block[] = [];
  /** The indentation of the open lists, outermost first. */
  let levels: number[] = [];
  let rest: string[] = [], restDepth = 0;
  let points: string[] = [], pointsDepth = 0, first: number | undefined;

  const endRest = (): void => {
    for (const n of rest.some((l) => l.trim() !== "") ? parseMarkdown(joined(rest)) : []) out.push(blockOf(n, restDepth));
    rest = [];
  };
  const endPoints = (): void => {
    if (points.length > 0) for (const n of parseMarkdown(points.join("\n"))) out.push({ ...blockOf(n, pointsDepth), ...(first === undefined ? {} : { start: first }) });
    points = [];
  };
  const end = (): void => { endRest(); endPoints(); };

  for (let i = 0; i < lines.length; i++) {
    const line = lines[i]!;
    const fence = FENCE.exec(line);
    if (fence) {
      end();
      const indent = indentOf(line), mark = fence[2]!, code: string[] = [];
      for (i++; i < lines.length && !(lines[i]!.trim().startsWith(mark) && lines[i]!.trim().replaceAll(mark[0]!, "") === ""); i++) {
        code.push(lines[i]!.slice(Math.min(fence[1]!.length, /^\s*/.exec(lines[i]!)![0].length)));
      }
      out.push({ node: { kind: "codeblock", code: code.join("\n") }, depth: levels.filter((l) => l < indent).length });
      continue;
    }
    if (QUOTE.test(line)) {
      end();
      const quoted: string[] = [];
      for (; i < lines.length && QUOTE.test(lines[i]!); i++) quoted.push(lines[i]!.replace(QUOTE, ""));
      i--;
      for (const b of blocksOf(quoted.join("\n"))) out.push(b.look === undefined ? { ...b, look: "quote" } : b);
      levels = [];
      continue;
    }
    if (RULE.test(line)) { end(); levels = []; continue; }
    const point = POINT.exec(line);
    if (point) {
      endRest();
      if (point[3]!.trim() === "") continue; // still being written
      const at = indentOf(line), number = point[2] === undefined ? undefined : Number(point[2]);
      levels = levels.filter((l) => l <= at);
      if (levels.length === 0 || at - levels.at(-1)! >= 2) levels.push(at);
      const depth = levels.length - 1;
      if (points.length > 0 && (depth !== pointsDepth || (number === undefined) !== (first === undefined))) endPoints();
      if (points.length === 0) { pointsDepth = depth; first = number; }
      points.push(number === undefined ? `- ${point[3]!}` : `${number}. ${point[3]!}`);
      continue;
    }
    endPoints();
    if (line.trim() !== "") {
      const at = indentOf(line);
      if (at === 0) levels = [];
      const depth = levels.filter((l) => l < at).length;
      if (depth !== restDepth) { endRest(); restDepth = depth; }
    }
    rest.push(line);
  }
  end();
  return out;
}

function draw({ node, depth, start, look }: Block, key: number, table: string): View {
  const [made] = toChildArray(renderMarkdown([node]).props.children as View) as VNode<Record<string, unknown>>[];
  const view = node.kind === "ol" && start !== undefined ? cloneElement(made!, { start })
    // A wide table scrolls on its own, so the keyboard has to reach it.
    : node.kind === "table" ? cloneElement(made!, { tabIndex: 0, role: "group", "aria-label": table }) : made!;
  return h("div", { key, class: "chat-s-block", dir: node.kind === "codeblock" ? "ltr" : "auto", ...(depth > 0 ? { "data-depth": Math.min(depth, 3) } : {}), ...(look === undefined ? {} : { "data-look": look }) }, view);
}

/** `h(Words, { text: answer })` */
export function Words({ text }: { text: string }): View {
  const table = t("simpleChat.table");
  // A long answer is read again when it has changed, not with every draw of the conversation.
  const blocks = useMemo(() => blocksOf(text).map((b, i) => draw(b, i, table)), [text, table]);
  return h("div", { class: "chat-s-words" }, blocks);
}
