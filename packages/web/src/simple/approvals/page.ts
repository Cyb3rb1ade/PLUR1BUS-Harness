// Canvas S1Approvals: one question after the other in one sentence each; everything technical behind "Show details".
import { h } from "preact";
import { t } from "../../i18n.ts";
import { registerArea } from "../../i18n/index.ts";
import * as area from "../../i18n/simple-approvals.ts";
import type { View } from "../../view.ts";
import type { SimplePageProps } from "../registry.ts";
import { Soon } from "../soon.ts";
import "./simple-approvals.css";

registerArea("simpleApprovals", area);

export function ApprovalsPage({ item, sub }: SimplePageProps): View {
  return h(Soon, { title: t("simpleApprovals.title"), item, ...(sub === undefined ? {} : { sub }) });
}
