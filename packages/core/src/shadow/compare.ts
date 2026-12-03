import { isDeepStrictEqual } from "node:util";

export const SHADOW_BUDGET_MS = 100;
const MAX_IN_FLIGHT = 4;
const MAX_FACT_BYTES = 32 * 1024;
const REVISION = /^[a-f0-9]{16}$/u;
export type ShadowClass = "egress" | "policy";
export type ShadowOutcome = "same" | "different" | "unavailable";

export interface DecisionShadow {
  revision(): string | null;
  submit(kind: ShadowClass, revision: string | null, facts: object, decision: object, rule: string): void;
}

export function createDecisionShadow(o: {
  revision?: () => string | null;
  native: (sample: { kind: ShadowClass; revision: string; facts: object }, signal: AbortSignal) =>
    Promise<{ revision: string; decision: object }>;
  count: (kind: ShadowClass, outcome: ShadowOutcome) => void;
  warn: (message: string, fields: Record<string, string>) => void;
}): DecisionShadow {
  let active = 0;
  return {
    revision: () => o.revision?.() ?? null,
    submit(kind, revision, facts, decision, rule) {
      if (revision === null || !REVISION.test(revision) || active >= MAX_IN_FLIGHT) return;
      active++;
      // The primary never waits on serialization, transport, evaluation or telemetry.
      setImmediate(async () => {
        let abort: (() => void) | undefined;
        try {
          const encoded = JSON.stringify(facts);
          if (Buffer.byteLength(encoded) > MAX_FACT_BYTES) return;
          const controller = new AbortController();
          const timer = setTimeout(() => controller.abort(), SHADOW_BUDGET_MS);
          const { signal } = controller;
          const deadline = new Promise<never>((_, reject) => {
            abort = () => reject(signal.reason);
            signal.addEventListener("abort", abort, { once: true });
          });
          let answer: Awaited<ReturnType<typeof o.native>>;
          try {
            answer = await Promise.race([o.native({ kind, revision, facts: JSON.parse(encoded) }, signal), deadline]);
          } finally {
            clearTimeout(timer);
            if (abort) signal.removeEventListener("abort", abort);
          }
          if (answer.revision !== revision) { o.count(kind, "unavailable"); return; }
          const same = isDeepStrictEqual(decision, answer.decision);
          o.count(kind, same ? "same" : "different");
          // Rule identifiers originate only from fixed primary evaluator branches. Log through the core redactor.
          if (!same) o.warn("native shadow decision differs", { class: kind, rule, revision });
        } catch {
          try { o.count(kind, "unavailable"); } catch { /* telemetry is best effort */ }
        } finally { active--; }
      });
    },
  };
}
