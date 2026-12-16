/** Collect only observations the soak already needs. A probe that throws leaves
 * the name of that step in the report and propagates the original error. */
export function journalDrain(lines: () => number, coreReady: () => boolean, backlog: () => unknown) {
  let samples = 0, empty = 0, ready = 0;
  let remaining: number | null = null, minimum: number | null = null;
  let last = "none";
  function check(): boolean {
    samples++;
    last = "lines";
    remaining = null;
    remaining = lines();
    minimum = minimum === null ? remaining : Math.min(minimum, remaining);
    if (remaining !== 0) {
      last = "pending";
      return false;
    }
    empty++;
    last = "core";
    if (!coreReady()) {
      last = "not-ready";
      return false;
    }
    ready++;
    last = "backlog";
    const status = backlog();
    last = status === "ok" || status === "warn" || status === "fail" ? status : "unknown";
    return status === "ok";
  }
  return { check, report: () => ({ samples, remaining, minimum, empty, ready, last }) };
}

/** A phase describes the scheduled supervisor restart, not the eventual outcome. */
export function slowCall(phase: { adopt: boolean } | null, reply: unknown) {
  const out = reply as { journaled?: unknown; stored?: unknown } | null;
  const restart = phase === null ? "none" : phase.adopt ? "adopt" : "respawn";
  const answer = out?.journaled === true ? "journaled" : out?.stored === 1 ? "stored" : "other";
  return { restart, answer };
}
