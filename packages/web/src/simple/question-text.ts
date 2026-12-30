// What an agent asks for, as one sentence in everyday words (D143). Today, the questions page and the chat show the same sentence.
//
// It is made only from what PLUR1BUS itself worked out about the action (docs/approvals.md §3.1): who asks, `capability` and `tool`, the
// resolved `targets`, `risk`, `reversible`, and what a yes needs. The agent's own words (`agentReason`, `diff`) and the arguments it chose
// (`summary`) are never read here; they belong behind "Show details". A name out of `targets` was picked by the agent as well, so it only
// ever stands in quotation marks, short, and without characters that could change the text around it.
//
// `capability` alone says too little: writing the clipboard runs under `clipboard.read`, a notification under `os.script`, and
// `code.session.open` asks under `fs.write` for a whole folder. So a sentence belongs to the pair of capability and tool; a pair nobody
// has described gets the sentence of its capability, an unknown capability an honest general one.
import { t, type Key } from "../i18n.ts";
import { registerArea } from "../i18n/index.ts";
import * as area from "../i18n/simple.ts";
import { maskSecrets } from "../pages/approvals/mask.ts";
import type { ApprovalRecord, GrantScopeName } from "../pages/common/surfaces-rpc.ts";
import type { GlyphName } from "./ui/index.ts";

registerArea("simple", area);

/** One thing to know before answering. None of them reassures: what PLUR1BUS does not know for certain is left out. */
export type QuestionFact = { id: string; text: string; tone: "good" | "warn" | "plain"; icon: GlyphName };
export type QuestionText = {
  sentence: string;
  /** The gravest first. */
  facts: readonly QuestionFact[];
  /** A yes needs more than a tap (`proofFor`): offer "look at it" and lead to the questions page, not "allow". A no never does. */
  needsProof: boolean;
};

// ---- what a yes needs ----

/** What a yes needs besides the tap. none: nothing. device: a confirmation at the computer PLUR1BUS runs on. passkey: a fresh check that it
 *  is really the person. impossible: PLUR1BUS accepts no yes from this browser. */
export type Proof = "none" | "device" | "passkey" | "impossible";

export function proofFor(a: ApprovalRecord, scope?: GrantScopeName): Proof {
  if (a.grantOptions?.length === 0) return "impossible";
  const surface = a.grantOptions?.find((o) => o.scope === scope)?.requiredSurface ?? a.requiredSurface;
  // Nothing known about the danger counts as the greatest.
  const grave = a.risk === "critical" || surface === 3 || (a.risk === undefined && surface === undefined);
  // How the server sees this connection: as one that confirms at the computer. A grave yes is never taken from such a connection, whatever
  // passkey the person has (docs/approvals.md §3.2).
  const local = a.osConfirmation?.required === true;
  if (grave) return local ? "impossible" : "passkey";
  return local ? "device" : "none";
}

// ---- the sentences ----

const FACTS = {
  critical: { key: "simple.ask.fact.critical", tone: "warn", icon: "warn" },
  final: { key: "simple.ask.fact.final", tone: "warn", icon: "warn" },
  foreign: { key: "simple.ask.fact.foreign", tone: "warn", icon: "person" },
  outside: { key: "simple.ask.fact.outside", tone: "warn", icon: "net" },
  wholeComputer: { key: "simple.ask.fact.wholeComputer", tone: "warn", icon: "computer" },
  deep: { key: "simple.ask.fact.deep", tone: "warn", icon: "computer" },
  subfolders: { key: "simple.ask.fact.subfolders", tone: "warn", icon: "home" },
  newer: { key: "simple.ask.fact.newer", tone: "warn", icon: "undo" },
  unsaved: { key: "simple.ask.fact.unsaved", tone: "warn", icon: "warn" },
  credit: { key: "simple.ask.fact.credit", tone: "warn", icon: "warn" },
  seesClipboard: { key: "simple.ask.fact.seesClipboard", tone: "plain", icon: "eye" },
  replacesClipboard: { key: "simple.ask.fact.replacesClipboard", tone: "plain", icon: "undo" },
  seesScreen: { key: "simple.ask.fact.seesScreen", tone: "warn", icon: "eye" },
  trash: { key: "simple.ask.fact.trash", tone: "plain", icon: "undo" },
  startsIn: { key: "simple.ask.fact.startsIn", tone: "plain", icon: "home" },
  extension: { key: "simple.ask.fact.extension", tone: "plain", icon: "plus" },
  seeCommand: { key: "simple.ask.fact.seeCommand", tone: "warn", icon: "search" },
  seeWhich: { key: "simple.ask.fact.seeWhich", tone: "warn", icon: "search" },
  seeDetails: { key: "simple.ask.fact.seeDetails", tone: "warn", icon: "search" },
  risky: { key: "simple.ask.fact.risky", tone: "warn", icon: "warn" },
  riskUnknown: { key: "simple.ask.fact.riskUnknown", tone: "warn", icon: "warn" },
  tainted: { key: "simple.ask.fact.tainted", tone: "warn", icon: "eye" },
} as const satisfies Record<string, { key: Key; tone: QuestionFact["tone"]; icon: GlyphName }>;
type FactName = keyof typeof FACTS;

type Rule = {
  /** No target, or none that can be named. */
  any: Key;
  /** Exactly one target, as `{what}`. */
  one?: Key;
  /** Several, as `{count}`. */
  many?: Key;
  /** The targets are [from, to] of one thing: the sentence names the first. */
  pair?: true;
  /** The target is only where it starts, not what it touches. */
  place?: true;
  facts?: readonly FactName[];
};

const READ_FILE: Rule = { any: "simple.ask.readAny", one: "simple.ask.fileRead", many: "simple.ask.readMany" };
const READ_FOLDER: Rule = { any: "simple.ask.readAny", one: "simple.ask.folderRead", many: "simple.ask.readMany" };
const WRITE_FILE: Rule = { any: "simple.ask.changeAny", one: "simple.ask.fileWrite", many: "simple.ask.changeMany" };
const EDIT_FILE: Rule = { any: "simple.ask.changeAny", one: "simple.ask.fileEdit", many: "simple.ask.changeMany" };
const TRASH: Rule = { any: "simple.ask.trashAny", one: "simple.ask.trashAt", facts: ["trash"] };

type Entry = { rule: Rule; tools?: Readonly<Record<string, Rule>>; /** Tools of extensions (`mcp.<extension>.<tool>`). */ extension?: Rule };

const RULES: Readonly<Record<string, Entry>> = {
  "fs.read": {
    rule: { any: "simple.ask.readAny", one: "simple.ask.readAt", many: "simple.ask.readMany" },
    tools: { "file.read": READ_FILE, "hostctl.fs.read": READ_FILE, "file.list": READ_FOLDER, "hostctl.fs.list": READ_FOLDER, "hostctl.fs.search": READ_FOLDER },
  },
  "fs.write": {
    rule: { any: "simple.ask.changeAny", one: "simple.ask.changeAt", many: "simple.ask.changeMany" },
    tools: {
      "file.write": WRITE_FILE, "hostctl.fs.write": WRITE_FILE, "fs/write_text_file": WRITE_FILE, "document.render": WRITE_FILE,
      "file.edit": EDIT_FILE, "hostctl.fs.edit": EDIT_FILE, "hostctl.fs.append": EDIT_FILE,
      "hostctl.fs.mkdir": { any: "simple.ask.changeAny", one: "simple.ask.folderMake" },
      "hostctl.fs.copy": { any: "simple.ask.changeAny", one: "simple.ask.fileCopy", pair: true },
      "hostctl.fs.move": { any: "simple.ask.changeAny", one: "simple.ask.fileMove", pair: true },
      "code.session.open": { any: "simple.ask.workInAny", one: "simple.ask.workInAt", facts: ["subfolders"] },
      "rewind.files.restore": { any: "simple.ask.filesBackAny", one: "simple.ask.filesBackAt", facts: ["newer"] },
      "skills.proposals.review": { any: "simple.ask.newSkill", facts: ["seeDetails"] },
    },
  },
  "fs.delete": { rule: { any: "simple.ask.deleteAny", one: "simple.ask.deleteAt", many: "simple.ask.deleteMany" } },
  "hostctl.fs.trash": { rule: TRASH },
  "shell.exec": {
    rule: { any: "simple.ask.command", place: true, facts: ["seeCommand"] },
    tools: { coding_complete: { any: "simple.ask.codingDone" } },
  },
  "proc.signal": {
    rule: { any: "simple.ask.stop", facts: ["unsaved", "seeWhich"] },
    tools: { "hostctl.proc.kill": { any: "simple.ask.stopOwn", facts: ["seeWhich"] } },
  },
  "hostctl.proc.kill_foreign": { rule: { any: "simple.ask.stop", facts: ["unsaved", "seeWhich"] } },
  "hostctl.proc.session.read": { rule: { any: "simple.ask.watchOwn" } },
  "hostctl.proc.session.write": { rule: { any: "simple.ask.typeOwn", facts: ["seeDetails"] } },
  "pkg.change": {
    rule: { any: "simple.ask.software", facts: ["wholeComputer", "seeWhich"] },
    tools: {
      "pkg.install": { any: "simple.ask.install", facts: ["wholeComputer", "seeWhich"] },
      "pkg.remove": { any: "simple.ask.uninstall", facts: ["wholeComputer", "seeWhich"] },
      "pkg.upgrade": { any: "simple.ask.upgrade", facts: ["wholeComputer", "seeWhich"] },
    },
  },
  "apps.launch": { rule: { any: "simple.ask.openAny", one: "simple.ask.openAt" } },
  "clipboard.read": {
    rule: { any: "simple.ask.clipboardAny" },
    tools: {
      "clipboard.read": { any: "simple.ask.clipboardRead", facts: ["seesClipboard"] }, "hostctl.clipboard.read": { any: "simple.ask.clipboardRead", facts: ["seesClipboard"] },
      "clipboard.write": { any: "simple.ask.clipboardWrite", facts: ["replacesClipboard"] }, "hostctl.clipboard.write": { any: "simple.ask.clipboardWrite", facts: ["replacesClipboard"] },
    },
  },
  "net.fetch": { rule: { any: "simple.ask.webRead" } },
  "net.submit": {
    rule: { any: "simple.ask.webSend", facts: ["outside"] },
    tools: { "image.generate": { any: "simple.ask.pictureMake", facts: ["credit"] }, "image.edit": { any: "simple.ask.pictureEdit", facts: ["credit"] } },
    extension: { any: "simple.ask.extensionSend", facts: ["outside"] },
  },
  "network.a2a": {
    rule: { any: "simple.ask.peerTalkAny", one: "simple.ask.peerTalkAt", facts: ["outside"] },
    tools: { "peer.a2a_trust": { any: "simple.ask.peerTrustAny", one: "simple.ask.peerTrustAt", facts: ["seeDetails"] } },
  },
  "mcp.tool.read": { rule: { any: "simple.ask.extensionRead" } },
  "mcp.tool.write": { rule: { any: "simple.ask.extensionChange", facts: ["seeDetails"] } },
  "mcp.tool.destructive": { rule: { any: "simple.ask.extensionDestroy", facts: ["seeDetails"] } },
  "comm.send": { rule: { any: "simple.ask.message", facts: ["outside"] } },
  "net.publish": { rule: { any: "simple.ask.publish", facts: ["outside"] } },
  "money.spend": {
    rule: { any: "simple.ask.pay", facts: ["seeDetails"] },
    tools: { "voice.session.create": { any: "simple.ask.talkMore" } },
  },
  "os.privilege": { rule: { any: "simple.ask.fullRights", facts: ["deep", "seeCommand"] } },
  "os.grant": { rule: { any: "simple.ask.privacy", facts: ["deep", "seeDetails"] } },
  "os.script": {
    rule: { any: "simple.ask.script", facts: ["seeDetails"] },
    tools: { "hostctl.notify": { any: "simple.ask.notify" } },
  },
  "screen.capture": { rule: { any: "simple.ask.screen", facts: ["seesScreen"] } },
  "ui.control": { rule: { any: "simple.ask.control", facts: ["wholeComputer"] } },
  "remote.control": { rule: { any: "simple.ask.remote", facts: ["wholeComputer"] } },
  "memory.read": { rule: { any: "simple.ask.recall" } },
  "memory.write": { rule: { any: "simple.ask.remember", facts: ["seeDetails"] } },
  "memory.jobs.run": { rule: { any: "simple.ask.memoryJobs" } },
  "agent.delegate": { rule: { any: "simple.ask.delegate", facts: ["seeDetails"] } },
  "sys.read": { rule: { any: "simple.ask.computerInfo" } },
  "secrets.use": { rule: { any: "simple.ask.secret", facts: ["seeDetails"] } },
};
const UNKNOWN: Rule = { any: "simple.ask.unknown", facts: ["seeDetails"] };

function ruleOf(a: ApprovalRecord): Rule {
  if (!Object.hasOwn(RULES, a.capability)) return UNKNOWN;
  const entry = RULES[a.capability]!;
  const tool = a.tool ?? "";
  if (entry.tools && Object.hasOwn(entry.tools, tool)) return entry.tools[tool]!;
  return entry.extension && tool.startsWith("mcp.") ? entry.extension : entry.rule;
}

/** Whether there is a sentence for this capability; for the test that compares the table with the core's. */
export const knowsCapability = (id: string): boolean => Object.hasOwn(RULES, id);

// ---- names ----

/** Control, zero-width and direction characters: they could hide text or turn its order around. */
const INVISIBLE = /[\u0000-\u001f\u007f-\u009f\u00ad\u061c\u180e\u200b-\u200f\u2028-\u202e\u2060-\u206f\ufeff\ufff9-\ufffb]+/g;
const QUOTES = /["“”„‟«»‹›]/g;

/** One line without invisible characters or quotation marks, cut in the middle so that the ending of a file name stays readable. */
function plain(s: string, max: number): string {
  const chars = [...s.replace(INVISIBLE, " ").replace(QUOTES, "’").replace(/\s+/g, " ").trim()];
  if (chars.length <= max) return chars.join("");
  const end = Math.floor(max / 3);
  return `${chars.slice(0, max - end - 1).join("").trimEnd()}…${chars.slice(-end).join("").trimStart()}`;
}

/** What to call a target: the last part of a path, the host of an address, the name of an agent; null when it must not or cannot be named. */
function targetName(target: string | undefined): string | null {
  if (target === undefined || target.includes("[REDACTED") || maskSecrets(target) !== target) return null;
  let name = target;
  if (target.startsWith("a2a:")) name = target.slice(4);
  else if (/^[a-z][a-z0-9+.-]*:\/\//i.test(target)) { try { name = new URL(target).host; } catch { return null; } }
  else if (target.startsWith("/")) name = target.split("/").filter((s) => s !== "").at(-1) ?? "";
  else if (/^(?:[a-z]:[\\/]|\\\\)/i.test(target)) name = target.slice(2).split(/[\\/]+/).filter((s) => s !== "").at(-1) ?? "";
  name = plain(name, 48);
  return name === "" ? null : name;
}

/** The core keeps at most this many targets of a request (packages/core/src/approvals/service.ts), so a full list may stand for more. */
const KEPT_TARGETS = 50;

// ---- putting it together ----

const FOREIGN: readonly string[] = ["mcp-client", "acp-editor", "a2a-peer", "remote-harness"];
/** These already say that nothing brings it back, or that something does. */
const SAYS_WHETHER_FINAL: readonly FactName[] = ["outside", "trash"];

export function questionText(a: ApprovalRecord, agentName: string): QuestionText {
  const rule = ruleOf(a);
  const targets = a.targets ?? [];
  const name = plain(agentName, 40) || t("simple.ask.someone");
  const what = targets.length === 1 || (rule.pair === true && targets.length === 2) ? targetName(targets[0]) : null;
  const sentence = what !== null && rule.one !== undefined ? t(rule.one, { name, what })
    : targets.length > 1 && rule.many !== undefined ? t(rule.many, { name, count: targets.length < KEPT_TARGETS ? targets.length : t("simple.ask.atLeast", { n: targets.length }) })
    : t(rule.any, { name });

  const facts: QuestionFact[] = [];
  const add = (f: FactName, params: Record<string, string> = {}): void => {
    const { key, tone, icon } = FACTS[f];
    facts.push({ id: f, text: t(key, { name, ...params }), tone, icon });
  };
  const own = rule.facts ?? [];
  if (a.risk === "critical") add("critical");
  if (FOREIGN.includes(a.subject.kind)) add("foreign");
  if (a.reversible === false && !own.some((f) => SAYS_WHETHER_FINAL.includes(f))) add("final");
  if (a.tainted === true) add("tainted");
  for (const f of own) add(f);
  // The sentence could name what it is about and does not: say where it stands.
  if (what === null && rule.one !== undefined && !own.includes("seeDetails")) add("seeDetails");
  if (rule.place === true && what !== null) add("startsIn", { what });
  const extension = /^mcp\.([^.]+)\.[^.]+$/.exec(a.tool ?? "")?.[1];
  if (extension !== undefined) add("extension", { what: plain(extension, 40) });
  if (a.risk === "high") add("risky");
  else if (a.risk !== "low" && a.risk !== "medium" && a.risk !== "critical") add("riskUnknown");
  return { sentence, facts, needsProof: proofFor(a) !== "none" };
}
