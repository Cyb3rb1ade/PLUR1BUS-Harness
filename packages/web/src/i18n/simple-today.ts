// Texts of the simple view's page "Today" (src/simple/today/). Keys start with "simpleToday.".
// Everyday words, no technical keys, no money, "du", nobody is gendered. Registered by the page itself as its chunk loads.
export const en = {
  "simpleToday.title": "Today",
} as const;

export const de: Record<keyof typeof en, string> = {
  "simpleToday.title": "Heute",
};
