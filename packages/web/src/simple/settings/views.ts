// What stands in each of the seven areas. Only what the browser may ask for is shown (./data.ts); a line whose source is refused or missing is
// left out. A control only asks for a change (`desk.propose`), so everything goes through the same preview; language and appearance, which
// belong to this browser alone, change at once. Where something is changed in expert mode, the line leads there.
import { h, type ComponentChildren } from "preact";
import { useRef } from "preact/hooks";
import { lang, langPref, setLangPref, t, type Key, type LangPref } from "../../i18n.ts";
import { roleIn, useLoad, type Failure } from "../../pages/common/load.ts";
import { signOut } from "../../session.ts";
import { setThemePref, themePref, type ThemePref } from "../../theme.ts";
import type { View } from "../../view.ts";
import { simplePath } from "../nav.ts";
import { Avatar, Button, Choice, Failed, Panel, Row, Switch, Waiting } from "../ui/index.ts";
import type { AreaId } from "./areas.ts";
import { mayChange } from "./changes.ts";
import { got, gotIf, localRule, mayRead, readDevices, readModels, readPasskeys, readPeople, readPermissions, readSecrets, readUsage, thinkingWith, type Basics, type Channel, type Got, type LocalRule, type Model, type Person, type Usage } from "./data.ts";
import { Dial } from "./dial-view.ts";
import { dialState } from "./dial.ts";
import type { Desk } from "./use-desk.ts";

export type AreaProps = { data: Basics; role: string | undefined; desk: Desk; retry: () => void };

/** A button that leads somewhere; its name also says what it is about, because "Open" alone says too little. */
const lead = (text: Key, about: string, href: string): View => h(Button, { size: "s", href, label: `${t(text)}: ${about}` }, t(text));
const problem = (failure: Failure, retry: () => void): View => h(Panel, {}, h(Failed, { failure, onRetry: retry }));
const loading = (): View => h(Panel, {}, h(Waiting, {}));
const readOnly = (): View => h("p", { class: "settings-note" }, t("simpleSettings.readOnly"));
/** What a source has to say; null when there is nothing for this person or this version. An error is told, not hidden. */
const told = <T>(g: Got<T>, say: (data: T) => string): string | null => (g.ok ? say(g.data) : g.failure.kind === "error" ? t("simpleSettings.noAnswer") : null);
/** "iPhone, iPad und 2 weitere" */
const someOf = (names: readonly string[], n = 3): string =>
  (names.length <= n + 1 ? names.join(", ") : t("simpleSettings.devices.more", { names: names.slice(0, n).join(", "), n: names.length - n }));

function General(): View {
  return h(Panel, { rows: true },
    h(Row, { title: t("simpleSettings.language"), detail: t("simpleSettings.languageFor") },
      h(Choice<LangPref>, {
        label: t("simpleSettings.language"), value: langPref.value, onChange: setLangPref,
        options: [{ value: "system", text: t("simpleSettings.auto") }, { value: "de", text: t("lang.de") }, { value: "en", text: t("lang.en") }],
      })),
    h(Row, { title: t("simpleSettings.look"), detail: t("simpleSettings.lookAuto") },
      h(Choice<ThemePref>, {
        label: t("simpleSettings.look"), value: themePref.value, onChange: setThemePref,
        options: [{ value: "system", text: t("simpleSettings.auto") }, { value: "light", text: t("simpleSettings.light") }, { value: "dark", text: t("simpleSettings.dark") }],
      })),
    h(Row, { title: t("simpleSettings.signedIn"), detail: t("simpleSettings.signedInHere") },
      h(Button, { size: "s", onClick: () => { void signOut(); } }, t("simpleSettings.signOut"))));
}

/** Who may create an agent (docs/rbac.md). */
const CREATORS = ["owner", "admin"] as const;

function Agents({ data: { agents }, role, desk, retry }: AreaProps): View {
  if (!agents.ok) return problem(agents.failure, retry);
  const may = mayChange(role, "agent");
  return h("div", { class: "settings-stack" },
    h(Panel, { rows: true },
      agents.data.length === 0 ? h(Row, { title: t("simpleSettings.agents.none") }) : null,
      agents.data.map((a) => h(Row, { key: a.id, title: a.name, detail: a.paused ? t("simpleSettings.agents.paused") : a.about || t("simpleSettings.agents.ready"), lead: h(Avatar, { id: a.id, name: a.name, size: "xs" }) },
        may ? h(Switch, { label: a.name, on: !a.paused, busy: desk.busy, onChange: (on) => { desk.propose({ kind: "agent", id: a.id, name: a.name, to: on ? "working" : "paused" }); } }) : undefined)),
      roleIn(role, CREATORS) ? h(Row, { title: t("simpleSettings.agents.new"), detail: t("simpleSettings.agents.newHow") }, lead("simpleSettings.agents.create", t("simpleSettings.agents.new"), simplePath("agents", "new"))) : null),
    may ? null : readOnly());
}

const usageText = (u: Usage): string => ("percent" in u ? t("simpleSettings.models.usageShare", { percent: u.percent })
  : t("simpleSettings.models.usageFree", { tokens: new Intl.NumberFormat(lang.value, { notation: "compact", maximumFractionDigits: 1 }).format(u.tokens) }));

function modelsText(models: readonly Model[]): string {
  const [first] = models, names = (list: readonly Model[]): string => someOf(list.map((m) => m.name)), locked = models.filter((m) => m.locked);
  if (first === undefined) return t("simpleSettings.models.none");
  if (models.length === 1) return t(first.locked ? "simpleSettings.models.oneLocked" : "simpleSettings.models.one", { model: first.name });
  return `${t("simpleSettings.models.many", { models: names(models) })}${locked.length === 0 ? "" : ` ${t("simpleSettings.models.locked", { models: names(locked) })}`}`;
}

const localText = ({ on, except }: LocalRule): string =>
  t(on ? (except.length === 0 ? "simpleSettings.models.localOn" : "simpleSettings.models.localOnExcept") : except.length === 0 ? "simpleSettings.models.localOff" : "simpleSettings.models.localOffExcept", { names: except.join(", ") });

function Models({ data: { config, agents }, role, desk, retry }: AreaProps): View {
  // Asked again with every new configuration, because a model can be closed by a change. What is shown stays until the answer is there.
  const asked = useRef({ config, times: 0 });
  if (asked.current.config !== config) asked.current = { config, times: asked.current.times + 1 };
  const more = useLoad(async (signal) => {
    const [models, usage] = await Promise.all([gotIf(role, "models", () => readModels(signal)), gotIf(role, "usage", () => readUsage(signal))]);
    return { models, usage };
  }, [], asked.current.times);
  if (!config.ok) return problem(config.failure, retry);
  if (more.state.status !== "ok") return loading();
  const { models, usage } = more.state.data, { value } = config.data;
  const rule = localRule(value, agents.ok ? agents.data : null), local = t("simpleSettings.models.local"), used = told(usage, usageText);
  return h(Panel, { rows: true },
    h(Row, { title: t("simpleSettings.models.think"), detail: modelsText(thinkingWith(value, agents.ok ? agents.data : [], models.ok ? models.data : new Map())) }),
    rule.on === undefined ? null : h(Row, { title: local, detail: localText(rule) },
      rule.on ? lead("simple.openExpert", local, "/settings/privacy?focus=privacy.localOnly")
        : h(Switch, { label: local, on: false, busy: desk.busy, onChange: () => { desk.propose({ kind: "localOnly" }); } })),
    used === null ? null : h(Row, { title: t("simpleSettings.models.usage"), detail: used },
      lead(usage.ok && "percent" in usage.data ? "simpleSettings.models.usageChange" : "simpleSettings.models.usageSet", t("simpleSettings.models.usage"), "/usage")));
}

function Memory({ data: { config }, desk, retry }: AreaProps): View {
  const kept = h(Panel, { rows: true }, h(Row, { title: t("simpleSettings.kept"), detail: t("simpleSettings.keptText") }, lead("simpleSettings.open", t("nav.memoriesShort"), simplePath("memories"))));
  if (!config.ok) return h("div", { class: "settings-stack" }, problem(config.failure, retry), kept);
  return h("div", { class: "settings-stack" }, h(Dial, { state: dialState(config.data.value), busy: desk.busy, onChoose: (to) => { desk.propose({ kind: "recall", to }); } }), kept);
}

function channelText(c: Channel): Key {
  if (!c.on) return "simpleSettings.channel.off";
  if (c.state === "running") return c.health === "failing" ? "simpleSettings.channel.failing" : "simpleSettings.channel.running";
  return ["stopped", "waiting", "starting", "backoff"].includes(c.state) ? "simpleSettings.channel.starting" : "simpleSettings.channel.trouble";
}

function Channels({ data: { channels }, desk, retry }: AreaProps): View {
  if (!channels.ok) return problem(channels.failure, retry);
  // Only what was set up before can be switched on here; the others are set up in expert mode.
  const known = channels.data.filter((c) => c.on || c.ready), rest = channels.data.filter((c) => !c.on && !c.ready);
  return h(Panel, { rows: true },
    known.length === 0 ? h(Row, { title: t("simpleSettings.channel.none") }) : null,
    known.map((c) => h(Row, { key: c.id, title: c.name, detail: t(channelText(c)) },
      h(Switch, { label: c.name, on: c.on, busy: desk.busy, onChange: (on) => { desk.propose({ kind: "channel", id: c.id, name: c.name, on }); } }))),
    h(Row, { title: t("simpleSettings.channel.more"), ...(rest.length === 0 ? {} : { detail: someOf(rest.map((c) => c.name), 4) }) },
      lead("simpleSettings.channel.connect", t("simpleSettings.channel.more"), "/switchboard")));
}

const ROLES: readonly string[] = ["owner", "admin", "operator", "member", "viewer"];
const roleText = (p: Person): string => t(p.blocked ? "simpleSettings.role.blocked" : ROLES.includes(p.role) ? (`simpleSettings.role.${p.role}` as Key) : "simpleSettings.role.other");
const PEOPLE_SHOWN = 8;

function People({ role }: AreaProps): View {
  const { state, reload } = useLoad(async (signal) => {
    const [people, devices] = await Promise.all([gotIf(role, "people", () => readPeople(signal)), got(readDevices(signal))]);
    return { people, devices };
  }, [role]);
  if (state.status !== "ok") return state.status === "fail" ? problem(state.failure, reload) : loading();
  const { people, devices } = state.data;
  if (!people.ok && people.failure.kind === "error" && !devices.ok) return problem(people.failure, reload);
  const have = told(devices, (names) => (names.length === 0 ? t("simpleSettings.devices.none") : someOf(names)));
  const list = people.ok ? people.data : [], title = t("simpleSettings.devices");
  return h("div", { class: "settings-stack" },
    people.ok ? h(Panel, { rows: true },
      list.slice(0, PEOPLE_SHOWN).map((p) => h(Row, { key: p.id, title: p.name, detail: roleText(p), lead: h(Avatar, { id: p.id, name: p.name, size: "xs" }) }, lead("simpleSettings.people.change", p.name, "/settings/users"))),
      list.length > PEOPLE_SHOWN ? h(Row, { title: t("simpleSettings.people.more", { n: list.length - PEOPLE_SHOWN }) }, lead("simpleSettings.open", t("simpleSettings.people"), "/settings/users")) : null,
      h(Row, { title: t("simpleSettings.people.invite"), detail: t("simpleSettings.people.inviteHow") }, lead("simpleSettings.people.inviteGo", t("simpleSettings.people.invite"), "/settings/users"))) : null,
    have === null ? null : h(Panel, { rows: true }, h(Row, { title, detail: have }, lead("simpleSettings.open", title, "/settings/devices"))),
    mayRead(role, "people") ? null : readOnly());
}

function Security({ role }: AreaProps): View {
  const { state, reload } = useLoad(async (signal) => {
    const [permissions, passkeys, secrets] = await Promise.all([
      gotIf(role, "permissions", () => readPermissions(signal)), got(readPasskeys(signal)), gotIf(role, "secrets", () => readSecrets(signal)),
    ]);
    return { permissions, passkeys, secrets };
  }, [role]);
  if (state.status !== "ok") return state.status === "fail" ? problem(state.failure, reload) : loading();
  const { permissions, passkeys, secrets } = state.data;
  const row = (title: Key, text: string | null, button: Key, href: string): View | null => (text === null ? null : h(Row, { title: t(title), detail: text }, lead(button, t(title), href)));
  const rows = [
    row("simpleSettings.may", told(permissions, ({ n, more }) => t(more ? "simpleSettings.may.more" : n === 0 ? "simpleSettings.may.none" : n === 1 ? "simpleSettings.may.one" : "simpleSettings.may.many", { n })), "simpleSettings.may.review", "/approvals"),
    row("simpleSettings.passkey", told(passkeys, (names) => (names.length === 0 ? t("simpleSettings.passkey.none") : t("simpleSettings.passkey.on", { names: someOf(names) }))),
      passkeys.ok && passkeys.data.length === 0 ? "simpleSettings.passkey.setup" : "simpleSettings.passkey.manage", "/settings/security"),
    row("simpleSettings.keys", told(secrets, ({ n, keychain }) => t(n === 0 ? "simpleSettings.keys.none" : keychain ? "simpleSettings.keys.keychain" : "simpleSettings.keys.stored", { n })), "simpleSettings.open", "/settings/secrets"),
  ].filter((r) => r !== null);
  return rows.length === 0 ? problem({ kind: "forbidden", message: "" }, reload) : h(Panel, { rows: true }, rows);
}

const VIEWS: Readonly<Record<AreaId, (props: AreaProps) => View>> = { general: General, agents: Agents, models: Models, memory: Memory, channels: Channels, people: People, security: Security };

export function AreaView({ id, data, ...rest }: Omit<AreaProps, "data"> & { id: AreaId; data: Basics | null }): ComponentChildren {
  // The general settings belong to this browser and need no answer.
  if (data === null) return id === "general" ? h(General, {}) : loading();
  return h(VIEWS[id], { key: id, data, ...rest });
}
