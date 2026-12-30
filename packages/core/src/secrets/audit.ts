import { closeSync, fsyncSync, mkdirSync, openSync } from "node:fs";
import { hostname, userInfo } from "node:os";
import path from "node:path";
import type { SecurePath } from "@plur1bus/module-api";
import { appendLine } from "../append-line.ts";
import { createAuditChain, teeAuditSinks, type ChainRecord } from "../audit/chain.ts";
import { createSecretRedaction } from "./redaction.ts";
import { SecretError, type SecretPrincipal } from "./types.ts";
import type { Redactor } from "../logs/redact.ts";

export type AuditAction =
  | "secret.describe" | "secret.set" | "secret.get" | "secret.reveal" | "secret.delete" | "secret.list"
  | "secret.lease" | "secret.lease.read" | "secret.lease.revoke" | "secret.denied";

/** Only these keys, only primitives: the audit detail cannot carry a value even by mistake. */
const DETAIL_KEYS = ["backend", "purpose", "profileId", "leaseId", "ttlMs", "reason", "count", "method"] as const;
export type AuditDetail = Partial<Record<(typeof DETAIL_KEYS)[number], string | number | boolean>>;

export interface AuditEvent { action: AuditAction; target: string | null; principal: SecretPrincipal; detail?: AuditDetail }
/** Throws when the line could not be made durable: the store then refuses the operation (ruling R4). */
export interface AuditSink { record(e: AuditEvent): void }

export function sanitizeDetail(d: AuditDetail | undefined): AuditDetail {
  const out: AuditDetail = {};
  for (const k of DETAIL_KEYS) { const v = d?.[k]; if (typeof v === "string" || typeof v === "number" || typeof v === "boolean") out[k] = typeof v === "string" ? v.slice(0, 128) : v; }
  return out;
}

const ID_MAX = 128;
const idOf = (v: unknown): string | undefined => (typeof v === "string" && v ? v.slice(0, ID_MAX) : undefined);

/** Caller-supplied ids are capped, and a principal that is none of the three known kinds is never filed as `core`. */
const actorOf = (p: SecretPrincipal) => ({
  user: p.kind === "owner" ? (idOf(p.id) ?? userInfo().username) : p.kind === "agent" ? `agent:${idOf(p.agentId) ?? "unknown"}` : p.kind === "core" ? "core" : "unknown",
  host: hostname(),
});

/** The sink also learns the secret values this process holds (`registerSecret`), so `reason` and `purpose` cannot carry one. */
export interface FileAuditSink extends AuditSink { registerSecret(value: string): void }

/** `logs/audit.log`: the same line shape as crates/plur1bus/src/audit.rs (`{ at, actor, action, target, detail }`), one
 *  `O_APPEND` write per line, fsynced, private to the user. Live and manual registrations mask `detail` before the
 *  record reaches either file, so the chain and this legacy copy hold the same redacted line. */
export function createFileAuditSink(o: {
  file: string; secure: SecurePath; clock?: () => number; redactor?: Redactor;
}): FileAuditSink {
  const clock = o.clock ?? Date.now;
  const redaction = createSecretRedaction();
  const redactor = redaction.redactor();
  const legacy = { append(rec: ChainRecord) {
    mkdirSync(path.dirname(o.file), { recursive: true, mode: 0o700 });
    const fd = openSync(o.file, "a+", 0o600);
    try { o.secure(o.file); appendLine(fd, JSON.stringify(rec)); fsyncSync(fd); } finally { closeSync(fd); }
  } };
  const sink = teeAuditSinks(createAuditChain({ dir: path.dirname(o.file), securePath: p => { o.secure(p); } }), legacy);
  return {
    registerSecret: value => redaction.register(value),
    record(e) {
      try {
        const detail = o.redactor ? o.redactor.value(sanitizeDetail(e.detail)) : sanitizeDetail(e.detail);
        sink.append({ at: clock(), actor: actorOf(e.principal), action: e.action, target: e.target,
          detail: redactor.value(detail) });
      } catch { throw new SecretError("audit-unavailable", "the audit log cannot be written; no secret was released or changed"); }
    },
  };
}

/** For tests and for hosts without an audit file. */
export function createMemoryAuditSink(): AuditSink & { events: AuditEvent[]; failNext: boolean } {
  const self = {
    events: [] as AuditEvent[], failNext: false,
    record(e: AuditEvent) {
      if (self.failNext) { self.failNext = false; throw new SecretError("audit-unavailable", "the audit log cannot be written; no secret was released or changed"); }
      self.events.push({ ...e, detail: sanitizeDetail(e.detail) });
    },
  };
  return self;
}
