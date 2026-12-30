// "Just say what should change": the field, the preview, the result and the suggestions (canvas S1Settings). What it says is made from the
// change and the server's answers, never from the sentence that was typed.
import { h } from "preact";
import { useLayoutEffect, useRef, useState } from "preact/hooks";
import { lang, t, type Key } from "../../i18n.ts";
import type { View } from "../../view.ts";
import { Button, glyph, Sentence, type SentenceProps } from "../ui/index.ts";
import { areaById, areaPath } from "./areas.ts";
import type { Change } from "./changes.ts";
import type { Done, Plan, Refusal } from "./desk.ts";
import type { Reading } from "./phrases.ts";
import type { Desk, Slot } from "./use-desk.ts";

const nameOf = (c: Change): { name: string } => ({ name: c.kind === "agent" || c.kind === "channel" ? c.name : "" });
/** What a change brings, or has brought. Whoever keeps a rule of their own is named, because it is not true for them. */
const brings = (when: "will" | "done", { change, will, except }: Plan): string =>
  t(`simpleSettings.${when}.${change.kind}.${except.length > 0 ? "except" : will}` as Key, { ...nameOf(change), names: except.join(", ") });
const isText = (c: Change, is: string): string => t(`simpleSettings.is.${c.kind}.${is}` as Key);
const all = (...parts: readonly (string | false)[]): string => parts.filter((p) => p !== false && p !== "").join(" ");
const nothing = (): string => t("simpleSettings.nothing");
const small = (text: Key, onClick: () => void, busy = false): View => h(Button, { size: "s", busy, onClick }, t(text));
const expert = (href: string): View => h(Button, { size: "s", href }, t("simple.openExpert"));

/** Before, after, what follows from it, and who starts what again. */
function planDetail({ change, was, will, restart, except }: Plan): string {
  return all(
    t("simpleSettings.fromTo", { was: isText(change, was), will: isText(change, will) }),
    change.kind !== "language" && change.kind !== "look" && t(`simpleSettings.why.${change.kind}.${will}` as Key, nameOf(change)),
    except.length > 0 && t("simpleSettings.exceptStays", { names: except.join(", ") }),
    was === "own" && t("simpleSettings.replacesOwn"),
    change.kind === "channel" && change.on && t("simpleSettings.startsChannel"),
    restart !== null && t("simpleSettings.restart"),
    restart !== null && restart.ms !== null && t("simpleSettings.restartTook", { n: Math.max(1, Math.round(restart.ms / 1000)) }),
  );
}

function doneText({ plan, effect }: Done): string {
  const { change } = plan;
  if (effect === "settled") return brings("done", plan);
  if (change.kind !== "channel") return t("simpleSettings.done.starting");
  return t(effect === "starting" ? "simpleSettings.done.connecting" : "simpleSettings.done.trouble", nameOf(change));
}

function unclear(reading: Exclude<Reading, { is: "change" }>): SentenceProps {
  if (reading.is === "later") return { text: t("simpleSettings.later"), detail: nothing() };
  if (reading.is === "loosen") return { text: t("simpleSettings.loosen"), detail: nothing(), actions: expert("/settings/privacy?focus=privacy.localOnly") };
  const areas = reading.areas.map(areaById).filter((a) => a !== undefined);
  const text = t(`simpleSettings.unclear.${reading.why}`);
  if (areas.length === 0) return { text, detail: nothing() };
  return { text, detail: all(nothing(), t("simpleSettings.unclear.here")), actions: areas.map((a) => h(Button, { key: a.id, size: "s", href: areaPath(a.id) }, t(a.label))) };
}

function refused(why: Refusal, change: Change, except: readonly string[] = []): SentenceProps {
  const text = t(`simpleSettings.refused.${why}`, { ...nameOf(change), names: except.join(", ") });
  switch (why) {
    case "forbidden": return { text, detail: all(t("simpleSettings.refused.forbiddenWho"), nothing()) };
    case "setup": return { text, detail: all(t("simpleSettings.refused.setupHow"), nothing()), actions: expert("/switchboard") };
    case "cloudMemory": return { text, detail: all(t("simpleSettings.refused.cloudMemoryHow"), nothing()), actions: expert("/settings/memory") };
    case "tuned": return { text, detail: nothing(), actions: expert("/settings/memory") };
    // There is no switch for one agent in the web interface; the handbook says how it is done.
    case "except": return { text, detail: nothing(), actions: h(Button, { size: "s", href: `/help/${lang.value === "de" ? "datenschutz" : "privacy"}` }, t("simpleSettings.handbook")) };
    default: return { text, detail: nothing() };
  }
}

function failed({ why, plan, undo }: Extract<Slot, { at: "failed" }>, desk: Desk): SentenceProps {
  if (why === "unknown") return { tone: "warn", text: t("simpleSettings.failed.unknown"), actions: small("simpleSettings.check", desk.again) };
  if (why === "changed") {
    if (undo !== null) return { tone: "warn", text: t("simpleSettings.failed.undoChanged"), detail: nothing() };
    return { tone: "warn", text: t("simpleSettings.failed.changed"), detail: nothing(), actions: small("simpleSettings.again", desk.again) };
  }
  const more = undo !== null ? { actions: small("simpleSettings.undo", desk.undo) } : why === "failed" || why === "busy" ? { actions: small("simple.retry", desk.again) } : {};
  return { ...refused(why, plan.change), tone: why === "failed" ? "bad" : "warn", ...more };
}

function saying(slot: Slot, desk: Desk): SentenceProps | null {
  switch (slot.at) {
    case "empty": return null;
    case "looking": return { text: t("simpleSettings.looking") };
    case "unclear": return unclear(slot.reading);
    case "refused": return refused(slot.why, slot.change, slot.except);
    case "failed": return failed(slot, desk);
    case "undone": return { tone: "good", text: t("simpleSettings.undone") };
    case "plan": case "writing": {
      const { plan } = slot, writing = slot.at === "writing";
      return {
        tone: "dark", detail: planDetail(plan),
        text: writing && plan.restart !== null ? t("simpleSettings.restarting") : t("simpleSettings.plan", { will: brings("will", plan) }),
        actions: [
          h(Button, { key: "no", busy: writing, onClick: desk.no }, t("simpleSettings.no")),
          h(Button, { key: "yes", kind: "primary", busy: writing, onClick: desk.yes }, t(writing ? "simple.working" : "simpleSettings.yes")),
        ],
      };
    }
    case "done": case "undoing": {
      const { done } = slot, undoing = slot.at === "undoing", restarts = done.plan.restart !== null;
      const detail = all(restarts && done.effect === "settled" && t("simpleSettings.done.restarted"), restarts && t("simpleSettings.undoRestarts"));
      return {
        tone: done.effect === "settled" ? "good" : "warn", text: undoing && restarts ? t("simpleSettings.restarting") : doneText(done), ...(detail === "" ? {} : { detail }),
        actions: small(undoing ? "simple.working" : "simpleSettings.undo", desk.undo, undoing),
      };
    }
  }
}

export type AskBarProps = {
  desk: Desk;
  /** Sentences this person can say here and now. */
  examples: readonly string[];
};

export function AskBar({ desk, examples }: AskBarProps): View {
  const [text, setText] = useState("");
  const input = useRef<HTMLInputElement>(null);
  const shown = useRef<HTMLDivElement>(null);
  const opener = useRef<HTMLElement | null>(null);
  const before = useRef<Slot["at"]>("empty");
  const { slot } = desk;
  const { at } = slot;

  // The preview and what became of it take the focus: nobody confirms with a second Enter, everybody hears it, and on a phone it comes into
  // view. After "not now" the focus goes back to where the request came from. While a sentence is not understood the cursor stays in the field.
  useLayoutEffect(() => {
    const was = before.current, here = document.activeElement;
    before.current = at;
    if (was === at) return;
    if (at === "looking") opener.current = here instanceof HTMLElement && here !== document.body ? here : null;
    if (at === "done" || at === "undone") setText("");
    if (at === "empty") {
      if (was === "plan") (opener.current?.isConnected ? opener.current : input.current)?.focus();
    } else if (at === "plan" || at === "done" || at === "undone" || at === "failed" || (at === "refused" && here !== input.current)) shown.current?.focus();
  }, [at]);

  const idle = (at === "empty" || at === "unclear" || at === "refused" || at === "undone") && examples.length > 0;
  // Not understood, and no word in it leads anywhere: what can be said is the answer, so it stands in the line with the suggestions.
  const lost = idle && slot.at === "unclear" && slot.reading.is === "unclear" && slot.reading.areas.length === 0 ? slot.reading.why : null;
  const props = lost === null ? saying(slot, desk) : null;
  return h("div", { class: "settings-ask" },
    h("form", { class: "settings-field", onSubmit: (e: Event) => { e.preventDefault(); desk.say(text); } },
      h("span", { class: "settings-spark" }, glyph("spark", 26, 2)),
      h("input", {
        ref: input, type: "text", class: "settings-input", "aria-label": t("simpleSettings.ask"), placeholder: t("simpleSettings.ask"), autocomplete: "off", enterkeyhint: "go", value: text,
        onInput: (e: Event) => { setText((e.target as HTMLInputElement).value); desk.settle(); },
      }),
      h(Button, { kind: "primary", submit: true, busy: desk.busy }, t("simpleSettings.go"))),
    h("div", {
      ref: shown, class: "settings-shown", tabIndex: -1, role: "status",
      onKeyDown: (e: KeyboardEvent) => { if (e.key === "Escape" && at === "plan") { e.stopPropagation(); desk.no(); } },
    }, props === null ? null : h("div", { key: at === "writing" ? "plan" : at === "undoing" ? "done" : at, class: "settings-in" }, h(Sentence, props))),
    idle ? h("div", { class: "settings-examples", ...(lost === null ? {} : { "data-lost": "true" }) },
      h("span", { role: "status" }, lost === null ? t("simpleSettings.forExample") : all(t(`simpleSettings.unclear.${lost}`), t("simpleSettings.unclear.example"))),
      examples.map((x) => h("button", { key: x, type: "button", class: "settings-example", onClick: () => { setText(x); desk.say(x); } }, x))) : null);
}
