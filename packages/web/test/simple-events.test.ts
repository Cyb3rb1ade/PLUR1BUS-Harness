// The one event stream of the simple view (src/simple/events.ts): shared by everybody who listens, closed with the last one, its state known.
import assert from "node:assert/strict";
import { afterEach, beforeEach, describe, test } from "node:test";
import { signal } from "@preact/signals";
import type { Api } from "../src/api/client.ts";
import { setApiForTests } from "../src/api/shared.ts";
import type { EventsOptions, EventsStatus, SseEvent } from "../src/api/sse.ts";
import { eventParams, listen, streamStatus } from "../src/simple/events.ts";

const event = (name: string, params: unknown = {}): SseEvent => ({ event: name, data: JSON.stringify(params) }) as SseEvent;
const none = (): void => {};

type Opened = { opts: EventsOptions; status: ReturnType<typeof signal<EventsStatus>>; closed: boolean; end: () => void };
let opened: Opened[] = [];
const stops: (() => void)[] = [];
const on = (onEvent: (e: SseEvent) => void, onRestart: () => void = none): (() => void) => { const stop = listen(onEvent, onRestart); stops.push(stop); return stop; };

beforeEach(() => {
  opened = [];
  setApiForTests({
    events: (opts: EventsOptions) => {
      let end: () => void = none;
      const done = new Promise<null>((r) => { end = () => { r(null); }; });
      const one: Opened = { opts, status: signal<EventsStatus>("connecting"), closed: false, end };
      opened.push(one);
      return { status: one.status, done, close: () => { one.closed = true; } };
    },
  } as unknown as Api);
});
afterEach(() => { for (const stop of stops.splice(0)) stop(); setApiForTests(undefined); });

describe("the shared event stream", () => {
  test("two listeners share one stream, and the last one to go closes it", () => {
    const heard: string[] = [];
    const first = on((e) => { heard.push(`first ${e.event}`); });
    const second = on((e) => { heard.push(`second ${e.event}`); });
    assert.equal(opened.length, 1);
    opened[0]!.opts.onEvent(event("agent.activity"));
    assert.deepEqual(heard, ["first agent.activity", "second agent.activity"]);
    first();
    first();
    assert.equal(opened[0]!.closed, false, "stopping twice counts once");
    opened[0]!.opts.onEvent(event("inbox.changed"));
    assert.deepEqual(heard.slice(2), ["second inbox.changed"]);
    second();
    assert.equal(opened[0]!.closed, true);
    on(none);
    assert.equal(opened.length, 2, "the next listener opens a new one");
  });

  test("a listener that breaks does not silence the others", () => {
    let heard = 0;
    on(() => { throw new Error("broken"); }, () => { throw new Error("broken"); });
    on(() => { heard++; }, () => { heard++; });
    opened[0]!.opts.onEvent(event("agent.activity"));
    opened[0]!.opts.onRestart!();
    assert.equal(heard, 2);
  });

  test("missed messages reach every listener, and the page never reloads for them", () => {
    let again = 0;
    on(none, () => { again++; });
    on(none, () => { again++; });
    assert.equal(typeof opened[0]!.opts.onRestart, "function", "without it the client reloads the page");
    opened[0]!.opts.onRestart!();
    assert.equal(again, 2);
  });

  test("the state of the connection is known to everybody", () => {
    assert.equal(streamStatus.value, "closed", "nobody listens");
    const stop = on(none);
    assert.equal(streamStatus.value, "connecting");
    for (const s of ["open", "retrying", "open"] as const) { opened[0]!.status.value = s; assert.equal(streamStatus.value, s); }
    stop();
    assert.equal(streamStatus.value, "closed");
  });

  test("a stream that ended for good says why, and the next listener tries afresh", async () => {
    on(none);
    opened[0]!.status.value = "unavailable";
    opened[0]!.end();
    await new Promise((r) => setTimeout(r, 0));
    assert.equal(streamStatus.value, "unavailable");
    on(none);
    assert.equal(opened.length, 2);
    assert.equal(streamStatus.value, "connecting");
  });

  test("the parameters of an event are an object or nothing", () => {
    assert.deepEqual(eventParams(event("agent.activity", { agentId: "a" }), "agent.activity"), { agentId: "a" });
    assert.equal(eventParams(event("agent.activity", { agentId: "a" }), "inbox.changed"), null);
    for (const data of ["", "not json", "7", "null", "[1]"]) assert.equal(eventParams({ event: "x", data } as SseEvent, "x"), null, data);
  });
});
