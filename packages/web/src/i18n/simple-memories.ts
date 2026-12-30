// Texts of the simple view's page "Memories" (src/simple/memories/). Keys start with "simpleMemories.".
// Everyday words, no technical keys, no money, "du", nobody is gendered. Registered by the page itself as its chunk loads.
export const en = {
  "simpleMemories.title": "Memories",
} as const;

export const de: Record<keyof typeof en, string> = {
  "simpleMemories.title": "Erinnerungen",
};
