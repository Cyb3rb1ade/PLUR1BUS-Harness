// Texts of the simple view's page "Setup" (src/simple/setup/). Keys start with "simpleSetup.".
// Everyday words, no technical keys, no money, "du", nobody is gendered. Registered by the page itself as its chunk loads.
export const en = {
  "simpleSetup.title": "Setup",
} as const;

export const de: Record<keyof typeof en, string> = {
  "simpleSetup.title": "Einrichtung",
};
