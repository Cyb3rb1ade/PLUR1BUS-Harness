// How far a yes reaches: only this once, until the session ends, or for good. The core offers the scopes of each request (docs/approvals.md
// §2.2); this page offers what is left of them for a person who does not read a manual (rulings on D143):
//  - for good only where the core offers it, and never for commands or messages in the person's name; those lead to expert mode;
//  - installing and removing programs asks every time;
//  - "for this task" is left out: nobody sees where a task ends.
import { t, type Key } from "../../i18n.ts";
import type { ApprovalRecord, GrantScopeName } from "../../pages/common/surfaces-rpc.ts";
import { proofFor } from "../question-text.ts";

const NEVER_FOR_GOOD: readonly string[] = ["shell.exec", "comm.send"];
const ALWAYS_ASKS: readonly string[] = ["pkg.change"];

/** A wider yes is recorded for the folder each target lies in. Without such a folder, or with a target that is hidden or left out, the core
 *  refuses it (packages/core/src/approvals/service.ts, createGrants), so it is not offered. */
function canReachFurther(a: ApprovalRecord): boolean {
  const targets = a.targets ?? [];
  return targets.length < 50 && targets.every((p) => !p.includes("[REDACTED") && /^(?!$)(?![a-z]:$).+/i.test(/^(.*)[\\/][^\\/]+$/.exec(p)?.[1] ?? ""));
}

/** The scopes to choose from, the narrowest first; a request that offers a single one leaves nothing to choose. */
export function reachesOf(a: ApprovalRecord): readonly GrantScopeName[] {
  const offered: readonly GrantScopeName[] = a.grantOptions?.map((o) => o.scope) ?? ["once"];
  const narrowest = offered[0];
  if (narrowest === undefined) return [];
  if (narrowest !== "once" || ALWAYS_ASKS.includes(a.capability) || !canReachFurther(a)) return [narrowest];
  const wider: GrantScopeName[] = [];
  if (offered.includes("session") && a.sessionId !== undefined) wider.push("session");
  if (offered.includes("always") && !NEVER_FOR_GOOD.includes(a.capability)) wider.push("always");
  // A wider yes can need more proof than this browser can give.
  return [narrowest, ...wider.filter((s) => proofFor(a, s) !== "impossible")];
}

/** Whether the core would allow it for good and only this page does not. */
export const forGoodInExpertMode = (a: ApprovalRecord): boolean => NEVER_FOR_GOOD.includes(a.capability) && a.grantOptions?.some((o) => o.scope === "always") === true;

const WORDS: Readonly<Record<string, Partial<Record<GrantScopeName, Key>>>> = {
  "fs.read": { session: "simpleApprovals.reach.sessionRead", always: "simpleApprovals.reach.alwaysRead" },
  "fs.write": { session: "simpleApprovals.reach.sessionWrite", always: "simpleApprovals.reach.alwaysWrite" },
  "shell.exec": { session: "simpleApprovals.reach.sessionCommand" },
  "comm.send": { session: "simpleApprovals.reach.sessionMessage" },
};

/** What the wider yes allows, in one sentence. It is always more than the question on screen, and that is what it says. */
export function reachText(a: ApprovalRecord, scope: GrantScopeName, name: string): string | null {
  if (scope !== "session" && scope !== "always") return null;
  const own = (a.targets ?? []).length === 0 && a.capability.startsWith("fs.") ? undefined : WORDS[a.capability]?.[scope];
  return t(own ?? (scope === "session" ? "simpleApprovals.reach.sessionOther" : "simpleApprovals.reach.alwaysOther"), { name });
}
