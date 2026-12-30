// Texts of the simple view's page "Settings" (src/simple/settings/). Keys start with "simpleSettings.".
// Everyday words, no technical keys, no money, "du", nobody is gendered. Registered by the page itself as its chunk loads.
export const en = {
  "simpleSettings.title": "Settings",
  "simpleSettings.general": "General",
  "simpleSettings.language": "Language",
  "simpleSettings.languageFor": "For the interface",
  "simpleSettings.look": "Appearance",
  "simpleSettings.lookAuto": "Automatic follows your device",
  "simpleSettings.auto": "Automatic",
  "simpleSettings.light": "Light",
  "simpleSettings.dark": "Dark",
  "simpleSettings.signedIn": "You are signed in",
  "simpleSettings.signedInHere": "On this device, in this browser",
  "simpleSettings.signOut": "Sign out",
} as const;

export const de: Record<keyof typeof en, string> = {
  "simpleSettings.title": "Einstellungen",
  "simpleSettings.general": "Allgemein",
  "simpleSettings.language": "Sprache",
  "simpleSettings.languageFor": "Für die Oberfläche",
  "simpleSettings.look": "Aussehen",
  "simpleSettings.lookAuto": "Automatisch folgt deinem Gerät",
  "simpleSettings.auto": "Automatisch",
  "simpleSettings.light": "Hell",
  "simpleSettings.dark": "Dunkel",
  "simpleSettings.signedIn": "Du bist angemeldet",
  "simpleSettings.signedInHere": "Auf diesem Gerät, in diesem Browser",
  "simpleSettings.signOut": "Abmelden",
};
