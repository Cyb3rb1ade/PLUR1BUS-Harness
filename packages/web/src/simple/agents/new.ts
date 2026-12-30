// A new agent in one step: a name, a job and a character. The id follows from the name; job and character become the persona,
// which `agent.create` accepts. One idempotency key per set of answers, so a double click or a retry creates it once.
import { h } from "preact";
import { useRef, useState } from "preact/hooks";
import { t, type Key } from "../../i18n.ts";
import type { View } from "../../view.ts";
import { simplePath } from "../nav.ts";
import { Avatar, Button, Choice, Details, SimplePage } from "../ui/index.ts";
import { createAgent, idFromName, NAME_MAX, type SimpleAgent } from "./data.ts";

const JOBS = ["day", "write", "look", "code"] as const;
const CHARS = ["calm", "funny", "direct", "curious"] as const;

type Props = { agents: readonly SimpleAgent[]; expert: { href: string; about: string }; reload: () => void };

const token = (): string => globalThis.crypto.randomUUID();

export function NewAgent({ agents, expert, reload }: Props): View {
  const spare = useRef(token().slice(0, 8)).current;
  const attempt = useRef({ key: token(), of: "" });
  const sending = useRef(false);
  const [name, setName] = useState("");
  const [job, setJob] = useState<(typeof JOBS)[number]>("day");
  const [character, setCharacter] = useState<(typeof CHARS)[number]>("calm");
  const [busy, setBusy] = useState(false);
  const [refused, setRefused] = useState<{ name: string; text: string; stays: boolean } | null>(null);
  const [made, setMade] = useState<{ id: string; name: string } | null>(null);

  if (made !== null) {
    return h(SimplePage, { expert },
      h("div", { class: "agents-hello", role: "status" },
        h(Avatar, { id: made.id, name: made.name, size: "xl" }),
        h("h1", { tabIndex: -1 }, t("simpleAgents.hello", { name: made.name })),
        h("p", { class: "agents-who" }, t("simpleAgents.hello.text")),
        h("div", { class: "s-actions" },
          h(Button, { href: simplePath("agents") }, t("simpleAgents.all")),
          h(Button, { kind: "primary", href: simplePath("agents", made.id) }, t("simpleAgents.hello.look")))));
  }

  const trimmed = name.trim().replace(/\s+/g, " ");
  const id = idFromName(trimmed, spare);
  const lower = trimmed.toLocaleLowerCase();
  const twin = trimmed === "" ? undefined : agents.find((a) => a.id === id || a.name.toLocaleLowerCase() === lower);
  const local = trimmed.length > NAME_MAX ? t("simpleAgents.err.long", { max: NAME_MAX })
    : twin ? t(twin.archived ? "simpleAgents.err.takenArchived" : "simpleAgents.err.taken", { name: twin.name }) : "";
  const server = refused !== null && refused.name === trimmed ? refused : null;
  const error = local || (server?.text ?? "");
  // A refusal that depends on the name stands until the name changes; anything else may be tried again.
  const blocked = trimmed === "" || local !== "" || server?.stays === true;

  const make = async (): Promise<void> => {
    if (blocked || sending.current) return;
    sending.current = true; setBusy(true); setRefused(null);
    const persona = `${t(`simpleAgents.job.${job}.me` as Key)} ${t(`simpleAgents.char.${character}.me` as Key)}`;
    const of = JSON.stringify([id, trimmed, persona]);
    if (attempt.current.of !== "" && attempt.current.of !== of) attempt.current.key = token();
    attempt.current.of = of;
    try {
      await createAgent({ id, name: trimmed, persona, idempotencyKey: attempt.current.key });
      setMade({ id, name: trimmed });
      reload();
    } catch (e) {
      const o = e as { errorCode?: unknown; kind?: unknown };
      const key: Key = o.errorCode === "E_AGENT_EXISTS" ? "simpleAgents.err.takenServer"
        : o.kind === "forbidden" ? "simpleAgents.err.forbidden"
          : o.kind === "unavailable" ? "simpleAgents.err.unavailable"
            : o.errorCode === "E_INVALID_PARAMS" || o.errorCode === "E_CONFIG_INVALID" ? "simpleAgents.err.invalid"
              : "simpleAgents.err.create";
      if (o.errorCode === "E_CONFLICT") attempt.current.key = token();
      setRefused({ name: trimmed, text: t(key), stays: key === "simpleAgents.err.takenServer" });
    }
    sending.current = false; setBusy(false);
  };

  return h(SimplePage, { back: { href: simplePath("agents"), label: t("simpleAgents.all") }, expert },
    h("form", { class: "agents-form", onSubmit: (e: Event) => { e.preventDefault(); void make(); } },
      h("span", { class: "agents-face" }, h(Avatar, { id, name: trimmed === "" ? "?" : trimmed, size: "l" })),
      h("h1", { tabIndex: -1 }, t("simpleAgents.who")),
      h("input", { class: "agents-input", type: "text", "aria-label": t("simpleAgents.name"), placeholder: t("simpleAgents.name"), autocomplete: "off", value: name, maxLength: 200,
        ...(error === "" ? {} : { "aria-invalid": true, "aria-describedby": "agents-name-error" }), onInput: (e: Event) => { setName((e.target as HTMLInputElement).value); setRefused(null); } }),
      error === "" ? null : h("p", { class: "agents-error", id: "agents-name-error", role: "alert" }, error),
      h("h2", null, t("simpleAgents.job")),
      h(Choice, { label: t("simpleAgents.job"), look: "chips", value: job, onChange: (v: string) => { setJob(v as (typeof JOBS)[number]); }, options: JOBS.map((v) => ({ value: v, text: t(`simpleAgents.job.${v}` as Key) })) }),
      h("h2", null, t("simpleAgents.character")),
      h(Choice, { label: t("simpleAgents.character"), look: "chips", value: character, onChange: (v: string) => { setCharacter(v as (typeof CHARS)[number]); }, options: CHARS.map((v) => ({ value: v, text: t(`simpleAgents.char.${v}` as Key) })) }),
      h(Button, { kind: "primary", size: "l", submit: true, busy, disabled: blocked }, busy ? t("simpleAgents.making") : t("simpleAgents.make")),
      trimmed === "" ? null : h(Details, { items: [{ label: t("simpleAgents.detail.id"), value: id }] })));
}
