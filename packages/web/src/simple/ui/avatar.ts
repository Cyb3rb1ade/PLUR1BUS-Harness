import { h } from "preact";
import type { View } from "../../view.ts";

/** The eight colours of a face (canvas "Identity palette"); the values are tokens (simple-tokens.css, `[data-a]` and `[data-b]` in simple.css). */
export const FACE_COLOURS = ["petrol", "magenta", "green", "violet", "orange", "yellow", "grey", "blue"] as const;
export type FaceColour = (typeof FACE_COLOURS)[number];
export type Duo = { a: FaceColour; b: FaceColour };

/** A steady pair of two different colours for an id. The API stores no colour for an agent, so this is decoration only: the same id always
 *  gets the same pair (FNV-1a, so ids that differ in one letter look different). */
export function duoOf(id: string): Duo {
  let hash = 0x811c9dc5;
  for (const c of id) hash = Math.imul(hash ^ (c.codePointAt(0) ?? 0), 0x01000193) >>> 0;
  const n = FACE_COLOURS.length;
  const pair = (hash ^ (hash >>> 15)) >>> 0;
  const a = pair % n;
  const b = (a + 1 + (Math.floor(pair / n) % (n - 1))) % n;
  return { a: FACE_COLOURS[a]!, b: FACE_COLOURS[b]! };
}

export const initialOf = (name: string): string => ([...name.trim()][0] ?? "?").toUpperCase();

export type AvatarProps = {
  /** Decides the colours (the agent's id, not the name: a renamed agent keeps them). */
  id: string;
  name: string;
  /** xs 42, s 50, m 84, l 104, xl 168 px. */
  size?: "xs" | "s" | "m" | "l" | "xl";
  /** Pulses while this agent waits for the person. */
  waiting?: boolean;
};

/** The round two-coloured face of an agent. Decorative: always put the name next to it. */
export function Avatar({ id, name, size = "s", waiting = false }: AvatarProps): View {
  const { a, b } = duoOf(id);
  return h("span", { class: "s-avatar", "data-a": a, "data-b": b, "data-size": size, ...(waiting ? { "data-waiting": "true" } : {}), "aria-hidden": "true" }, initialOf(name));
}
