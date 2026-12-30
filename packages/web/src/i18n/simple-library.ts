// Texts of the simple view's page "Library" (src/simple/library/). Keys start with "simpleLibrary.".
// Everyday words, no technical keys, no money, "du", nobody is gendered. Registered by the page itself as its chunk loads.
export const en = {
  "simpleLibrary.title": "Library",
} as const;

export const de: Record<keyof typeof en, string> = {
  "simpleLibrary.title": "Bibliothek",
};
