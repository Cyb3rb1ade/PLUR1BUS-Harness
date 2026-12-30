// A new chat: with whom, whether it is to be remembered, and the first words. The chat comes into being with the first message, so looking at
// this page leaves nothing behind. Whether it is remembered is part of the address: it survives a sign-in in between and the way back.
import { h } from "preact";
import { useLayoutEffect, useRef, useState } from "preact/hooks";
import { getApi } from "../../api/shared.ts";
import { getChatApi } from "../../pages/chat/api.ts";
import { refreshList } from "../../pages/chat/store.ts";
import { t } from "../../i18n.ts";
import { navigate } from "../../router.ts";
import type { View } from "../../view.ts";
import { simplePath } from "../nav.ts";
import { Avatar, Button, Empty, glyph, LanguageToggle, Row, Switch, Waiting } from "../ui/index.ts";
import { Unloaded } from "./away.ts";
import { failed, moveDraft, sending, taken } from "./drafts.ts";
import { Head } from "./head.ts";
import { carryProblem, chatPath } from "./line.ts";
import { agents, nameOf, refreshAgents } from "./people.ts";
import { NEW, QUIET } from "./talk.ts";
import { titleFrom } from "./turns.ts";
import { Problem, Write } from "./write.ts";

export function Pick({ narrow }: { narrow: boolean }): View {
  const [quiet, setQuiet] = useState(false);
  const state = agents.value;
  const title = t("simpleChat.quiet.switch");
  return h("div", { class: "chat-s-start" },
    narrow ? h("a", { class: "chat-s-home", href: `#${simplePath("chat")}` }, glyph("back", 20, 2.2), t("simpleChat.title")) : h("div", { class: "chat-s-corner" }, h(LanguageToggle, {})),
    h("div", { class: "chat-s-pick" },
      h(narrow ? "h1" : "h2", { tabIndex: -1 }, t("simpleChat.pick.title")),
      state.status === "loading" ? h(Waiting, {})
        : state.status === "fail" ? h(Unloaded, { failure: state.failure, again: () => { void refreshAgents(); } })
          : state.agents.length === 0 ? h(Empty, { title: t("simpleChat.pick.none"), icon: "agents" }, h(Button, { kind: "primary", href: simplePath("agents") }, t("simpleChat.pick.agents")))
            : [
              h("ul", { key: "who", class: "chat-s-people" }, state.agents.map((a) => {
                const name = nameOf(a.id), face = h(Avatar, { id: a.id, name });
                return h("li", { key: a.id }, a.paused
                  ? h("div", { class: "chat-s-person", "data-away": "true" }, face, h("span", null, h("strong", null, name), h("small", null, t("simpleChat.pick.paused"))))
                  : h("a", { class: "chat-s-person", href: `#${simplePath("chat", NEW, a.id, ...(quiet ? [QUIET] : []))}` }, face, h("span", null, h("strong", null, name)), glyph("next", 21, 2.2)));
              })),
              h("div", { key: "quiet", class: "chat-s-choice" }, h(Row, { title, detail: t("simpleChat.quiet.detail"), lead: glyph("lock", 26) }, h(Switch, { label: title, on: quiet, onChange: setQuiet })))]));
}

const IDEAS = ["simpleChat.idea.can", "simpleChat.idea.who", "simpleChat.idea.plan"] as const;

export function Begin({ agentId, quiet, narrow }: { agentId: string; quiet: boolean; narrow: boolean }): View {
  const name = nameOf(agentId);
  const box = useRef<HTMLTextAreaElement>(null);
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<{ error: unknown } | null>(null);
  const [kept, setKept] = useState(false);
  const lock = useRef(false);
  // As in a chat: with a keyboard the cursor waits in the box, on a phone the keyboard would cover the page.
  useLayoutEffect(() => { if (!narrow) box.current?.focus(); }, []);

  const begin = async (text: string): Promise<void> => {
    if (lock.current) return;
    lock.current = true;
    setBusy(true); setProblem(null); setKept(false);
    sending(NEW, text);
    const chat = getChatApi(), title = titleFrom(text);
    try {
      const { session: { id, memoryMode } } = await chat.rpc("session.create", { agentId, kind: "direct", memoryMode: quiet ? "incognito" : "remember", ...(quiet ? {} : { title }) });
      if (quiet) {
        // Not a word goes out before the server has confirmed that it will not be remembered; the title is made of the words, so it comes after that.
        if (memoryMode !== "incognito") { failed(NEW); setKept(true); return; }
        await getApi().patch(chatPath(id), { title }).catch(() => {});
      }
      // The chat exists from here on. What is in the box goes along and leaves it only when it has arrived.
      moveDraft(NEW, id);
      sending(id, text);
      try { await chat.rpc("session.submit", { sessionId: id, text }); taken(id); } catch (error) { failed(id); carryProblem(id, error); }
      void refreshList(true);
      navigate(simplePath("chat", id), { replace: true });
    } catch (error) {
      failed(NEW);
      setProblem({ error });
    } finally {
      lock.current = false;
      setBusy(false);
    }
  };

  return h("div", { class: "chat-s-talk" },
    h(Head, { agentId, name, about: t("simpleChat.new"), quiet, ...(narrow ? { back: { href: simplePath("chat", NEW), label: t("simpleChat.pick.back") } } : {}) }),
    h("div", { class: "chat-s-begin" },
      h(Avatar, { id: agentId, name, size: "l" }),
      h("h2", null, t("simpleChat.begin.title")),
      quiet ? h("p", null, t("simpleChat.begin.quiet")) : null,
      h("div", { class: "chat-s-ideas" }, IDEAS.map((key) => h(Button, { key, busy, onClick: () => { void begin(t(key)); } }, t(key))))),
    kept ? h("p", { class: "chat-s-problem", role: "alert" }, t("simpleChat.problem.kept")) : null,
    problem === null ? null : h(Problem, { error: problem.error, name }),
    h(Write, { chat: NEW, name, box, busy, onSend: (text) => { void begin(text); } }));
}
