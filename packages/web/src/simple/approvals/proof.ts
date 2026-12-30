// "Is it really you?": what stands between "allow" and a yes that needs more than a tap (canvas S1Approvals and S1Phone, "confirm-it-is-you").
// Two ways, both of them there before this page: the operating system of the computer PLUR1BUS runs on asks (`approval.decide` with `attest`,
// as in the expert view), or the person signs in afresh with a passkey (../../passkeys.ts, as on the sign-in page).
import { h, type ComponentChildren } from "preact";
import { useEffect, useId, useLayoutEffect, useRef, useState } from "preact/hooks";
import { getApi } from "../../api/shared.ts";
import { t } from "../../i18n.ts";
import { passkeyLogin } from "../../passkeys.ts";
import { sessionState } from "../../session.ts";
import type { View } from "../../view.ts";
import { refreshQuestions } from "../questions.ts";
import { Button, Waiting } from "../ui/index.ts";

/** The box in the place of the buttons. The first field or the safe answer gets the focus, Escape goes back. */
function Box({ title, text, busy, onBack, children }: { title: string; text: string; busy: boolean; onBack: () => void; children?: ComponentChildren }): View {
  const id = useId();
  const box = useRef<HTMLDivElement>(null);
  // Before the browser draws: the button that had the focus is gone, and a key pressed meanwhile must not be lost.
  useLayoutEffect(() => {
    box.current?.querySelector<HTMLElement>("input, button")?.focus({ preventScroll: true });
    box.current?.scrollIntoView({ block: "nearest" }); // all of it, not just the field: on a phone it opens near the bar
  }, []);
  return h("div", {
    ref: box, class: "approvals-proof", role: "group", "aria-labelledby": `${id}-t`, "aria-describedby": `${id}-d`,
    onKeyDown: (e: KeyboardEvent) => { if (e.key === "Escape" && !busy) { e.stopPropagation(); onBack(); } },
  },
    h("h2", { id: `${id}-t`, class: "approvals-proof-title" }, title),
    h("p", { id: `${id}-d`, class: "approvals-proof-text" }, text),
    children);
}

type Props = { busy: boolean; onBack: () => void; /** The person has agreed (device) or is proven (passkey): send the yes. */ onYes: () => void };

export function DeviceProof({ busy, onBack, onYes }: Props): View {
  return h(Box, { title: t("simpleApprovals.proof.title"), text: t("simpleApprovals.proof.device"), busy, onBack },
    h("p", { class: busy ? "approvals-proof-text" : "sr-only", role: "status" }, busy ? t("simpleApprovals.proof.deviceWaits") : ""),
    h("div", { class: "approvals-answer" },
      h(Button, { size: "l", busy, onClick: onBack }, t("simpleApprovals.proof.back")),
      h(Button, { size: "l", kind: "primary", busy, onClick: onYes }, busy ? t("simple.working") : t("simpleApprovals.proof.confirm"))));
}

type Keys = "loading" | "some" | "none" | "unknown" | "browser";
const browserHasPasskeys = (): boolean => typeof PublicKeyCredential === "function" && typeof navigator.credentials?.get === "function";
const signedIn = (): string | null => (sessionState.value.status === "authenticated" ? sessionState.value.user.id : null);

export function PasskeyProof({ busy, onBack, onYes }: Props): View {
  const id = useId();
  const [keys, setKeys] = useState<Keys>(() => (browserHasPasskeys() ? "loading" : "browser"));
  const [user, setUser] = useState("");
  const [checking, setChecking] = useState(false);
  const [problem, setProblem] = useState("");
  const alive = useRef(true);
  const lock = useRef(false);
  useEffect(() => () => { alive.current = false; }, []);
  useEffect(() => {
    if (keys !== "loading") return;
    getApi().get<{ keys?: unknown }>("/api/v1/me/passkeys").then(
      (r) => { if (alive.current) setKeys(Array.isArray(r.keys) ? (r.keys.length > 0 ? "some" : "none") : "unknown"); },
      () => { if (alive.current) setKeys("unknown"); });
  }, [keys]);

  const check = async (): Promise<void> => {
    if (lock.current || user.trim() === "") return;
    lock.current = true;
    setChecking(true); setProblem("");
    const before = signedIn();
    let ok = false;
    try { await passkeyLogin(user.trim()); ok = true; } catch { /* cancelled, not known here, or refused: nothing was sent */ }
    lock.current = false;
    if (!alive.current) return;
    setChecking(false);
    if (!ok) { setProblem(t("simpleApprovals.proof.failed")); return; }
    if (signedIn() !== before) { setProblem(t("simpleApprovals.proof.other")); void refreshQuestions(); return; }
    onYes();
  };

  const back = h(Button, { size: "l", busy: busy || checking, onClick: onBack }, t("simpleApprovals.proof.back"));
  if (keys === "loading") return h(Box, { key: keys, title: t("simpleApprovals.proof.title"), text: t("simple.loading"), busy, onBack }, h("div", { class: "approvals-answer" }, back));
  if (keys === "none") {
    return h(Box, { key: keys, title: t("simpleApprovals.proof.noneTitle"), text: t("simpleApprovals.proof.none"), busy, onBack },
      h("div", { class: "approvals-answer" }, back, h(Button, { size: "l", kind: "primary", href: "/settings/security" }, t("simpleApprovals.proof.setUp"))));
  }
  if (keys === "browser" || keys === "unknown") {
    return h(Box, { key: keys, title: t("simpleApprovals.proof.noneTitle"), text: t(keys === "browser" ? "simpleApprovals.proof.browser" : "simpleApprovals.proof.unknown"), busy, onBack },
      h("div", { class: "approvals-answer" }, back, keys === "unknown" ? h(Button, { size: "l", kind: "primary", onClick: () => { setKeys("loading"); } }, t("simple.retry")) : null));
  }
  const working = busy || checking;
  return h(Box, { key: keys, title: t("simpleApprovals.proof.title"), text: t("simpleApprovals.proof.passkey"), busy: working, onBack },
    h("form", { class: "approvals-proof-form", noValidate: true, onSubmit: (e: Event) => { e.preventDefault(); if (!busy) void check(); } },
      h("label", { for: `${id}-u` }, t("simpleApprovals.proof.user")),
      h("input", {
        id: `${id}-u`, type: "text", value: user, autoComplete: "username webauthn", autoCapitalize: "none", spellcheck: false, "aria-describedby": `${id}-e`,
        onInput: (e: Event) => { setUser((e.target as HTMLInputElement).value); },
      }),
      h("p", { id: `${id}-e`, class: problem === "" ? "sr-only" : "approvals-problem", role: "alert" }, problem),
      h("div", { class: "approvals-answer" }, back,
        h(Button, { size: "l", kind: "primary", submit: true, busy: working, disabled: user.trim() === "" }, working ? t("simple.working") : t("simpleApprovals.proof.confirm")))));
}
