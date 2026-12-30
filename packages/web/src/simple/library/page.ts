// Canvas S1Library: pictures, texts and files that came out of the work together.
import { h } from "preact";
import { t } from "../../i18n.ts";
import { registerArea } from "../../i18n/index.ts";
import * as area from "../../i18n/simple-library.ts";
import type { View } from "../../view.ts";
import type { SimplePageProps } from "../registry.ts";
import { Soon } from "../soon.ts";
import "./simple-library.css";

registerArea("simpleLibrary", area);

export function LibraryPage({ item, sub }: SimplePageProps): View {
  return h(Soon, { title: t("simpleLibrary.title"), item, ...(sub === undefined ? {} : { sub }) });
}
