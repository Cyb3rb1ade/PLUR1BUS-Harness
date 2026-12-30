// The one dial for the memory: how much of what they remember the agents take into an answer. It stands for the switches of the recall, so it
// has to say so when somebody has set those by hand.

export type StageId = "light" | "balanced";

const BALANCED = { "core.recall.softBudgetMs": 400, "core.recall.hardBudgetMs": 600, "core.recall.capChars": 17_000 } as const;

/** What a stage writes. "Balanced" is the delivered state (owner decision D142-2). "Light" takes about a third of the remembered text into an
 *  answer. "Thorough" would switch on what D142-2 keeps off until it has been
 *  measured; it is drawn as "comes later" and is no stage here. */
export const STAGES: Readonly<Record<StageId, Readonly<Record<keyof typeof BALANCED, number>>>> = {
  light: { ...BALANCED, "core.recall.capChars": 6_000 },
  balanced: BALANCED,
};

/** Settings of the engine that change what is recalled. Any value of one's own in here is more than a stage can say. */
const TUNED: readonly string[] = [
  "recall", "recallMinScore", "autoRecallMinScore", "recallHedging", "semanticLens", "continuityEngine", "conversationReactivationRecall",
  "temporalContext", "contradictionDisclosure", "dreamEcho", "lexicalArm", "embedding.cleanText",
];
/** Written over at every start (packages/core/src/engine-config.ts), so a value here changes nothing. */
const WITHOUT_EFFECT: readonly string[] = ["recall.softBudgetMs", "recall.globalInjectMaxChars", "recall.decisionTrace"];

export type DialState = {
  /** "own": none of the stages. */
  stage: StageId | "own";
  /** Tuned further than a stage reaches. Choosing one here would leave those values in place and say "Balanced", so nothing can be chosen. */
  locked: boolean;
};

const isObj = (v: unknown): v is Record<string, unknown> => typeof v === "object" && v !== null && !Array.isArray(v);
export const valueAt = (o: unknown, key: string): unknown => key.split(".").reduce<unknown>((at, part) => (isObj(at) && Object.hasOwn(at, part) ? at[part] : undefined), o);

function tuned(engine: unknown, key: string): boolean {
  if (WITHOUT_EFFECT.includes(key)) return false;
  const v = valueAt(engine, key);
  return isObj(v) ? Object.keys(v).some((k) => tuned(engine, `${key}.${k}`)) : v !== undefined && v !== null;
}

/** The stage a configuration stands for. */
export function dialState(config: unknown): DialState {
  const locked = TUNED.some((key) => tuned(valueAt(config, "engine"), key));
  const stage = locked ? undefined : (Object.keys(STAGES) as StageId[]).find((id) => Object.entries(STAGES[id]).every(([key, value]) => valueAt(config, key) === value));
  return { stage: stage ?? "own", locked };
}
