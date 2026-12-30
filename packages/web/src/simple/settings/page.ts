// Canvas S1Settings: seven areas in everyday words. Built so far: language, appearance and signing out, which need no setting of the harness.
import { h } from "preact";
import { langPref, setLangPref, t, type LangPref } from "../../i18n.ts";
import { registerArea } from "../../i18n/index.ts";
import * as area from "../../i18n/simple-settings.ts";
import { signOut } from "../../session.ts";
import { setThemePref, themePref, type ThemePref } from "../../theme.ts";
import type { View } from "../../view.ts";
import type { SimplePageProps } from "../registry.ts";
import { Button, Choice, Panel, Row, SimplePage } from "../ui/index.ts";
import "./simple-settings.css";

registerArea("simpleSettings", area);

export function SettingsPage({ item }: SimplePageProps): View {
  return h(SimplePage, { title: t("simpleSettings.title"), expert: { href: item.expert, about: t("nav.settings") } },
    h(Panel, { title: t("simpleSettings.general"), rows: true },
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
        h(Button, { size: "s", onClick: () => { void signOut(); } }, t("simpleSettings.signOut")))));
}
