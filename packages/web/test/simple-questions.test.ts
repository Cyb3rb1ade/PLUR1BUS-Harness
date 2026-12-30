// The open questions behind the badge and the pages Today, Approvals and Chat (src/simple/questions.ts): order, unknown, late answers.
import assert from "node:assert/strict";
import { afterEach, describe, test } from "node:test";
import { setApiForTests } from "../src/api/shared.ts";
import type { Api } from "../src/api/client.ts";
import { isQuestionEvent, openQuestions, refreshQuestions } from "../src/simple/questions.ts";

const api = (rpc: (method: string, params: unknown) => Promise<unknown>): void => { setApiForTests({ rpc } as unknown as Api); };
const approval = (id: string, createdAt: string): unknown => ({ id, createdAt });
afterEach(() => { setApiForTests(undefined); openQuestions.value = null; });

describe("open questions", () => {
  test("the one that waits longest comes first; the server answers newest first", async () => {
    api(async (method, params) => {
      assert.equal(method, "approval.list");
      assert.deepEqual(params, { status: "pending" });
      return { approvals: [approval("c", "2026-12-30T07:03:00Z"), approval("b", "2026-12-30T07:02:00Z"), approval("a", "2026-12-30T07:01:00Z")] };
    });
    await refreshQuestions();
    assert.deepEqual(openQuestions.value?.map((a) => a.id), ["a", "b", "c"]);
  });

  test("a failed call or an answer of another shape is unknown, never zero", async () => {
    for (const answer of [null, {}, { approvals: "many" }, 7]) {
      api(async () => answer);
      await refreshQuestions();
      assert.equal(openQuestions.value, null, JSON.stringify(answer));
    }
    api(async () => { throw new Error("no right"); });
    await refreshQuestions();
    assert.equal(openQuestions.value, null);
  });

  test("a late answer to an earlier call does not overwrite the newer one", async () => {
    let finishFirst: (v: unknown) => void = () => {};
    let calls = 0;
    api(() => (++calls === 1 ? new Promise((r) => { finishFirst = r; }) : Promise.resolve({ approvals: [] })));
    const first = refreshQuestions();
    await refreshQuestions();
    finishFirst({ approvals: [approval("old", "2026-12-30T07:00:00Z")] });
    await first;
    assert.deepEqual(openQuestions.value, []);
  });

  test("only messages about approvals are a reason to ask again", () => {
    assert.equal(isQuestionEvent({ event: "approval.requested", data: "" } as never), true);
    assert.equal(isQuestionEvent({ event: "message", data: JSON.stringify({ method: "approval.resolved" }) } as never), true);
    assert.equal(isQuestionEvent({ event: "inbox.changed", data: "{}" } as never), false);
    assert.equal(isQuestionEvent({ event: "message", data: "not json" } as never), false);
  });
});
