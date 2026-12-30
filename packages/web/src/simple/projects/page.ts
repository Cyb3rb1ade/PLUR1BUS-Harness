// Canvas S1Projects: a card per project with how far it is and who works on it; one project with its tasks.
import { h } from "preact";
import { t } from "../../i18n.ts";
import { registerArea } from "../../i18n/index.ts";
import * as area from "../../i18n/simple-projects.ts";
import type { View } from "../../view.ts";
import type { SimplePageProps } from "../registry.ts";
import { Soon } from "../soon.ts";
import "./simple-projects.css";

registerArea("simpleProjects", area);

export function ProjectsPage({ item, sub }: SimplePageProps): View {
  return h(Soon, { title: t("simpleProjects.title"), item, ...(sub === undefined ? {} : { sub }) });
}
