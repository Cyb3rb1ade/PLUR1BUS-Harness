// Controls for one setting: a switch, and a choice of a few words (in one track, or as separate chips).
import { h } from "preact";
import { useId, useRef } from "preact/hooks";
import type { View } from "../../view.ts";

export type SwitchProps = {
  /** What is on or off; the same words as the visible text beside it. */
  label: string;
  on: boolean;
  onChange: (on: boolean) => void;
  busy?: boolean;
  disabled?: boolean;
};

/** `h(Row, { title }, h(Switch, { label: title, on, onChange }))` */
export function Switch({ label, on, onChange, busy = false, disabled = false }: SwitchProps): View {
  return h("button", {
    type: "button", class: "s-switch", role: "switch", "aria-checked": on, "aria-label": label, ...(disabled ? { disabled: true } : {}), ...(busy ? { "aria-disabled": true } : {}),
    onClick: () => { if (!busy) onChange(!on); },
  }, h("span", { "aria-hidden": "true" }));
}

export type ChoiceOption<V extends string> = { value: V; text: string };
export type ChoiceProps<V extends string> = {
  /** What is being chosen. */
  label: string;
  value: V | null;
  options: readonly ChoiceOption<V>[];
  onChange: (value: V) => void;
  /** track: one rounded track (two to four short words). chips: separate pills that may wrap. */
  look?: "track" | "chips";
  disabled?: boolean;
};

/** One of a few words, as a radio group: one stop for Tab, arrow keys move and choose. */
export function Choice<V extends string>({ label, value, options, onChange, look = "track", disabled = false }: ChoiceProps<V>): View {
  const id = useId();
  const box = useRef<HTMLDivElement>(null);
  const at = options.findIndex((o) => o.value === value);
  const onKeyDown = (e: KeyboardEvent): void => {
    if (e.altKey || e.ctrlKey || e.metaKey || disabled || options.length === 0) return;
    const from = at < 0 ? 0 : at;
    let to = -1;
    if (e.key === "ArrowRight" || e.key === "ArrowDown") to = (from + 1) % options.length;
    else if (e.key === "ArrowLeft" || e.key === "ArrowUp") to = (from - 1 + options.length) % options.length;
    else if (e.key === "Home") to = 0;
    else if (e.key === "End") to = options.length - 1;
    if (to < 0) return;
    e.preventDefault();
    box.current?.querySelectorAll<HTMLElement>("[role=radio]")[to]?.focus();
    onChange(options[to]!.value);
  };
  return h("div", { ref: box, class: "s-choice", "data-look": look, role: "radiogroup", "aria-label": label, onKeyDown },
    options.map((o, i) => h("button", {
      key: o.value, id: `${id}-${i}`, type: "button", role: "radio", "aria-checked": o.value === value, tabIndex: i === (at < 0 ? 0 : at) ? 0 : -1, ...(disabled ? { disabled: true } : {}),
      onClick: () => { if (o.value !== value) onChange(o.value); },
    }, o.text)));
}
