// Texts of the simple view's page "More" (src/simple/more/): on a phone, the goals that have no place in the bar. Keys start with "simpleMore.".
export const en = {
  "simpleMore.title": "More",
  "simpleMore.agents": "Who works for you",
  "simpleMore.projects": "What you are working on together",
  "simpleMore.library": "Pictures, texts and files",
  "simpleMore.settings": "Language, appearance and everything else",
  "simpleMore.expert": "Every page with all its details",
} as const;

export const de: Record<keyof typeof en, string> = {
  "simpleMore.title": "Mehr",
  "simpleMore.agents": "Wer für dich arbeitet",
  "simpleMore.projects": "Woran ihr gemeinsam arbeitet",
  "simpleMore.library": "Bilder, Texte und Dateien",
  "simpleMore.settings": "Sprache, Aussehen und alles andere",
  "simpleMore.expert": "Alle Seiten mit allen Einzelheiten",
};
