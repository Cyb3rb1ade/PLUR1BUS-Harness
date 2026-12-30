// Canvas S1Setup: three questions, then sign-in and a hello. Drawn without the navigation and open before sign-in (nav.ts, `bare`).
import { h } from "preact";
import { t } from "../../i18n.ts";
import { registerArea } from "../../i18n/index.ts";
import * as area from "../../i18n/simple-setup.ts";
import type { View } from "../../view.ts";
import type { SimplePageProps } from "../registry.ts";
import { Soon } from "../soon.ts";
import "./simple-setup.css";

registerArea("simpleSetup", area);

export function SetupPage({ item, sub }: SimplePageProps): View {
  return h(Soon, { title: t("simpleSetup.title"), item, ...(sub === undefined ? {} : { sub }) });
}
