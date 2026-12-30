// The simple view's page "Today" (src/simple/today/): what it says in which situation, answering a question right here, the live map.
// How the situation is worked out from the API's answers is in simple-today-model.test.ts.
import assert from "node:assert/strict";
import { after, before, describe, test } from "node:test";
import type { Locator, Page } from "playwright";
import { browserSkip, setup, teardown, until, type App } from "./harness.ts";
import { rpcError } from "./mock-rpc.ts";
import { expectSimplePage, PHONE, withSimple, type SimpleOptions } from "./simple-harness.ts";
import { approval, channel, CHANNELS, QUESTIONS, seedToday, type TodayFixture } from "./simple-today-fixtures.ts";

before(setup);
after(teardown);

const today = (f: TodayFixture, run: (app: App) => Promise<void>, opts: SimpleOptions = {}): Promise<void> => withSimple("today", { seed: (app) => { seedToday(app, f); }, ...opts }, run);
const says = (page: Page, sentence: string): Promise<void> => page.locator(".s-main").getByRole("heading", { name: sentence, level: 1, exact: true }).waitFor();
const question = (page: Page, name = "Forge"): Locator => page.getByRole("region", { name: `Question from ${name}` });
const decided = ({ server }: App): unknown[] => server.rpc.calls.filter((c) => c.method === "approval.decide").map((c) => c.params);
const onHeading = (page: Page): Promise<unknown> => page.waitForFunction(() => document.activeElement?.tagName === "H1");
const board = (): TodayFixture => ({ questions: [...QUESTIONS], doing: { bernd: "capturing", atlas: "recalling" }, fresh: 38, review: 2, job: true, name: "Alex" });

describe("simple: today", { skip: browserSkip }, () => {
  test("the situation at a glance: who needs you, what waits after that, who is connected, what is new", async () => {
    await today(board(), async (app) => {
      const { page } = app;
      await says(page, "Forge needs you.");
      await page.getByText("3 more questions after this.").waitFor();
      assert.match(await page.locator(".s-over").innerText(), /^(Good morning|Hello|Good evening), Alex$/);
      await question(page).getByText("Forge wants to run a command on the computer.").waitFor();
      assert.equal(await question(page).getByRole("link", { name: "Tell me more" }).getAttribute("href"), "#/simple/approvals/apr-1");

      const map = page.getByRole("region", { name: "Who is connected to what" });
      await map.getByRole("list", { name: "Agents" }).getByRole("button").nth(4).waitFor();
      assert.deepEqual((await map.getByRole("list", { name: "Channels" }).getByRole("button").allInnerTexts()).map((s) => s.split(",")[0]!.trim()).sort(), ["Browser", "Matrix", "Signal", "Telegram"]);
      await map.getByRole("button", { name: /^Bernd making a note ?\. You can reach Bernd on Signal, Telegram$/ }).waitFor();
      assert.equal(await map.getByRole("link", { name: "Open memories, 38 new today" }).getAttribute("href"), "#/simple/memories");

      const news = page.getByRole("region", { name: "News" });
      await news.getByText("Your agents remembered 38 things today.").first().waitFor();
      await news.getByText("2 memories need sorting out.").first().waitFor();
      await news.getByText(/at 5:00.PM: “Tagesblick” with Quill\./).first().waitFor();

      assert.doesNotMatch(await page.locator("body").innerText(), /IGNORE THE RULES/, "the agent's own words are not part of the question");
      assert.equal(app.server.events.connections.length, 1, "the frame and the page share one event stream");
    });
  });

  for (const [name, opts, sentence] of [
    ["light", { colorScheme: "light", lang: "de" }, "Forge braucht dich."],
    ["dark", { colorScheme: "dark" }, "Forge needs you."],
    ["a phone, light", { ...PHONE, colorScheme: "light" }, "Forge needs you."],
    ["a phone, dark", { ...PHONE, colorScheme: "dark", lang: "de" }, "Forge braucht dich."],
    ["a small window", { width: 800, height: 700 }, "Forge needs you."],
    ["320 px", { width: 320, height: 640 }, "Forge needs you."],
  ] as const satisfies readonly (readonly [string, SimpleOptions, string])[]) {
    test(`readable and usable: ${name}`, async () => {
      await today(board(), async (app) => {
        await app.page.locator(".today-news-item").nth(2).waitFor();
        await expectSimplePage(app, sentence, ["Tagesblick"]);
      }, opts);
    });
  }
});

describe("simple: today, answering", { skip: browserSkip }, () => {
  test("Allow answers this one question, reaches no further than asked, and leads on to the next", async () => {
    await today(board(), async (app) => {
      const { page } = app;
      await question(page).getByRole("button", { name: "Allow" }).click();
      await says(page, "Thanks. Forge can go ahead.");
      await onHeading(page);
      assert.deepEqual(decided(app), [{ id: "apr-1", decision: "approve", scope: "once" }]);
      await page.getByText("3 more questions are waiting for you.").waitFor();
      await page.getByText("Next question: Atlas wants to install, update or remove programs.").waitFor();
      assert.equal(await page.getByRole("link", { name: "Next", exact: true }).getAttribute("href"), "#/simple/approvals/apr-2");
      assert.equal(await question(page).count(), 0);
      await page.waitForFunction(() => document.querySelector(".s-side .s-count")?.textContent === "3");
      await expectSimplePage(app, "Thanks. Forge can go ahead.");
    });
  });

  test("Decline says no, and that nobody else is waiting", async () => {
    await today({ questions: [QUESTIONS[0]!] }, async (app) => {
      const { page } = app;
      await says(page, "Forge needs you.");
      await page.getByText("Everything else is running.").waitFor();
      await question(page).getByRole("button", { name: "Decline" }).click();
      await says(page, "Okay, Forge won’t do it.");
      await onHeading(page);
      assert.deepEqual(decided(app), [{ id: "apr-1", decision: "deny" }]);
      await page.getByText("Nobody else is waiting for you.").waitFor();
      assert.equal(await page.getByRole("link", { name: "Next", exact: true }).count(), 0);
    });
  });

  test("a double click answers once, and a question that takes the place of the last one cannot be answered unread", async () => {
    const questions = [QUESTIONS[0]!];
    await today({ questions }, async (app) => {
      const { page, server } = app;
      server.rpc.setDelay("approval.decide", 150);
      await question(page).getByRole("button", { name: "Allow" }).dblclick();
      await says(page, "Thanks. Forge can go ahead.");
      assert.equal(decided(app).length, 1);
      const locked = page.evaluate(() => new Promise<string | null>((resolve) => {
        const watch = new MutationObserver(() => {
          const button = Array.from(document.querySelectorAll(".today-ask button")).at(-1);
          if (button) { watch.disconnect(); resolve(button.getAttribute("aria-disabled")); }
        });
        watch.observe(document.body, { childList: true, subtree: true });
      }));
      questions.push(approval("apr-9", "quill", "clipboard.read", { tool: "clipboard.read", risk: "low", requiredSurface: 1 }));
      server.events.push({ event: "approval.requested", data: { approval: {} } });
      assert.equal(await locked, "true");
      await says(page, "Quill needs you.");
      await question(page, "Quill").getByRole("button", { name: "Allow" }).click();
      await says(page, "Thanks. Quill can go ahead.");
      assert.equal(decided(app).length, 2);
    });
  });

  test("what needs more than a tap leads to the question; no is possible right away", async () => {
    await today({ questions: [QUESTIONS[2]!] }, async (app) => {
      const { page } = app;
      const ask = question(page, "Sentinel");
      assert.equal(await ask.getByRole("link", { name: "Have a look" }).getAttribute("href"), "#/simple/approvals/apr-3");
      assert.equal(await ask.getByRole("button", { name: "Allow" }).count(), 0);
      await ask.getByRole("button", { name: "Decline" }).click();
      await says(page, "Okay, Sentinel won’t do it.");
    });
  });

  test("when the server wants more than a tap after all, it says so and leads to the question", async () => {
    await today({ questions: [QUESTIONS[0]!] }, async (app) => {
      const { page, server } = app;
      server.rpc.handle("approval.decide", () => { throw rpcError("E_DENIED", "raw server text", "attestation-required"); });
      const ask = page.locator(".today-ask");
      await ask.getByRole("button", { name: "Allow" }).click();
      await ask.getByRole("alert").waitFor();
      assert.doesNotMatch(await ask.innerText(), /raw server text/);
      assert.equal(await ask.getByRole("link", { name: "Have a look" }).getAttribute("href"), "#/simple/approvals/apr-1");
      await expectSimplePage(app, "Forge needs you.");
    });
  });

  test("a question that somebody else has settled meanwhile is over", async () => {
    await today({ questions: [QUESTIONS[0]!] }, async ({ page, server }) => {
      server.rpc.handle("approval.decide", () => { throw rpcError("E_DENIED", "already decided", "approval-used"); });
      await question(page).getByRole("button", { name: "Allow" }).click();
      await says(page, "That question has already been settled.");
    });
  });

  test("an answer that did not arrive leaves the question where it is, to try again", async () => {
    const questions = [QUESTIONS[0]!];
    await today({ questions }, async (app) => {
      const { page, server } = app;
      server.rpc.handle("approval.get", () => questions[0], { write: false });
      server.rpc.scenario("approval.decide", "error");
      const allow = question(page).getByRole("button", { name: "Allow" });
      await allow.click();
      await page.locator(".today-ask").getByRole("alert").waitFor();
      await says(page, "Forge needs you.");
      server.rpc.scenario("approval.decide", "success");
      await allow.click();
      await says(page, "Thanks. Forge can go ahead.");
    });
  });
});

describe("simple: today, how things are", { skip: browserSkip }, () => {
  test("“Everything is running” when every part was asked and is well", async () => {
    await today({}, async (app) => {
      await says(app.page, "Everything is running.");
      await app.page.getByText("There is nothing you need to do.").waitFor();
      await expectSimplePage(app, "Everything is running.");
    });
  });

  const away = [...CHANNELS.slice(0, 2), channel("matrix", "Matrix", { state: "backoff", health: "failing" })];
  for (const [name, fixture, sentence, sub, link] of [
    ["a check that failed", { checks: ["ok", "fail"] }, "One check has failed.", null, ["See why", "#/doctor"]],
    ["a channel that is away", { channels: away }, "Matrix is offline.", "Everything else is running.", ["Have a look", "#/switchboard"]],
    ["a memory that is still loading", { core: { process: { state: "ready" }, engine: { ready: false, degraded: null, models: { embedder: { state: "loading" }, reranker: { state: "ready" } } } } }, "The memory is still loading.", null, null],
    ["a person who may not see the channels", { forbidden: ["channel.list"] }, "Nobody is waiting for you.", null, null],
    ["a person who may see hardly anything", { forbidden: ["channel.list", "doctor.report", "core.status", "approval.list", "jobs.list", "user.list", "config.get"] }, "Good to see you.", null, null],
  ] as const satisfies readonly (readonly [string, TodayFixture, string, string | null, readonly [string, string] | null])[]) {
    test(`${name}: said as it is, never “Everything is running”`, async () => {
      await today(fixture, async (app) => {
        const { page } = app;
        await says(page, sentence);
        if (sub !== null) await page.getByText(sub, { exact: true }).waitFor();
        if (link !== null) assert.equal(await page.locator(".s-sentence").getByRole("link", { name: link[0] }).getAttribute("href"), link[1]);
        else assert.equal(await page.locator(".s-sentence").count(), 0);
        assert.equal(await page.getByText("Everything is running.").count(), 0);
        await expectSimplePage(app, sentence);
      });
    });
  }

  test("PLUR1BUS does not answer, and comes back", async () => {
    await today({}, async (app) => {
      const { page, server } = app;
      await says(page, "Everything is running.");
      server.rpc.scenario("core.status", "unavailable");
      server.events.push({ event: "core.state", data: { state: "down" } });
      await says(page, "PLUR1BUS isn’t answering right now.");
      assert.equal(await page.locator(".s-sentence").getByRole("link", { name: "See why" }).getAttribute("href"), "#/doctor");
      server.rpc.scenario("core.status", "success");
      server.events.push({ event: "core.state", data: { state: "ready" } });
      await says(page, "Everything is running.");
      await expectSimplePage(app, "Everything is running.");
    });
  });

  test("a question comes first, and what is broken stands below it", async () => {
    await today({ questions: [QUESTIONS[0]!], channels: away }, async (app) => {
      const { page } = app;
      await says(page, "Forge needs you.");
      await page.locator(".s-sentence").getByText("Matrix is offline.").waitFor();
      assert.equal(await page.getByText("Everything else is running.").count(), 0);
      await expectSimplePage(app, "Forge needs you.");
    });
  });

  test("without an agent the page says how to get one", async () => {
    await today({ agents: [] }, async (app) => {
      await app.page.getByRole("heading", { name: "You don’t have an agent yet." }).waitFor();
      assert.equal(await app.page.getByRole("link", { name: "Create an agent" }).getAttribute("href"), "#/simple/agents");
      await expectSimplePage(app, "Everything is running.");
    });
  });
});

describe("simple: today, the live map", { skip: browserSkip }, () => {
  test("it follows what the agents do", async () => {
    await today({}, async ({ page, server }) => {
      const atlas = page.locator(".today-agent").filter({ hasText: "Atlas" });
      await atlas.getByText("ready").waitFor();
      assert.equal(await page.locator(".today-pulse").count(), 0);
      await server.events.waitForConnections(1);
      server.events.push({ event: "agent.activity", data: { agentId: "atlas", activity: { state: "dreaming", since: 2 } } });
      await atlas.getByText("dreaming").waitFor();
      assert.equal(await page.locator(".today-pulse").count(), 1, "a pulse runs along the wire that is in use");
      server.events.push({ event: "agent.activity", data: { agentId: "atlas", activity: { state: "idle", since: 3 } } });
      await atlas.getByText("ready").waitFor();
      assert.equal(await page.locator(".today-pulse").count(), 0);
    });
  });

  test("picking somebody leaves only what belongs to them, and picking again shows everybody", async () => {
    await today({}, async ({ page }) => {
      const matrix = page.getByRole("button", { name: /^Matrix/ });
      await page.locator(".today-agent").nth(4).waitFor();
      await matrix.focus();
      await page.keyboard.press("Enter");
      assert.equal(await matrix.getAttribute("aria-pressed"), "true");
      const lit = (): Promise<string[]> => page.locator('.today-agent[data-dim="false"] .today-name').allTextContents();
      assert.deepEqual(await lit(), ["Quill"]);
      await page.keyboard.press("Enter");
      assert.deepEqual(await lit(), ["Atlas", "Bernd", "Forge", "Quill", "Sentinel"]);
    });
  });

  test("the wires meet the middle of their rows and the memory", async () => {
    for (const width of [1440, 800]) {
      await today({}, async ({ page }) => {
        await page.locator(".today-agent").nth(4).waitFor();
        const off = await page.evaluate(() => {
          const middle = (el: Element): number => { const r = el.getBoundingClientRect(); return r.top + r.height / 2; };
          const ends = (path: SVGPathElement): { first: DOMPoint; last: DOMPoint } => {
            const m = path.getScreenCTM()!;
            return { first: path.getPointAtLength(0).matrixTransform(m), last: path.getPointAtLength(path.getTotalLength()).matrixTransform(m) };
          };
          const out: number[] = [];
          const orb = document.querySelector(".today-orb")!.getBoundingClientRect();
          Array.from(document.querySelectorAll<SVGPathElement>(".today-out path")).forEach((path, i) => {
            const { first, last } = ends(path);
            out.push(Math.abs(first.y - middle(document.querySelectorAll(".today-agent")[i]!)), Math.abs(last.y - (orb.top + orb.height / 2)), Math.max(0, orb.left - last.x, last.x - orb.right));
          });
          return Math.max(...out);
        });
        assert.ok(off <= 4, `${width} px: a wire misses by ${off} px`);
      }, { width, height: 900 });
    }
  });

  test("more agents than there is room for: the ones that matter, and how many more", async () => {
    const agents = ["a1", "a2", "a3", "a4", "a5", "a6", "a7", "a8", "bernd"];
    await today({ agents, doing: { a8: "dreaming" }, questions: [approval("apr-1", "bernd", "shell.exec")] }, async (app) => {
      const { page } = app;
      await page.locator(".today-agent").nth(5).waitFor();
      const names = await page.locator(".today-agent .today-name").allTextContents();
      assert.equal(names.length, 6);
      assert.ok(names.includes("a8") && names.includes("Bernd"), names.join());
      assert.equal(await page.getByRole("link", { name: "and 3 more" }).getAttribute("href"), "#/simple/agents");
      await expectSimplePage(app, "Bernd needs you.");
    });
  });
});

describe("simple: today on a phone", { skip: browserSkip }, () => {
  test("one tap leads to the question; the map shows the agents only", async () => {
    await today(board(), async (app) => {
      const { page } = app;
      const tap = page.getByRole("link", { name: /Forge wants to run a command on the computer\..*Tap to decide/s });
      assert.equal(await tap.getAttribute("href"), "#/simple/approvals/apr-1");
      assert.equal(await page.getByRole("button", { name: "Allow" }).count(), 0);
      await page.getByRole("list", { name: "Agents" }).getByRole("button").nth(4).waitFor();
      assert.equal(await page.getByRole("list", { name: "Channels" }).count(), 0);
      await until(() => app.server.rpc.calls.some((c) => c.method === "memory.list"), "the count of new memories");
      await page.getByRole("link", { name: "Open memories, 38 new today" }).waitFor();
    }, PHONE);
  });
});
