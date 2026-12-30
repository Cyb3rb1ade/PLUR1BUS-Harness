// The seven areas of the settings (canvas S1Settings): address, icon, and the page of expert mode about the same things.
import type { Key } from "../../i18n.ts";
import { simplePath } from "../nav.ts";
import type { GlyphName } from "../ui/index.ts";

export type AreaId = "general" | "agents" | "models" | "memory" | "channels" | "people" | "security";
export type Area = { id: AreaId; label: Key; icon: GlyphName; expert: string };

export const AREAS: readonly Area[] = [
  { id: "general", label: "simpleSettings.general", icon: "settings", expert: "/settings/general" },
  { id: "agents", label: "simpleSettings.agents", icon: "agents", expert: "/agents" },
  { id: "models", label: "simpleSettings.models", icon: "models", expert: "/settings/models" },
  { id: "memory", label: "simpleSettings.memory", icon: "memories", expert: "/settings/memory" },
  { id: "channels", label: "simpleSettings.channels", icon: "chat", expert: "/switchboard" },
  { id: "people", label: "simpleSettings.people", icon: "person", expert: "/settings/users" },
  { id: "security", label: "simpleSettings.security", icon: "shield", expert: "/settings/security" },
];

export const areaPath = (id: AreaId): string => simplePath("settings", id);
export const areaById = (id: string | undefined): Area | undefined => AREAS.find((a) => a.id === id);
