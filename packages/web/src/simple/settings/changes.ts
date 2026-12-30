// What the simple settings may change. This list is closed: a sentence, a switch and the memory dial all become one of these changes, and
// ./desk.ts writes nothing else. What would loosen a limit (letting models in the cloud back in, opening the network, a standing permission)
// is not in it and stays in expert mode. test/simple-settings.test.ts holds the list against the configuration schema.
import type { LangPref } from "../../i18n.ts";
import { ROLE_PRESETS, roleIn, type RolePreset } from "../../pages/common/load.ts";
import type { ThemePref } from "../../theme.ts";
import { STAGES, type StageId } from "./dial.ts";

export type Change =
  | { kind: "language"; to: LangPref }
  | { kind: "look"; to: ThemePref }
  | { kind: "agent"; id: string; name: string; to: "paused" | "working" }
  /** Only on. Off would let models in the cloud back in. */
  | { kind: "localOnly" }
  | { kind: "recall"; to: StageId }
  /** `on` is offered for a channel that was set up before; who may write there stays as it is. */
  | { kind: "channel"; id: string; name: string; on: boolean };

const ADMINS: readonly RolePreset[] = ["owner", "admin"];

/** Who may make a change (docs/rbac.md). A hint for what to offer: the server decides, and its refusal is shown. */
const WHO: Readonly<Record<Change["kind"], readonly RolePreset[]>> = {
  language: ROLE_PRESETS, look: ROLE_PRESETS, // kept in this browser
  agent: ["owner", "admin", "operator"],
  localOnly: ADMINS, recall: ADMINS, channel: ADMINS,
};
export const mayChange = (role: string | undefined, kind: Change["kind"]): boolean => roleIn(role, WHO[kind]);
/** Who may read the configuration in the browser at all. */
export const mayReadConfig = (role: string | undefined): boolean => roleIn(role, ADMINS);

export type Setting = { key: string; value: unknown };

/** The configuration keys this page writes, with the only values it writes. Taking a change back writes the values from before to the same keys. */
export function settingsOf(change: { kind: "localOnly" } | { kind: "recall"; to: StageId }): Setting[] {
  if (change.kind === "localOnly") return [{ key: "privacy.localOnly", value: true }];
  return Object.entries(STAGES[change.to]).map(([key, value]) => ({ key, value }));
}
