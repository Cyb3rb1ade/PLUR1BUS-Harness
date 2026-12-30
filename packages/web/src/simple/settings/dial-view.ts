// The dial of the memory: three stops on a line. Choosing one shows the preview like every other change; the dial itself only ever shows what
// is really set.
import { h } from "preact";
import { useId } from "preact/hooks";
import { t } from "../../i18n.ts";
import type { View } from "../../view.ts";
import type { DialState, StageId } from "./dial.ts";

export type DialProps = { state: DialState; busy: boolean; onChoose: (to: StageId) => void };

export function Dial({ state, busy, onChoose }: DialProps): View {
  const id = useId();
  const { stage, locked } = state;
  const stop = (to: StageId): View => h("button", {
    type: "button", class: "settings-stop", "aria-pressed": stage === to, ...(locked ? { disabled: true } : {}), ...(busy ? { "aria-disabled": true } : {}),
    onClick: () => { if (!busy && stage !== to) onChoose(to); },
  }, t(`simpleSettings.dial.${to}`));
  return h("section", { class: "s-panel settings-dial", "aria-labelledby": id },
    h("h3", { id, class: "settings-dial-title" }, t("simpleSettings.dial")),
    h("div", { class: "settings-stops", role: "group", "aria-labelledby": id, "data-stage": stage },
      stop("light"), stop("balanced"),
      // Would switch on what is off until it has been measured (owner decision D142-2): drawn, but not to be chosen.
      h("button", { type: "button", class: "settings-stop", disabled: true }, t("simpleSettings.dial.thorough"), h("small", null, ` ${t("simpleSettings.dial.later")}`))),
    stage === "own"
      ? h("p", { class: "settings-dial-text", "data-own": "true" }, h("strong", null, t("simpleSettings.dial.own")), h("span", null, t(locked ? "simpleSettings.dial.tunedText" : "simpleSettings.dial.ownText")))
      : h("p", { class: "settings-dial-text" }, t(`simpleSettings.dial.${stage}Text`)));
}
