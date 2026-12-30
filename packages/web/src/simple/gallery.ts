// Development and test fixture (gallery builds only, see ../nav.ts): every building block of the simple view in the simple frame, to look at in
// both themes and at every width, and to test on its own (test/simple-ui.test.ts). The example sentences are those of the canvas.
import { h } from "preact";
import { useState } from "preact/hooks";
import { Tabs } from "../components/tabs.ts";
import type { View } from "../view.ts";
import type { SimplePageProps } from "./registry.ts";
import { AllDone, Ask, Avatar, Button, Choice, Details, Empty, Failed, Panel, Row, Sentence, SimplePage, Switch, Waiting, type AskResult } from "./ui/index.ts";
import "./simple-gallery.css";

type Look = "calm" | "funny" | "direct" | "curious";
type Think = "claude" | "gpt" | "own";

export function SimpleGallery({ sub }: SimplePageProps): View {
  const [asking, setAsking] = useState(false);
  const [fail, setFail] = useState(false);
  const [calls, setCalls] = useState(0);
  const [on, setOn] = useState(true);
  const [look, setLook] = useState<Look>("calm");
  const [think, setThink] = useState<Think>("claude");
  const [tab, setTab] = useState("list");
  if (sub === "boom") throw new Error("simple gallery boom");
  return h(SimplePage, { over: "Guten Morgen", title: "Forge braucht dich.", lead: "Sonst läuft alles.", size: "big", expert: { href: "/gallery", about: "Bausteinen" } },
    h(Sentence, {
      label: "Frage von Forge", lead: h(Avatar, { id: "forge", name: "Forge", waiting: true }), text: "Forge möchte die Tests starten.", detail: ["Bleibt im eigenen Arbeitsordner. ", h("a", { href: "#/simple/approvals" }, "Mehr dazu")],
      actions: [h(Button, { key: "n" }, "Ablehnen"), h(Button, { key: "y", kind: "primary" }, "Erlauben")],
    }),
    h(Sentence, { tone: "good", text: "Erledigt. Bernd ist nachts still.", actions: h(Button, { size: "s" }, "Rückgängig") }),
    h(Sentence, { tone: "warn", text: "PLUR1BUS versucht es weiter. Meist hilft es, dich neu anzumelden.", actions: h(Button, { kind: "primary" }, "Neu anmelden") }),
    h(Sentence, { tone: "bad", text: "Das hat nicht geklappt. Es wurde nichts geändert." }),
    h(Sentence, { tone: "dark", text: "Bernd meldet sich zwischen 23 und 7 Uhr nicht von selbst.", detail: "Schreibst du ihm, antwortet er.", actions: [h(Button, { key: "n" }, "Lieber nicht"), h(Button, { key: "y", kind: "primary" }, "So machen")] }),
    h("div", { class: "gallery-faces" }, ["bernd", "forge", "atlas", "quill", "sentinel"].map((id) => h(Avatar, { key: id, id, name: id, size: "m" }))),
    h(Panel, { title: "Karte mit Zeilen", rows: true },
      h(Row, { title: "Neues merken", detail: "Aus deinen Gesprächen, ohne dass du etwas tun musst." }, h(Switch, { label: "Neues merken", on, onChange: setOn })),
      h(Row, { title: "Denkt mit", detail: "Mit deinem Claude-Abo." }, h(Choice<Think>, { label: "Denkt mit", value: think, onChange: setThink, options: [{ value: "claude", text: "Claude" }, { value: "gpt", text: "ChatGPT" }, { value: "own", text: "Dieser Rechner" }] })),
      h(Row, { title: "Jonas", detail: "Darf mit Bernd chatten.", lead: h(Avatar, { id: "jonas", name: "Jonas", size: "xs" }) }, h(Button, { size: "s", label: "Ändern: Jonas" }, "Ändern"))),
    h(Panel, { title: "Karte mit Inhalt" }, h(Choice<Look>, { label: "Charakter", look: "chips", value: look, onChange: setLook, options: [{ value: "calm", text: "Ruhig" }, { value: "funny", text: "Witzig" }, { value: "direct", text: "Direkt" }, { value: "curious", text: "Neugierig" }] })),
    h(Panel, { title: "Rückfrage" },
      h("p", { id: "calls" }, `Vergessen: ${calls}`),
      h("div", { class: "s-actions" }, h(Button, { size: "s", onClick: () => { setFail(false); setAsking(true); } }, "Vergessen"), h(Button, { size: "s", onClick: () => { setFail(true); setAsking(true); } }, "Vergessen mit Fehler")),
      asking ? h(Ask, {
        question: "Wirklich vergessen?", detail: "Das lässt sich nicht rückgängig machen.", yes: "Vergessen", no: "Behalten", danger: true, onNo: () => { setAsking(false); },
        onYes: async (): Promise<AskResult> => {
          await new Promise((r) => setTimeout(r, 150));
          setCalls((n) => n + 1);
          if (fail) return { ok: false, message: "Das hat nicht geklappt. Es wurde nichts geändert." };
          setAsking(false);
          return { ok: true };
        },
      }) : null),
    h(Panel, { title: "Technisches" }, h(Details, { items: [{ label: "Recht", value: "shell.exec" }, { label: "Befehl", value: "pnpm -r --filter @plur1bus/core test" }] })),
    h("div", { class: "s-tabs" }, h(Tabs, { label: "Ansichten", selected: tab, onSelect: setTab, tabs: [{ id: "list", label: "Erinnerungen", panel: h("p", null, "Liste") }, { id: "review", label: "Zu klären", panel: h("p", null, "Fragen") }, { id: "dreams", label: "Träume", panel: h("p", null, "Träume") }] })),
    h(Panel, {}, h(Waiting, {})),
    h(Panel, {}, h(Empty, { title: "Dazu weiß niemand etwas.", text: "Versuch es mit einem anderen Wort.", icon: "search" })),
    h(Panel, {}, h(Failed, { failure: { kind: "error", message: "" }, onRetry: () => { setCalls(0); } })),
    h(Panel, {}, h(Failed, { failure: { kind: "forbidden", message: "" } })),
    h(Panel, {}, h(Failed, { failure: { kind: "unavailable", message: "" } })),
    h(Panel, {}, h(AllDone, { title: "Fertig.", text: "Niemand wartet mehr auf dich." }, h(Button, { kind: "primary", href: "/simple/today" }, "Zurück zu Heute"))));
}
