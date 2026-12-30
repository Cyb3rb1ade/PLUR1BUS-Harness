// "What may it do?" in everyday words, showing what the core really does for this person: the defaults of the permission table
// (packages/core/src/policy/capabilities.ts) widened by the grants that exist. The page never widens anything; it can only take a
// grant back. Running programs and sending messages as you are widened in expert mode only.
import { h } from "preact";
import { useEffect, useState } from "preact/hooks";
import { t, type Key } from "../../i18n.ts";
import { failureOf, useLoad } from "../../pages/common/load.ts";
import type { View } from "../../view.ts";
import { Ask, type AskResult, Button, type DetailItem, Failed, glyph, Panel, Row, Waiting } from "../ui/index.ts";
import { readGrants, revokeGrants, type Grant } from "./data.ts";

/** How far the widest of these grants reaches. */
function reach(grants: readonly Grant[]): Key {
  const standing = grants.filter((g) => g.scope === "always" && g.jobId === "");
  if (standing.some((g) => g.kind !== "path")) return "simpleAgents.is.always";
  if (standing.length > 0) return "simpleAgents.is.folders";
  if (grants.some((g) => g.scope === "session")) return "simpleAgents.is.session";
  if (grants.some((g) => g.scope === "task")) return "simpleAgents.is.task";
  return "simpleAgents.is.job";
}

const OTHER: Record<string, Key> = {
  "fs.read": "simpleAgents.cap.read", "fs.write": "simpleAgents.cap.write", "fs.delete": "simpleAgents.cap.delete",
  "apps.launch": "simpleAgents.cap.apps", "clipboard.read": "simpleAgents.cap.clipboard", "net.submit": "simpleAgents.cap.submit",
  "net.publish": "simpleAgents.cap.publish", "screen.capture": "simpleAgents.cap.screen", "ui.control": "simpleAgents.cap.ui",
  "memory.jobs.run": "simpleAgents.cap.jobs",
};

const fixed = (text: Key): View => h("span", { class: "agents-fixed" }, glyph("lock", 17), t(text));

export function Permissions({ agentId, name, onDetails }: { agentId: string; name: string; onDetails: (items: readonly DetailItem[]) => void }): View {
  const { state, reload } = useLoad((signal) => readGrants(agentId, signal), [agentId]);
  const [asking, setAsking] = useState("");
  const title = t("simpleAgents.may", { name });
  // The page has one place for technical facts; the grants are named there.
  useEffect(() => {
    if (state.status !== "ok") return;
    onDetails(state.data.map((g) => ({ label: g.capability, value: [g.scope, g.path, g.id].filter((x) => x !== "").join(" · ") })));
  }, [state]);
  if (state.status === "loading") return h(Panel, { title }, h(Waiting, {}));
  // Without the grants the page does not know what is allowed, so it claims nothing.
  if (state.status === "fail") return h(Panel, { title }, h(Failed, { failure: state.failure, onRetry: reload }));
  const grants = state.data;
  const of = (capability: string): Grant[] => grants.filter((g) => g.capability === capability);

  const question = (key: string, label: string, list: readonly Grant[]): View => h("div", { key, class: "agents-asking" }, h(Ask, {
    question: t("simpleAgents.revoke.ask", { what: label }),
    detail: t("simpleAgents.revoke.detail"),
    yes: t("simpleAgents.revoke"),
    onNo: () => { setAsking(""); },
    onYes: async (): Promise<AskResult> => {
      try { await revokeGrants(list); }
      catch (e) {
        reload();
        return { ok: false, message: t(failureOf(e).kind === "forbidden" ? "simpleAgents.err.forbidden" : "simpleAgents.err.revoke") };
      }
      setAsking(""); reload();
      return { ok: true };
    },
  }));
  const back = (key: string, label: string): View => h(Button, { size: "s", label: t("simpleAgents.revoke.named", { what: label }), onClick: () => { setAsking(key); } }, t("simpleAgents.revoke"));

  /** A right that asks by default. */
  const asks = (capability: string, label: Key, how: Key): View => {
    const list = of(capability);
    if (asking === capability && list.length > 0) return question(capability, t(label), list);
    if (list.length === 0) {
      return h(Row, { key: capability, title: t(label), detail: h("span", null, t(how), " ", h("a", { class: "agents-link", href: "#/approvals" }, t("simpleAgents.expert"))) }, fixed("simpleAgents.is.asks"));
    }
    return h(Row, { key: capability, title: t(label), detail: h("span", { class: "agents-wider" }, `${t(reach(list))}. ${t("simpleAgents.wider")}`) }, back(capability, t(label)));
  };

  const others = [...new Set(grants.map((g) => g.capability))].filter((c) => c !== "shell.exec" && c !== "comm.send");

  return h("div", { class: "agents-rights" },
    h(Panel, { title, rows: true },
      h(Row, { title: t("simpleAgents.right.folder") }, fixed("simpleAgents.is.always")),
      h(Row, { title: t("simpleAgents.right.web") }, fixed("simpleAgents.is.always")),
      asks("shell.exec", "simpleAgents.right.programs", "simpleAgents.how.programs"),
      asks("comm.send", "simpleAgents.right.send", "simpleAgents.how.send"),
      h(Row, { title: t("simpleAgents.right.install") }, fixed("simpleAgents.is.everyTime")),
      h(Row, { title: t("simpleAgents.right.password") }, fixed("simpleAgents.is.never"))),
    others.length === 0 ? null : h(Panel, { title: t("simpleAgents.also"), rows: true },
      others.map((c) => {
        const list = of(c);
        const label = t(OTHER[c] ?? "simpleAgents.cap.other");
        if (asking === c) return question(c, label, list);
        // Background work on the memory is set up by the core itself; taking it away is a matter for expert mode.
        return h(Row, { key: c, title: label, detail: h("span", { class: "agents-wider" }, t(reach(list))) }, c === "memory.jobs.run" ? undefined : back(c, label));
      })),
    h("p", { class: "agents-note" }, t("simpleAgents.may.yours")));
}
