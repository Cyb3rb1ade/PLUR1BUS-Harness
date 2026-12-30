// A part of the page could not be loaded. Every PLUR1BUS has chats, so when a call answers "unavailable" here, the server is not there right
// now: it restarts, or the network is gone. The page says that and goes on by itself as soon as it is back.
import { h } from "preact";
import { useEffect, useRef } from "preact/hooks";
import { t } from "../../i18n.ts";
import type { Failure } from "../../pages/common/load.ts";
import type { View } from "../../view.ts";
import { Button, Empty, Failed } from "../ui/index.ts";

const AGAIN_MS = 4000;

/** `again` asks once more without showing it; `onRetry` is for the button when the two differ. */
export function Unloaded({ failure, again, onRetry = again }: { failure: Failure; again: () => void; onRetry?: () => void }): View {
  const away = failure.kind === "unavailable";
  const latest = useRef(again);
  latest.current = again;
  useEffect(() => {
    if (!away) return undefined;
    const ask = (): void => { latest.current(); };
    const id = setInterval(ask, AGAIN_MS);
    window.addEventListener("online", ask);
    return () => { clearInterval(id); window.removeEventListener("online", ask); };
  }, [away]);
  if (!away) return h(Failed, { failure, onRetry });
  return h(Empty, { title: t("simpleChat.away.title"), text: t("simpleChat.away.text"), icon: "net" }, h(Button, { onClick: again }, t("simple.retry")));
}
