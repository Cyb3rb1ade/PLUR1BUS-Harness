// Texts of the simple view's page "Projects" (src/simple/projects/). Keys start with "simpleProjects.".
// Everyday words, no technical keys, no money, "du", nobody is gendered. Registered by the page itself as its chunk loads.
export const en = {
  "simpleProjects.title": "Projects",
} as const;

export const de: Record<keyof typeof en, string> = {
  "simpleProjects.title": "Projekte",
};
