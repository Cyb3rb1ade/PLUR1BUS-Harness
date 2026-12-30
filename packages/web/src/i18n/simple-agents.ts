// Texts of the simple view's page "Agents" (src/simple/agents/). Keys start with "simpleAgents.".
// Everyday words, no technical keys, no money, "du", nobody is gendered. Registered by the page itself as its chunk loads.
export const en = {
  "simpleAgents.title": "Agents",
} as const;

export const de: Record<keyof typeof en, string> = {
  "simpleAgents.title": "Agenten",
};
