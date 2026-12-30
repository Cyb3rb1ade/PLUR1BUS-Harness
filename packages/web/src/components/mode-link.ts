import { h, type ComponentChildren } from "preact";
import { navigate } from "../router.ts";
import { setUiMode, type UiMode } from "../ui-mode.ts";
import type { View } from "../view.ts";

/** The link between the simple view and expert mode. It remembers the choice and opens `path`, the same subject over there. Opened in a new tab
 *  it is an ordinary link and changes nothing for this one. A page with unsaved edits may refuse to be left; then the choice stays, too. */
export function ModeLink({ to, path, class: cls, children }: { to: UiMode; path: string; class: string; children?: ComponentChildren }): View {
  return h("a", {
    class: cls, href: `#${path}`, "data-mode-link": to,
    onClick: (e: MouseEvent) => {
      if (e.defaultPrevented || e.button !== 0 || e.ctrlKey || e.metaKey || e.shiftKey || e.altKey) return;
      e.preventDefault();
      if (navigate(path)) setUiMode(to);
    },
  }, children);
}
