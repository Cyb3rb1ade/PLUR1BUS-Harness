// The choice between the simple view and expert mode (D143): kept per person, simple first, and never a change of what an address opens.
import assert from "node:assert/strict";
import { afterEach, describe, test } from "node:test";
import { ALL_ITEMS, BOTTOM, HIDDEN_ITEMS, LANDING } from "../src/nav.ts";
import { resolve, type Route } from "../src/router.ts";
import { sessionState } from "../src/session.ts";
import { SIMPLE_ITEMS, SIMPLE_LANDING, simplePath } from "../src/simple/nav.ts";
import { expertPathOf, frameFor, landing, modeKey, setUiMode, simplePathOf, uiMode } from "../src/ui-mode.ts";

const signIn = (id: string, role = "owner"): void => { sessionState.value = { status: "authenticated", user: { id, role } }; };
const g = globalThis as { localStorage?: unknown };
afterEach(() => { sessionState.value = { status: "anonymous" }; delete g.localStorage; });

describe("ui mode", () => {
  test("simple comes first: nobody signed in, a new person, and a stored value that makes no sense", () => {
    assert.equal(uiMode.value, "simple");
    signIn("new-person");
    assert.equal(uiMode.value, "simple");
    assert.equal(landing(), SIMPLE_LANDING);
    g.localStorage = { getItem: () => "turbo", setItem() {} };
    signIn("odd");
    assert.equal(uiMode.value, "simple");
  });

  test("the choice belongs to the person, not to the browser", () => {
    const store = new Map<string, string>();
    g.localStorage = { getItem: (k: string) => store.get(k) ?? null, setItem: (k: string, v: string) => { store.set(k, v); } };
    signIn("alex");
    setUiMode("expert");
    assert.equal(uiMode.value, "expert");
    assert.equal(landing(), LANDING);
    assert.deepEqual([...store], [[`plur1bus.web.${modeKey("alex")}`, "expert"]]);
    signIn("mara", "member");
    assert.equal(uiMode.value, "simple", "another person in the same browser starts simple");
    signIn("alex");
    assert.equal(uiMode.value, "expert");
    setUiMode("simple");
    assert.equal(uiMode.value, "simple");
  });

  test("a blocked storage keeps the choice for as long as the page is open", () => {
    Object.defineProperty(g, "localStorage", { configurable: true, get() { throw new DOMException("blocked", "SecurityError"); } });
    signIn("blocked");
    setUiMode("expert");
    assert.equal(uiMode.value, "expert");
  });

  test("nothing is stored while nobody is signed in", () => {
    let writes = 0;
    g.localStorage = { getItem: () => null, setItem() { writes++; } };
    setUiMode("expert");
    assert.equal(writes, 0);
    assert.equal(uiMode.value, "simple");
  });
});

describe("addresses of the simple view", () => {
  test("every simple page has its own address, and none of them shadows an address of the expert UI", () => {
    assert.ok(![...ALL_ITEMS, ...BOTTOM, ...HIDDEN_ITEMS].some((i) => i.path === "/simple"));
    for (const item of SIMPLE_ITEMS) {
      assert.deepEqual(resolve(item.path), { kind: "simple", item });
      assert.deepEqual(resolve(`${item.path}/a%2Fb/c`), { kind: "simple", item, sub: "a%2Fb/c" });
    }
    assert.equal(new Set(SIMPLE_ITEMS.map((i) => i.path)).size, SIMPLE_ITEMS.length);
  });

  test("the prefix alone is Today; an unknown page, a dot segment and a broken escape are not found", () => {
    const today = SIMPLE_ITEMS.find((i) => i.id === "today")!;
    assert.deepEqual(resolve("/simple"), { kind: "simple", item: today });
    for (const p of ["/simple/nope", "/simple/toString", "/simple/..", "/simple/chat/%2e%2e", "/simple/chat/%E0%A4%A"]) assert.equal(resolve(p).kind, "not-found", p);
  });

  test("simplePath encodes what follows the page", () => {
    assert.equal(simplePath("chat", "a/b?"), "/simple/chat/a%2Fb%3F");
    assert.equal(simplePath("agents"), "/simple/agents");
  });
});

describe("frames", () => {
  test("an address of the expert UI keeps the expert frame in both modes", () => {
    for (const i of [...ALL_ITEMS, ...HIDDEN_ITEMS]) {
      for (const mode of ["simple", "expert"] as const) assert.equal(frameFor(resolve(i.path), mode), "expert", i.path);
    }
  });

  test("a simple address always has the simple frame; an unknown address follows the mode", () => {
    for (const i of SIMPLE_ITEMS) for (const mode of ["simple", "expert"] as const) assert.equal(frameFor(resolve(i.path), mode), "simple");
    assert.equal(frameFor(resolve("/nope"), "simple"), "simple");
    assert.equal(frameFor(resolve("/nope"), "expert"), "expert");
  });
});

describe("from one world to the other", () => {
  test("the way to expert mode leads to the same subject", () => {
    for (const i of SIMPLE_ITEMS) assert.equal(resolve(expertPathOf(resolve(i.path))).kind, "page", `${i.path} -> ${expertPathOf(resolve(i.path))}`);
    assert.equal(expertPathOf(resolve("/simple/chat/ses_1")), "/chat/ses_1");
    assert.equal(expertPathOf(resolve("/simple/agents/bernd")), "/agents/bernd");
    assert.equal(expertPathOf(resolve("/simple/memories/x")), "/memories", "only where the rest means the same");
    assert.equal(expertPathOf(resolve("/simple/projects/p1")), "/projects/p1");
    assert.equal(expertPathOf(resolve("/projects/p1/board")), "/projects/p1/board");
    assert.equal(expertPathOf(resolve("/nope")), LANDING);
  });

  test("the way back leads to the same subject, or to Today", () => {
    assert.equal(simplePathOf(resolve("/chat/ses_1")), "/simple/chat/ses_1");
    assert.equal(simplePathOf(resolve("/agents")), "/simple/agents");
    assert.equal(simplePathOf(resolve("/settings/security")), "/simple/settings");
    assert.equal(simplePathOf(resolve("/projects/p1")), "/simple/projects/p1");
    assert.equal(simplePathOf(resolve("/library")), "/simple/library");
    for (const p of ["/doctor", "/logs", "/home", "/nope", "/usage"]) assert.equal(simplePathOf(resolve(p)), SIMPLE_LANDING, p);
    for (const i of [...ALL_ITEMS, ...HIDDEN_ITEMS]) {
      const back: Route = resolve(simplePathOf(resolve(i.path)));
      assert.equal(frameFor(back, "simple"), "simple", i.path);
    }
  });
});
