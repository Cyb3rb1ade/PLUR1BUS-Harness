// Texts of the simple view's page "Questions for you" (src/simple/approvals/). Keys start with "simpleApprovals.".
// Everyday words, no technical keys, no money, "du", nobody is gendered. Registered by the page itself as its chunk loads.
export const en = {
  "simpleApprovals.title": "Questions for you",
} as const;

export const de: Record<keyof typeof en, string> = {
  "simpleApprovals.title": "Fragen an dich",
};
