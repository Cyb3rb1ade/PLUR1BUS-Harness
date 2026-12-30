// Texts of the simple view's page "Chat" (src/simple/chat/). Keys start with "simpleChat.".
// Everyday words, no technical keys, no money, "du", nobody is gendered. Registered by the page itself as its chunk loads.
export const en = {
  "simpleChat.title": "Chat",
} as const;

export const de: Record<keyof typeof en, string> = {
  "simpleChat.title": "Chat",
};
