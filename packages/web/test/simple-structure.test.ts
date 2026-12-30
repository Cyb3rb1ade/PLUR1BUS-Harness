// The simple view is built so that several people can work on it at once: every page has its own folder, texts, styles and test, and shares
// only the building blocks. These checks keep it that way.
import assert from "node:assert/strict";
import { existsSync, readdirSync, readFileSync } from "node:fs";
import { basename, join, relative } from "node:path";
import { describe, test } from "node:test";
import { fileURLToPath } from "node:url";
import { AREAS, registerArea } from "../src/i18n/index.ts";
import { catalogues } from "../src/i18n.ts";
import { SIMPLE_ITEMS } from "../src/simple/nav.ts";
import { SIMPLE_PAGES } from "../src/simple/registry.ts";
import { duoOf, initialOf } from "../src/simple/ui/index.ts";

const web = fileURLToPath(new URL("..", import.meta.url));
const read = (p: string): string => readFileSync(join(web, p), "utf8");
const files = (dir: string, ext: RegExp): string[] =>
  readdirSync(join(web, dir), { withFileTypes: true, recursive: true }).filter((e) => e.isFile() && ext.test(e.name)).map((e) => relative(web, join(e.parentPath, e.name)));
const pages = SIMPLE_ITEMS.map((i) => i.id);
const area = (id: string): string => `simple${id[0]!.toUpperCase()}${id.slice(1)}`;

describe("simple view: one page, one place", () => {
  test("every page in the navigation has a line in the registry, and the other way round", () => {
    assert.deepEqual(Object.keys(SIMPLE_PAGES).sort(), [...pages].sort());
  });

  for (const id of pages) {
    test(`${id}: own page, own styles, own texts, own test`, () => {
      for (const f of [`src/simple/${id}/page.ts`, `src/simple/${id}/simple-${id}.css`, `src/i18n/simple-${id}.ts`, `test/simple-${id}.test.ts`]) assert.ok(existsSync(join(web, f)), `${f} is missing`);
      const page = read(`src/simple/${id}/page.ts`);
      assert.match(page, new RegExp(`import "\\./simple-${id}\\.css";`), "the page brings its own styles");
      assert.match(page, new RegExp(`registerArea\\("${area(id)}",`), "the page registers its own texts");
      for (const key of read(`src/i18n/simple-${id}.ts`).matchAll(/^ {2}"([\w.]+)":/gm)) assert.ok(key[1]!.startsWith(`${area(id)}.`), `${key[1]} must start with ${area(id)}.`);
    });
  }

  test("a page does not reach into the folder of another page", () => {
    for (const id of pages) {
      for (const f of files(`src/simple/${id}`, /\.ts$/)) {
        for (const m of read(f).matchAll(/from "([^"]+)"/g)) {
          const other = /^\.\.\/([a-z]+)\//.exec(m[1]!)?.[1];
          assert.ok(other === undefined || other === "ui" || !(pages as string[]).includes(other), `${f} imports ${m[1]}: move what both need to src/simple/`);
        }
      }
    }
  });

  test("the labels of the navigation are there at start-up, in both languages", () => {
    // Nothing is registered in this file: only the eager catalogues are in place, as on the first paint.
    assert.ok(!AREAS.some((a) => a.name.startsWith("simple")));
    for (const i of SIMPLE_ITEMS) for (const l of ["en", "de"] as const) assert.ok(catalogues[l][i.label], `${l}: ${i.label}`);
    assert.equal(typeof registerArea, "function");
  });
});

const RAW_COLOUR = /#[0-9a-fA-F]{3,8}\b|\b(?:rgb|rgba|hsl|hsla|hwb|lab|lch|oklab|oklch)\(/g;
const bare = (css: string): string => css.replace(/\/\*[\s\S]*?\*\//g, "").replace(/"(?:[^"\\]|\\.)*"/g, '""');

describe("simple view: styles", () => {
  test("colours come from tokens.css and simple-tokens.css only", () => {
    const offences: string[] = [];
    for (const f of files("src/simple", /\.css$/)) {
      if (basename(f) === "simple-tokens.css") continue;
      bare(read(f)).split("\n").forEach((line, i) => { for (const m of line.matchAll(RAW_COLOUR)) offences.push(`${f}:${i + 1}: ${m[0]}`); });
    }
    assert.deepEqual(offences, []);
  });

  test("every stylesheet of the app has its own name (chunk styles are registered by name, a second one would be dropped)", () => {
    const seen = new Map<string, string>();
    for (const f of files("src", /\.css$/)) {
      assert.equal(seen.get(basename(f)), undefined, `${f} and ${seen.get(basename(f))}`);
      seen.set(basename(f), f);
    }
  });

  test("a page styles its own classes only: every selector starts with the page's name", () => {
    for (const id of pages) {
      const css = bare(read(`src/simple/${id}/simple-${id}.css`)).replace(/@keyframes\s+[\w-]+\s*\{(?:[^{}]*\{[^{}]*\})*[^{}]*\}/g, "").replace(/@(?:media|supports|container)[^{]*\{/g, "");
      for (const m of css.matchAll(/(?:^|[}\s])([^{}@;]+)\{/g)) {
        for (const selector of m[1]!.split(/,(?![^(]*\))/)) assert.match(selector.trim(), new RegExp(`^\\.${id}-`), `simple-${id}.css: ${selector.trim()}`);
      }
      for (const k of bare(read(`src/simple/${id}/simple-${id}.css`)).matchAll(/@keyframes\s+([\w-]+)/g)) assert.ok(k[1]!.startsWith(`${id}-`), `simple-${id}.css: @keyframes ${k[1]}`);
    }
  });

  test("no style objects, no inline styles, no colours in the code", () => {
    const offences: string[] = [];
    for (const f of files("src/simple", /\.ts$/)) {
      read(f).split("\n").forEach((line, i) => {
        if (/\bstyle:\s*(\{|[A-Z_]+\b|["'`])/.test(line) || /adoptedStyleSheets|new CSSStyleSheet|\.style\.\w+\s*=|setAttribute\(\s*["']style["']/.test(line)) offences.push(`${f}:${i + 1}: ${line.trim().slice(0, 100)}`);
      });
    }
    assert.deepEqual(offences, []);
  });

  test("the two light blocks of simple-tokens.css are the same, and every light value has a dark one", () => {
    const css = read("src/simple/simple-tokens.css");
    const decls = (block: string): string[] => block.split(";").map((s) => s.replace(/\/\*[\s\S]*?\*\//g, "").trim()).filter((s) => s.startsWith("--")).sort();
    const os = /:root:not\(\[data-theme\]\) \{([^}]*)\}/.exec(css)?.[1], own = /:root\[data-theme="light"\] \{([^}]*)\}/.exec(css)?.[1], dark = /^:root \{([^}]*)\}/m.exec(css)?.[1];
    assert.ok(os && own && dark);
    assert.deepEqual(decls(os), decls(own));
    const names = new Set(decls(dark).map((d) => d.split(":")[0]));
    for (const d of decls(own)) assert.ok(names.has(d.split(":")[0]!), `${d.split(":")[0]} has no dark value`);
  });
});

describe("simple view: rules of the texts", () => {
  test("no money and no technical keys in any text of the simple view", () => {
    for (const f of files("src/i18n", /^simple.*\.ts$/)) {
      for (const m of read(f).matchAll(/^ {2}"([\w.]+)": "((?:[^"\\]|\\.)*)"/gm)) {
        assert.doesNotMatch(m[2]!, /[€$£]|\b(?:EUR|USD|Euro|Kosten|kostet|Preis|costs?|price|pricing|billing)\b/i, `${f}: ${m[1]} talks about money`);
        assert.doesNotMatch(m[2]!, /\b(?:API|RPC|JSON|token|config|daemon|harness|core|engine|T[123])\b/i, `${f}: ${m[1]} is technical: ${m[2]}`);
      }
    }
  });
});

describe("faces", () => {
  test("the same id always looks the same, with two different colours; five usual names do not look alike", () => {
    for (const id of ["bernd", "forge", "", "ü", "x".repeat(500)]) {
      assert.deepEqual(duoOf(id), duoOf(id));
      assert.notEqual(duoOf(id).a, duoOf(id).b);
    }
    assert.ok(new Set(["bernd", "forge", "atlas", "quill", "sentinel"].map((id) => JSON.stringify(duoOf(id)))).size >= 4);
  });
  test("the letter is the first one of the name, also for emoji and an empty name", () => {
    assert.equal(initialOf(" bernd"), "B");
    assert.equal(initialOf("😀x"), "😀");
    assert.equal(initialOf(""), "?");
  });
});
