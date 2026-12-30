// Pause, carry on, archive and bring back: asked in place, answered with the state the core reports.
import { t, type Key } from "../../i18n.ts";
import { failureOf } from "../../pages/common/load.ts";
import type { AskResult } from "../ui/index.ts";
import { moveAgent, type Life, type LifeMove } from "./data.ts";

export type Outcome = { id: string; text: string; tone: "good" | "warn" };

export function outcomeOf(id: string, name: string, move: LifeMove, life: Life): Outcome {
  const key: Key = life.archived ? "simpleAgents.now.archived"
    : life.paused ? (move === "unarchive" ? "simpleAgents.now.backPaused" : "simpleAgents.now.paused")
      : move === "unarchive" ? "simpleAgents.now.back" : "simpleAgents.now.active";
  return { id, text: t(key, { name }), tone: life.paused && !life.archived ? "warn" : "good" };
}

function reasonText(e: unknown): string {
  const kind = failureOf(e).kind;
  if (kind === "forbidden") return t("simpleAgents.err.forbidden");
  if (kind === "not-found") return t("simpleAgents.gone.text");
  if (kind === "unavailable") return t("simpleAgents.err.unavailable");
  return t("simpleAgents.err.move");
}

export async function runMove(id: string, name: string, move: LifeMove, done: (o: Outcome) => void): Promise<AskResult> {
  try { done(outcomeOf(id, name, move, await moveAgent(id, move))); }
  catch (e) { return { ok: false, message: reasonText(e) }; }
  return { ok: true };
}

/** The question before a move: what happens, in one or two sentences. */
export function askProps(name: string, move: LifeMove): { question: string; detail: string; yes: string } {
  return { question: t(`simpleAgents.ask.${move}` as Key, { name }), detail: t(`simpleAgents.ask.${move}.detail` as Key), yes: t(`simpleAgents.do.${move}` as Key) };
}
