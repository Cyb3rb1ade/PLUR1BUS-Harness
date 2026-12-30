// One event stream for the whole simple view. A browser keeps at most six connections to one host, over all its tabs, and every open stream
// holds one for good: with one stream for the frame and one for the page, three tabs would leave no connection for anything else. So the
// frame and the pages listen here instead of calling `getApi().events` themselves.
import { computed, signal, type ReadonlySignal } from "@preact/signals";
import { getApi } from "../api/shared.ts";
import type { EventsHandle, EventsStatus, SseEvent } from "../api/sse.ts";

type Listener = { onEvent: (e: SseEvent) => void; onRestart: () => void };
const listeners = new Set<Listener>();
const stream = signal<EventsHandle | null>(null);
let running = false;

/** How the shared stream is doing. `retrying`: the connection is gone and comes back by itself; what happened meanwhile arrives after `open`,
 *  or `onRestart` says that it cannot. `closed`: nobody listens, or the session ended. `unavailable`: this server has no events. */
export const streamStatus: ReadonlySignal<EventsStatus> = computed(() => stream.value?.status.value ?? "closed");

const each = (tell: (l: Listener) => void): void => {
  for (const l of [...listeners]) { try { tell(l); } catch { /* one broken listener must not silence the others */ } }
};

/** Listens to the server's events (the names: WEB_EVENT_NAMES in packages/api/src/events-route.ts). `onRestart`: messages were missed, ask for
 *  everything again; it is required, because without it the client reloads the whole page and whatever somebody was typing is gone.
 *  Returns the stop function; the stream is open as long as somebody listens. */
export function listen(onEvent: (e: SseEvent) => void, onRestart: () => void): () => void {
  const own: Listener = { onEvent, onRestart };
  listeners.add(own);
  if (!running) {
    const opened = getApi().events({ onEvent: (e) => { each((l) => { l.onEvent(e); }); }, onRestart: () => { each((l) => { l.onRestart(); }); } });
    stream.value = opened;
    running = true;
    // Ended for good (signed out, or a server without events): the next listener tries afresh.
    void opened.done.then(() => { if (stream.peek() === opened) running = false; });
  }
  return () => {
    if (!listeners.delete(own) || listeners.size > 0) return;
    stream.peek()?.close();
    stream.value = null;
    running = false;
  };
}

/** The parameters of an event, or null when it is another event or carries something else. */
export function eventParams(e: SseEvent, name: string): Record<string, unknown> | null {
  if (e.event !== name) return null;
  try {
    const v: unknown = JSON.parse(e.data);
    return typeof v === "object" && v !== null && !Array.isArray(v) ? (v as Record<string, unknown>) : null;
  } catch { return null; }
}
