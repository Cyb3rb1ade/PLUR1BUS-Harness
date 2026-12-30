// How an agent is described on a card and at the top of its own page.
import { t } from "../../i18n.ts";
import type { SimpleAgent } from "./data.ts";

/** The first line of the description that says something, shortened. */
export function shortPersona(persona: string): string {
  const line = persona.split("\n").map((l) => l.trim()).find((l) => l !== "" && !l.startsWith("#")) ?? "";
  return line.length > 120 ? `${[...line].slice(0, 117).join("")}…` : line;
}

export function statusOf(a: SimpleAgent): { tone: "ready" | "busy" | "off"; text: string } {
  if (a.archived) return { tone: "off", text: t("simpleAgents.status.archived") };
  if (a.paused) return { tone: "off", text: t("simpleAgents.status.paused") };
  if (a.activity === "dreaming" || a.activity === "consolidating" || a.activity === "maintenance") return { tone: "busy", text: t("simpleAgents.status.sorting") };
  if (a.activity === "recalling" || a.activity === "capturing" || a.activity === "checkpointing") return { tone: "busy", text: t("simpleAgents.status.remembering") };
  return { tone: "ready", text: t("simpleAgents.status.ready") };
}
