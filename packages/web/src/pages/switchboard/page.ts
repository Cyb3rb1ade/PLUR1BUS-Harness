import { MatrixCryptoPanel } from "./matrix-crypto.ts";
import { BehaviourPanel, type BehaviourView } from "./behaviour.ts";
// Switchboard: list of connected channels, host state, effective configuration with secrets as names only,
// enable/disable, field edit with schema validation & secret rejection, health test & send-owner, link-help.
import { h } from "preact";
import { useEffect, useRef, useState } from "preact/hooks";
import type { View } from "../../view.ts";
import { Badge } from "../../components/card.ts";
import { Dialog } from "../../components/dialog.ts";
import { ListDetail } from "../../components/list-detail.ts";
import { Page } from "../../components/page.ts";
import { PageLoading, PageState } from "../../components/page-state.ts";
import { t, type Key } from "../../i18n.ts";
import { registerArea } from "../../i18n/index.ts";
import * as area from "../../i18n/switchboard.ts";
import { FailureState } from "../common/states.ts";
import { currentRole, getApi, roleIn, useLoad } from "../common/load.ts";
import type { PageProps } from "../registry.ts";
import { navigate } from "../../router.ts";
import { configNeedsReplacement, configReferenceWarning, configPolicyOf, isConfigReference, redactConfigView } from "../../config-policy.ts";

import "../../styles/switchboard.css";

registerArea("switchboard", area);

export type ChannelSummary = {
  id: string;
  displayName: string;
  enabled: boolean;
  configured: boolean;
  state: "not-registered" | "stopped" | "waiting" | "starting" | "running" | "backoff" | "failed";
  health: "ok" | "failing" | "unknown";
  lastError?: string;
};

export type ChannelDetail = ChannelSummary & {
  configurable: boolean;
  restart: string;
  missing: string[];
  secrets: { key: string; name: string; present: boolean }[];
  config: Record<string, unknown>;
  attempts: number;
  behaviour?: BehaviourView | null;
  linkHelp: string;
  probe?: { ok: boolean; detail?: string };
};

type ListData = {
  host: boolean;
  channels: ChannelSummary[];
};

async function loadChannels(signal: AbortSignal): Promise<ListData> {
  const api = getApi();
  const res = (await api.rpc("channel.list", {}, { write: false, signal })) as {
    host: boolean;
    channels: ChannelSummary[];
  };
  return {
    host: res.host ?? false,
    channels: res.channels ?? [],
  };
}

function stateLabel(state: string, host: boolean): string {
  if (!host || state === "not-registered") return t("switchboard.state.notRegistered");
  switch (state) {
    case "running":
      return t("switchboard.state.running");
    case "stopped":
      return t("switchboard.state.stopped");
    case "starting":
      return t("switchboard.state.starting");
    case "waiting":
      return t("switchboard.state.waiting");
    case "backoff":
      return t("switchboard.state.backoff");
    case "failed":
      return t("switchboard.state.failed");
    default:
      return state;
  }
}

function healthTone(health: string): "ok" | "warn" | "neutral" {
  if (health === "ok") return "ok";
  if (health === "failing") return "warn";
  return "neutral";
}

function EditDialog({
  channelId,
  initialKey,
  initialValue,
  onClose,
  onSaved,
}: {
  channelId: string;
  initialKey: string;
  initialValue: unknown;
  onClose: () => void;
  onSaved: () => void;
}): View {
  const [key, setKey] = useState(initialKey);
  const [val, setVal] = useState(
    configNeedsReplacement(initialValue, ["channels", channelId, initialKey]) ? ""
      : typeof initialValue === "string" ? initialValue : JSON.stringify(initialValue ?? "")
  );
  const [edited, setEdited] = useState(false);
  const path = ["channels", channelId, key];
  const policy = configPolicyOf(path);
  const replacement = configNeedsReplacement(initialValue, path);
  let candidate: unknown = val;
  try { candidate = JSON.parse(val); } catch { /* A string replacement does not need JSON syntax. */ }
  const referenceWarning = configReferenceWarning(candidate, path) ??
    configReferenceWarning(initialValue, ["channels", channelId, initialKey]);
  const current = redactConfigView(initialValue, ["channels", channelId, initialKey]);
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState("");
  const [isSecretErr, setIsSecretErr] = useState(false);

  // A ref, not `busy`: a second Enter or click can arrive before the re-render that disables the button.
  const inFlight = useRef(false);
  const save = async (): Promise<void> => {
    if (inFlight.current || (replacement && !edited)) return;
    inFlight.current = true;
    setBusy(true);
    setErr("");
    setIsSecretErr(false);
    try {
      let parsedVal: unknown = val;
      try {
        parsedVal = JSON.parse(val);
      } catch {
        parsedVal = val;
      }
      await getApi().rpc("channel.set", { id: channelId, key, value: parsedVal });
      inFlight.current = false;
      setBusy(false);
      onSaved();
      onClose();
    } catch (e) {
      inFlight.current = false;
      setBusy(false);
      const o = (typeof e === "object" && e !== null ? e : {}) as {
        reason?: string;
        errorCode?: string;
        message?: string;
      };
      const reason = o.reason ?? o.errorCode ?? "";
      if (reason === "secret-value") {
        setIsSecretErr(true);
        setErr(t("switchboard.edit.secretError"));
      } else {
        setErr(o.message || "Could not update setting.");
      }
    }
  };

  return h(
    Dialog,
    {
      title: t("switchboard.edit.title"),
      onClose,
      actions: h(
        "div",
        { class: "dialog-actions" },
        h("button", { type: "button", class: "btn btn-quiet", onClick: onClose }, t("shared.confirm.cancel")),
        h(
          "button",
          {
            type: "submit",
            form: "channel-set-form",
            class: "btn btn-primary",
            disabled: busy || (replacement && !edited),
          },
          t("switchboard.action.save"),
        ),
      ),
    },
    h(
      "form",
      { id: "channel-set-form", onSubmit: (e: Event) => { e.preventDefault(); void save(); } },
      err
        ? h(
            "div",
            { class: "form-error", role: "alert" },
            h("p", null, err),
            isSecretErr
              ? h(
                  "p",
                  { class: "field-hint" },
                  h(
                    "a",
                    { href: "#/settings/secrets", class: "btn btn-quiet" },
                    t("switchboard.action.secretsLink"),
                  ),
                )
              : null,
          )
        : null,
      h(
        "div",
        { class: "field" },
        h("label", { for: "channel-set-key" }, t("switchboard.edit.key")),
        h("input", {
          id: "channel-set-key",
          type: "text",
          value: key,
          onInput: (e: Event) => { setKey((e.target as HTMLInputElement).value); setVal(""); setEdited(false); },
        }),
      ),
      h(
        "div",
        { class: "field" },
        h("label", { for: "channel-set-val" }, t("switchboard.edit.value")),
        h("input", {
          id: "channel-set-val",
          type: replacement && (policy.sensitive || (policy.referenceSchema !== undefined && !policy.urlCredentials)) && !isConfigReference(val, path) ? "password" : "text",
          value: val,
          ...(replacement ? { placeholder: t("switchboard.edit.replacePlaceholder") } : {}),
          "aria-describedby": [replacement ? "channel-set-replace" : "", referenceWarning ? "channel-set-reference-warning" : ""].filter(Boolean).join(" ") || undefined,
          onInput: (e: Event) => { setVal((e.target as HTMLInputElement).value); setEdited(true); },
        }),
        replacement ? h("div", { id: "channel-set-replace", class: "field-hint" },
          h("p", {}, typeof current === "string" && isConfigReference(initialValue, `channels.${channelId}.${initialKey}`)
            ? t("settings.cfg.reference", { name: current })
            : t("settings.cfg.replace.current", { value: (typeof current === "string" ? current : JSON.stringify(current)) || t("settings.cfg.unset") })),
          h("p", {}, t("switchboard.edit.replaceHint"))) : null,
        referenceWarning ? h("p", { id: "channel-set-reference-warning", class: "field-hint", "data-tone": "warn", role: "status" }, t(`settings.cfg.${referenceWarning}`)) : null,
      ),
    ),
  );
}

function DetailView({
  channelId,
  host,
  onRefresh,
}: {
  channelId: string;
  host: boolean;
  onRefresh: () => void;
}): View {
  const { state, reload } = useLoad(
    (signal) =>
      getApi().rpc("channel.get", { id: channelId }, { write: false, signal }) as Promise<ChannelDetail>,
    [channelId]
  );
  const [editTarget, setEditTarget] = useState<{ key: string; value: unknown } | null>(null);
  const [actionNotice, setActionNotice] = useState("");
  const [busy, setBusy] = useState(false);
  // "Test message to me" sends to the caller's own linked account, so it asks first and names the channel.
  const [confirmOwner, setConfirmOwner] = useState(false);

  if (state.status === "loading") return h(PageLoading, { label: t("state.loading") });
  if (state.status === "fail")
    return h(FailureState, {
      failure: state.failure,
      unavailable: t("state.unavailable.title"),
      onRetry: reload,
    });

  const d = state.data;

  const toggle = async (enable: boolean): Promise<void> => {
    setBusy(true);
    setActionNotice("");
    try {
      if (enable) await getApi().rpc("channel.enable", { id: d.id });
      else await getApi().rpc("channel.disable", { id: d.id });
      reload();
      onRefresh();
    } catch {
      setActionNotice(t("state.error.title"));
    } finally {
      setBusy(false);
    }
  };

  const runTest = async (sendOwner = false): Promise<void> => {
    setBusy(true);
    setActionNotice("");
    try {
      const res = (await getApi().rpc("channel.test", { id: d.id, ...(sendOwner ? { sendOwner: true } : {}) })) as {
        ok: boolean;
        state: string;
        detail?: string;
        sent?: boolean;
        sentTo?: { linkId: string };
      };
      if (sendOwner) {
        if (res.sent && res.sentTo?.linkId) {
          setActionNotice(t("switchboard.test.sentOwner", { linkId: res.sentTo.linkId }));
        } else {
          setActionNotice(t("switchboard.test.sendOwnerFailed", { detail: res.detail ?? "unknown" }));
        }
      } else {
        if (res.ok) {
          setActionNotice(t("switchboard.test.success", { detail: res.detail ?? res.state }));
        } else {
          setActionNotice(t("switchboard.test.failed", { detail: res.detail ?? res.state }));
        }
      }
    } catch (e) {
      setActionNotice((e as { message?: string }).message || t("state.error.title"));
    } finally {
      setBusy(false);
    }
  };

  const configEntries = Object.entries(d.config || {});

  return h(
    "div",
    { class: "channel-detail" },
    h(
      "div",
      { class: "card-head" },
      h(
        "div",
        null,
        h("h2", { class: "card-title" }, d.displayName),
        h(
          "div",
          { class: "chip-row" },
          h(
            Badge,
            { tone: d.enabled ? "ok" : "neutral" },
            d.enabled ? t("switchboard.status.enabled") : t("switchboard.status.disabled"),
          ),
          h(
            Badge,
            { tone: !host || d.state === "not-registered" ? "neutral" : healthTone(d.health) },
            stateLabel(d.state, host),
          ),
          h(
            Badge,
            { tone: d.configured ? "ok" : "warn" },
            d.configured ? t("switchboard.status.configured") : t("switchboard.status.missingSecrets"),
          ),
        ),
      ),
      h(
        "div",
        { class: "chip-row" },
        d.enabled
          ? h(
              "button",
              {
                type: "button",
                class: "btn btn-quiet",
                disabled: busy,
                onClick: () => void toggle(false),
              },
              t("switchboard.action.disable"),
            )
          : h(
              "button",
              {
                type: "button",
                class: "btn btn-primary",
                disabled: busy,
                onClick: () => void toggle(true),
              },
              t("switchboard.action.enable"),
            ),
        h(
          "button",
          {
            type: "button",
            class: "btn",
            disabled: busy,
            onClick: () => void runTest(false),
          },
          t("switchboard.action.test"),
        ),
        h(
          "button",
          {
            type: "button",
            class: "btn",
            disabled: busy,
            onClick: () => setConfirmOwner(true),
          },
          t("switchboard.action.testOwner"),
        ),
      ),
    ),
    actionNotice
      ? h("p", { class: "form-notice", role: "status", "aria-live": "polite" }, actionNotice)
      : null,
    confirmOwner
      ? h(
          Dialog,
          {
            title: t("switchboard.testOwner.title"),
            onClose: () => setConfirmOwner(false),
            actions: h(
              "div",
              { class: "dialog-actions" },
              h("button", { type: "button", class: "btn btn-quiet", onClick: () => setConfirmOwner(false) }, t("shared.confirm.cancel")),
              h(
                "button",
                {
                  type: "button",
                  class: "btn btn-primary",
                  disabled: busy,
                  onClick: () => {
                    setConfirmOwner(false);
                    void runTest(true);
                  },
                },
                t("switchboard.testOwner.send"),
              ),
            ),
          },
          h("p", null, t("switchboard.testOwner.target", { channel: d.id })),
          h("p", { class: "field-hint" }, t("switchboard.testOwner.hint")),
        )
      : null,
    !host
      ? h(
          "div",
          { class: "form-notice", "data-tone": "warn" },
          h("strong", null, t("switchboard.host.missing")),
          h("p", { class: "field-hint" }, t("switchboard.host.hint")),
        )
      : null,
    d.lastError
      ? h(
          "div",
          { class: "form-error" },
          h("strong", null, t("switchboard.detail.lastError")),
          h("p", null, d.lastError),
        )
      : null,
    h(
      "section",
      { class: "card" },
      h("h3", { class: "card-title" }, t("switchboard.detail.config")),
      h(
        "table",
        { class: "data-table channel-config-table" },
        h(
          "thead",
          null,
          h("tr", null, h("th", null, "Key"), h("th", null, "Value"), h("th", null, "Action")),
        ),
        h(
          "tbody",
          null,
          configEntries.map(([k, v]) => {
            const path = ["channels", channelId, k];
            const secretRef = d.secrets?.find((s) => s.key === k);
            const value = redactConfigView(secretRef ? secretRef.name : v, path);
            const valDisplay = secretRef
              ? `${value} (${secretRef.present ? "stored" : "missing"})`
              : typeof value === "object"
              ? JSON.stringify(value)
              : String(value ?? "");
            const referenceWarning = configReferenceWarning(secretRef ? secretRef.name : v, path);
            return h(
              "tr",
              { key: k },
              h("th", { scope: "row" }, k),
              h("td", null, valDisplay,
                referenceWarning ? h("p", { class: "field-hint", "data-tone": "warn", role: "status" }, t(`settings.cfg.${referenceWarning}`)) : null),
              h(
                "td",
                null,
                h(
                  "button",
                  {
                    type: "button",
                    class: "btn btn-quiet",
                    onClick: () => setEditTarget({ key: k, value: v }),
                  },
                  t("switchboard.action.edit"),
                ),
              ),
            );
          }),
        ),
      ),
    ),
    d.id === "matrix" && typeof d.config.e2ee === "object" && d.config.e2ee !== null && (d.config.e2ee as { mode?: string }).mode === "memory" && offered("channel.crypto") ? h(MatrixCryptoPanel, {}) : null,
    d.behaviour ? h(BehaviourPanel, { key: `${d.id}:${JSON.stringify(d.behaviour.layer)}`, data: d.behaviour, reload }) : null,
    d.linkHelp
      ? h(
          "section",
          { class: "card" },
          h("h3", { class: "card-title" }, t("switchboard.detail.linkHelp")),
          h("p", { class: "reading" }, d.linkHelp),
        )
      : null,
    d.restart
      ? h(
          "p",
          { class: "field-hint" },
          `${t("switchboard.detail.restart")}: ${d.restart}`,
        )
      : null,
    editTarget
      ? h(EditDialog, {
          channelId: d.id,
          initialKey: editTarget.key,
          initialValue: editTarget.value,
          onClose: () => setEditTarget(null),
          onSaved: () => {
            reload();
            onRefresh();
          },
        })
      : null,
  );
}

function SwitchboardContent({ sub }: { sub?: string }): View {
  const { state, reload } = useLoad(loadChannels, []);
  const [selectedId, setSelectedId] = useState<string | null>(sub ?? null);

  useEffect(() => {
    setSelectedId(sub ? sub : null);
  }, [sub]);

  if (state.status === "loading") return h(PageLoading, { label: t("state.loading") });
  if (state.status === "fail")
    return h(FailureState, {
      failure: state.failure,
      unavailable: t("state.unavailable.title"),
      onRetry: reload,
    });

  const { host, channels } = state.data;
  // `selectedId` drives the compact push navigation (list OR detail); the first channel is only the wide-layout default.
  const selected = selectedId || null;
  const shown = selected ?? channels[0]?.id ?? null;

  const select = (id: string): void => {
    setSelectedId(id);
    navigate(`/switchboard/${id}`);
  };

  const listPane = h(
    "div",
    { class: "channels-list" },
    channels.length === 0
      ? h(PageState, {
          state: "empty",
          title: t("switchboard.empty.title"),
          detail: t("switchboard.empty.body"),
        })
      : h(
          "ul",
          { class: "plain-list channels-items" },
          channels.map((c) =>
            h(
              "li",
              { key: c.id },
              h(
                "button",
                {
                  type: "button",
                  class: "nav-link",
                  "aria-current": shown === c.id ? "true" : undefined,
                  onClick: () => select(c.id),
                },
                h(
                  "div",
                  { class: "channel-item-info" },
                  h("strong", { class: "channel-item-title" }, c.displayName),
                  h(
                    "div",
                    { class: "chip-row" },
                    h(
                      Badge,
                      { tone: c.enabled ? "ok" : "neutral" },
                      c.enabled
                        ? t("switchboard.status.enabled")
                        : t("switchboard.status.disabled"),
                    ),
                    h(
                      Badge,
                      { tone: !host || c.state === "not-registered" ? "neutral" : healthTone(c.health) },
                      stateLabel(c.state, host),
                    ),
                  ),
                ),
              ),
            ),
          ),
        ),
  );

  const detailPane = shown
    ? h(DetailView, { key: shown, channelId: shown, host, onRefresh: reload })
    : h(
        "div",
        null,
        h(PageState, {
          state: "empty",
          title: t("switchboard.empty.title"),
          detail: t("switchboard.empty.body"),
        }),
      );

  return h(
    "div",
    { class: "switchboard" },
    h(ListDetail, {
      list: listPane,
      detail: detailPane,
      ...(shown !== null ? { empty: detailPane } : {}),
      selected: selected !== null,
      listLabel: t("switchboard.list.title"),
      detailLabel: t("switchboard.title"),
      onBack: () => {
        setSelectedId(null);
        navigate("/switchboard");
      },
    }),
  );
}

export function SwitchboardPage({ sub }: PageProps): View {
  const allowed = roleIn(currentRole(), ["owner", "admin"]);
  return h(
    Page,
    { title: t("switchboard.title"), lead: t("switchboard.intro"), width: "full" },
    allowed ? h(SwitchboardContent, sub !== undefined ? { sub } : {}) : h(PageState, { state: "forbidden" }),
  );
}
