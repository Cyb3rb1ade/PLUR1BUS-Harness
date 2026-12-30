// Reads one sentence ("Telegram aus", "Erinnere dich sparsamer") as one of the changes in ./changes.ts. No model and no request: the words below
// are all it knows, German and English side by side.
//
// What keeps it safe: a sentence counts only when a rule knows EVERY word in it. "nicht", "außer", "nachts", "bis morgen", a second request or
// something pasted in are words no rule knows, and then nothing is proposed. Words of negation are known to one rule only (the cloud), which
// counts them. When no rule fits, the words at least tell which area the person is looking for.
import type { AreaId } from "./areas.ts";
import type { Change } from "./changes.ts";

export type Name = { id: string; name: string };
/** The names a sentence may contain: those the page got from the server. */
export type Names = { agents: readonly Name[]; channels: readonly Name[] };

export type Reading =
  | { is: "change"; change: Change }
  /** "Thorough" is not there yet. */
  | { is: "later" }
  /** Would let models in the cloud back in, which only expert mode does. */
  | { is: "loosen" }
  /** Nothing is proposed. `areas`: what the words are about, in the order they were said. */
  | { is: "unclear"; why: "unknown" | "several" | "long"; areas: readonly AreaId[] };

/** Longer is not a request for a setting. Never cut: the end of a sentence can turn it around. */
export const LONGEST = 120;

/** Lower case and without umlauts, so that "Gedächtnis" and "Gedaechtnis" are one word. The words below are written like this. */
const fold = (s: string): string => s.normalize("NFKC").toLowerCase().replaceAll("ä", "ae").replaceAll("ö", "oe").replaceAll("ü", "ue").replaceAll("ß", "ss");
const split = (s: string): string[] => fold(s).split(/[^\p{L}\p{N}]+/u).filter((w) => w !== "");
const words = (s: string): ReadonlySet<string> => new Set(s.split(" "));

/** Politeness and small words. They never decide anything, so nothing that could turn a sentence around may stand here. */
const FILL = words("bitte mal jetzt doch einfach gern gerne hallo hey danke ok okay mir uns ich wir du es soll sollen sollst will moechte moechten wuerde wuerdest kannst koennen koennt koenntest dass das die der den dem des eine einen einer mach mache machen macht auf zu zum zur in im bei fuer von vom " +
  "please now just thanks thank hi i we you want would like can could should let lets s us it its the a to for of make put me my");
/** Verbs that say "change it" and not what to. */
const SET = words("stell stelle stellen setz setze setzen schalt schalte schalten wechsle wechsel wechseln aendere aendern um umstellen umschalten set switch turn change");
const ON = "an ein on anschalten einschalten anstellen aktivieren aktiviere enable activate";

type Named = Name & { kind: "agent" | "channel" };
/** A word, or a name with everybody it can stand for. */
type Token = string | readonly Named[];

/** Puts the known names into the sentence, the longest first ("Bernd das Bot" before "Bernd"). "Bernds" is Bernd. */
function withNames(plain: readonly string[], names: Names): Token[] {
  const known = ([["agent", names.agents], ["channel", names.channels]] as const).flatMap(([kind, list]) =>
    list.flatMap((n) => [n.name, n.id].map((s) => ({ parts: split(s), who: { kind, id: n.id, name: n.name } })))).filter((k) => k.parts.length > 0);
  const fits = (parts: readonly string[], at: number): boolean =>
    parts.every((p, i) => plain[at + i] === p || (i === parts.length - 1 && p.length > 2 && plain[at + i] === `${p}s`));
  const out: Token[] = [];
  for (let at = 0; at < plain.length;) {
    const hits = known.filter((k) => fits(k.parts, at));
    const longest = Math.max(0, ...hits.map((k) => k.parts.length));
    if (longest === 0) { out.push(plain[at]!); at += 1; continue; }
    const who = hits.filter((k) => k.parts.length === longest).map((k) => k.who);
    out.push(who.filter((w, i) => who.findIndex((o) => o.kind === w.kind && o.id === w.id) === i));
    at += longest;
  }
  return out;
}

/** Counts the words of each group. Null when one word belongs to no group, or a name stands where the rule expects none. */
function count<G extends string>(tokens: readonly Token[], groups: Readonly<Record<G, ReadonlySet<string>>>, expects?: Named["kind"]): (Record<G, number> & { who: Named | undefined }) | null {
  const n = Object.fromEntries(Object.keys(groups).map((g) => [g, 0])) as Record<G, number>;
  let who: Named | undefined;
  for (const token of tokens) {
    if (typeof token !== "string") {
      const [one, ...more] = token;
      if (one === undefined || more.length > 0 || one.kind !== expects || (who !== undefined && who.id !== one.id)) return null;
      who = one;
      continue;
    }
    const group = (Object.keys(groups) as G[]).find((g) => groups[g].has(token));
    if (group !== undefined) n[group] += 1; else if (!FILL.has(token)) return null;
  }
  return { ...n, who };
}

const change = (c: Change): Reading => ({ is: "change", change: c });

/** "Dunkel", "Mach es hell", "Dark mode on", "Aussehen automatisch" */
const LOOK = {
  dark: words("dunkel dunkle dunkles dunklen dark dunkelmodus darkmode"), light: words("hell helle helles hellen light hellmodus lightmode"),
  own: words("automatisch automatic automatically auto system geraet device"), noun: words("aussehen design modus mode ansicht appearance theme look oberflaeche interface app"),
  verb: SET, on: words(ON), more: words("alles everything wie as dein deinem your"),
};
function look(tokens: readonly Token[]): Reading | null {
  const n = count(tokens, LOOK);
  if (n === null || Math.sign(n.dark) + Math.sign(n.light) + Math.sign(n.own) !== 1) return null;
  if (n.own > 0) return n.noun > 0 ? change({ kind: "look", to: "system" }) : null;
  return change({ kind: "look", to: n.dark > 0 ? "dark" : "light" });
}

/** "Auf Englisch", "Sprache Deutsch", "Switch to German" */
const LANGUAGE = {
  de: words("deutsch deutsche deutschen german"), en: words("englisch englische englischen english"), own: words("automatisch automatic automatically auto system geraet device"),
  noun: words("sprache language"), verb: SET, more: words("oberflaeche interface app alles everything wie as dein deinem your"),
};
function language(tokens: readonly Token[]): Reading | null {
  const n = count(tokens, LANGUAGE);
  if (n === null || Math.sign(n.de) + Math.sign(n.en) + Math.sign(n.own) !== 1) return null;
  if (n.own > 0) return n.noun > 0 ? change({ kind: "language", to: "system" }) : null;
  return change({ kind: "language", to: n.de > 0 ? "de" : "en" });
}

/** "Bernd soll Pause machen", "Forge soll weitermachen", "Give Bernd a break" */
const AGENT = {
  pause: words("pause pausen pausieren pausiere break"), halt: words("anhalten stoppen stoppe stopp stop"), go: words("weitermachen weiterarbeiten weiter resume unpause continue aufwecken wecke wecken"),
  again: words("wieder again back"), work: words("arbeiten arbeite work working"), start: words("starten starte start"), end: words("beenden beende ende end"),
  more: words("gib geben goenn goenne nimm nehmen take have give leg lege einlegen lass lasse darf on"),
};
function agent(tokens: readonly Token[]): Reading | null {
  const n = count(tokens, AGENT, "agent");
  if (n === null || n.who === undefined) return null;
  const { id, name } = n.who;
  const rest = n.pause > 0 || n.halt > 0, move = n.go > 0 || n.work > 0 || n.start > 0;
  if (n.pause > 0 && n.end > 0) return n.halt > 0 || move ? null : change({ kind: "agent", id, name, to: "working" }); // "Beende die Pause von Bernd"
  if (n.end > 0 || rest === move || (n.pause > 0 && n.halt > 0)) return null; // "stop Bernd's break" is not a break
  return change({ kind: "agent", id, name, to: rest ? "paused" : "working" });
}

/** "Telegram aus", "Turn Signal on", "Schalte Matrix wieder an" */
const CHANNEL = {
  on: words(`${ON} anmachen starten starte start`), off: words("aus ab off ausschalten abschalten ausstellen abstellen ausmachen deaktivieren deaktiviere disable deactivate stoppen stoppe stopp stop"),
  more: words("wieder again kanal channel"), verb: SET,
};
function channel(tokens: readonly Token[]): Reading | null {
  const n = count(tokens, CHANNEL, "channel");
  if (n === null || n.who === undefined || (n.on > 0) === (n.off > 0)) return null;
  return change({ kind: "channel", id: n.who.id, name: n.who.name, on: n.on > 0 });
}

/** "Erinnere dich sparsamer", "Gedächtnis ausgewogen", "Remember more thoroughly" */
const RECALL = {
  noun: words("erinnere erinnern erinnerung gedaechtnis remember memory recall"), less: words("sparsam sparsamer weniger knapper light lighter less sparingly"),
  middle: words("ausgewogen ausgewogener normal standard balanced default"), most: words("gruendlich gruendlicher genauer mehr thorough thoroughly more"),
  verb: SET, more: words("dich sich deine deinen agenten agents yourself your ein etwas bisschen bit"),
};
function recall(tokens: readonly Token[]): Reading | null {
  const n = count(tokens, RECALL);
  if (n === null || n.noun === 0 || Math.sign(n.less) + Math.sign(n.middle) + Math.sign(n.most) !== 1) return null;
  return n.most > 0 ? { is: "later" } : change({ kind: "recall", to: n.less > 0 ? "light" : "balanced" });
}

/** "Nichts soll in die Cloud", "Nur lokale Modelle", "Keep everything local". The one rule that knows words of negation: here they are the request. */
const CLOUD = {
  cloud: words("cloud"), local: words("lokal lokale lokalen lokales local locally"), own: words("rechner rechnern computer computern"),
  only: words("nur only ausschliesslich"), all: words("alles alle all everything"),
  none: words("nichts nie niemals keine keinen kein nicht ohne nothing never no not don without"), off: words("aus off ausschalten abschalten sperren sperr sperre verbieten verbiete block disable"),
  allow: words(`${ON} erlauben erlaube erlaubt zulassen allow wieder again nutzen nutze benutzen benutze verwenden use`), longer: words("mehr anymore longer"), verb: SET,
  more: words("t noch darf duerfen daten data modell modelle modellen model models gehen geht go goes senden sende send schicken schicke bleiben bleib bleibt stay stays keep denken denkt think agenten agents deine meine meinem meinen eigenen own your"),
};
function cloud(tokens: readonly Token[]): Reading | null {
  const n = count(tokens, CLOUD);
  if (n === null || (n.cloud > 0) === (n.local + n.own > 0)) return null;
  const against = n.none + n.off;
  if (n.cloud > 0) {
    if (n.only + n.all > 0 || against > 1) return null; // "nur Cloud", "nicht alles in die Cloud", "nicht ohne Cloud"
    if (against === 1) return change({ kind: "localOnly" });
    return n.allow > 0 ? { is: "loosen" } : null;
  }
  if (n.local === 0 && n.only + n.all === 0) return null; // a computer alone says nothing
  if (against === 0) return n.longer > 0 ? null : change({ kind: "localOnly" });
  return against === 1 && n.only > 0 ? { is: "loosen" } : null; // "nicht mehr nur lokal"
}

const RULES: readonly ((tokens: readonly Token[]) => Reading | null)[] = [look, language, agent, channel, recall, cloud];

/** Which area a word belongs to, by its beginning. Only used to lead there. */
const ABOUT: readonly [AreaId, readonly string[]][] = [
  ["general", ["sprache", "language", "deutsch", "englisch", "german", "english", "dunkel", "hell", "dark", "light", "aussehen", "ansicht", "appearance", "theme", "farbe", "colour", "color", "abmelden", "logout"]],
  ["agents", ["agent", "pause", "nachts", "night", "charakter", "persona"]],
  ["models", ["modell", "model", "cloud", "lokal", "local", "claude", "chatgpt", "gpt", "gemini", "verbrauch", "usage", "limit", "token"]],
  ["memory", ["erinner", "gedaechtnis", "memor", "remember", "merk", "vergess", "vergiss", "forget", "traum", "traeum", "dream"]],
  ["channels", ["kanal", "kanaele", "channel", "telegram", "signal", "discord", "slack", "matrix", "whatsapp", "mail", "email"]],
  ["people", ["person", "people", "einlad", "invite", "geraet", "device", "handy", "phone", "tablet", "familie", "family"]],
  ["security", ["passwor", "sicher", "security", "erlaubnis", "permission", "fingerab", "fingerprint", "passkey", "zugangsdaten", "schluessel"]],
];
function about(tokens: readonly Token[]): AreaId[] {
  // "Erinnere mich morgen an …" asks an agent for a reminder; the memory settings have nothing about that.
  const reminder = tokens.some((t) => t === "mich" || t === "me" || t === "uns" || t === "us");
  const found = tokens.flatMap((t): AreaId[] => {
    if (typeof t !== "string") return t.map((w) => (w.kind === "agent" ? "agents" : "channels"));
    const area = ABOUT.find(([, starts]) => starts.some((s) => t.startsWith(s)))?.[0];
    return area === undefined || (reminder && area === "memory") ? [] : [area];
  });
  return [...new Set(found)];
}

/** Letters, digits and the marks of an ordinary sentence; everything else (also in a name the page does not know) is not one. */
const PLAIN = /^[\p{L}\p{M}\p{N}\s.,:!?'’"„“”‚‘()–—…-]*$/u;
/** A question with one of these is a request. */
const ASKS = words("kannst koennen koennt koenntest wuerdest can could would");

export function read(text: string, names: Names): Reading {
  const plain = split(text.slice(0, LONGEST * 4));
  const tokens = withNames(plain, names);
  const unclear = (why: "unknown" | "several" | "long"): Reading => ({ is: "unclear", why, areas: about(tokens).slice(0, 3) });
  if (text.trim().length > LONGEST) return unclear("long");
  const inNames = new Set([...names.agents, ...names.channels].flatMap((n) => [...n.name]));
  const ordinary = PLAIN.test([...text].filter((c) => !inNames.has(c)).join(""));
  const question = text.includes("?") && !plain.some((w) => ASKS.has(w));
  const fits = ordinary && !question ? RULES.map((rule) => rule(tokens)).filter((r) => r !== null) : [];
  if (fits.length === 1) return fits[0]!;
  const called = new Set(tokens.flatMap((t) => (typeof t === "string" ? [] : t.map((w) => `${w.kind} ${w.id}`))));
  return unclear(fits.length > 1 || called.size > 1 || about(tokens).length > 1 ? "several" : "unknown");
}

/** For the test that no small word can turn a sentence around. */
export const VOCABULARY: Readonly<Record<string, readonly ReadonlySet<string>[]>> = {
  fill: [FILL], look: Object.values(LOOK), language: Object.values(LANGUAGE), agent: Object.values(AGENT), channel: Object.values(CHANNEL), recall: Object.values(RECALL), cloud: Object.values(CLOUD),
};
