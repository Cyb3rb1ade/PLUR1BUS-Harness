// The egress service (B4): one object the rest of the core asks before it talks to the network. It compiles the live
// configuration on each call (so `egress.*` config changes apply without a restart), owns the decision counters and
// wraps the one guarded HTTP client with the gate, so redirects are re-checked and the connect is pinned to the vetted IP.
import type { DecisionShadow } from "../shadow/compare.ts";
import { modelDownloadPolicy } from "./model-downloads.ts";
import { WebFailure } from "../tools/web/failure.ts";
import { makeAddressPolicy, resolveGuarded, systemResolver, type Resolver } from "../tools/web/guard.ts";
import { guardedRequest, type HttpOptions, type HttpResponse } from "../tools/web/http.ts";
import { createGate, bareHost, isLoopbackHost, effectivePort, type DenyReason, type Decision } from "./gate.ts";
import { compileEgressPolicy, hostAllowed, type EgressConfig, type EgressPolicy } from "./policy.ts";

export interface EgressStatus {
  policy: { allowHosts: string[]; allowPorts: number[]; allowLoopback: boolean; valid: boolean; errors: string[] };
  decisions: { allowed: number; denied: number; byReason: Record<string, number> };
  since: string;
}

export type DryRun =
  | { allowed: true; host: string; port: number; address: string; family: 4 | 6 }
  | { allowed: false; reason: DenyReason; message: string };

export interface Egress {
  /**
   * The guarded request: every hop (first and redirects) passes the gate and the SSRF range check, then connects to the
   * pinned IP. GET by default (web.fetch); `method`, `headers` and a capped `body` make it the POST-capable variant for
   * harness-owned provider calls (model APIs), which never follow a redirect.
   */
  request(url: string, options: Omit<HttpOptions, "resolver" | "policy" | "gate">): Promise<HttpResponse>;
  /** Judge one URL without connecting. */
  decide(url: string, options?: { purpose: 'a2a' }): Promise<DryRun>;
  status(): EgressStatus;
}

export interface EgressOptions {
  config: () => EgressConfig;
  resolver?: Resolver;
  now?: () => number;
  shadow?: DecisionShadow;
}

export function createEgress(o: EgressOptions): Egress {
  const resolver = o.resolver ?? systemResolver;
  const since = new Date((o.now ?? Date.now)()).toISOString();
  let allowed = 0;
  const denied: Record<string, number> = {};
  const record = (d: Decision): void => {
    if (d.allowed) allowed++;
    else denied[d.reason] = (denied[d.reason] ?? 0) + 1;
  };
  // RULING: the SSRF range check never relaxes through egress config; loopback is admitted below only via allowLoopback.
  const loopback = makeAddressPolicy(["127.0.0.0/8", "::1/128"]).allow;
  const tailnet = makeAddressPolicy(["100.64.0.0/10", "fd7a:115c:a1e0::/48"]).allow;
  const metadata = makeAddressPolicy(["100.100.100.200/32"]).allow;
  // Only a host that is itself a loopback spelling may resolve to loopback: a public name answering 127.0.0.1 (alone or
  // beside a public record) is a private-address refusal, so allowLoopback cannot be used for rebinding.
  const addressPolicy = (p: EgressPolicy, a2a = false) => ({ allow: [], deny: metadata, forHost: (h: string) =>
    p.allowLoopback && isLoopbackHost(h) ? loopback : a2a && hostAllowed(p, h, { exactOnly: true }) ? tailnet : [] });

  return {
    async request(url, options) {
      const config = o.config();
      const policy = compileEgressPolicy(options.modelDownload ? modelDownloadPolicy(config) : config);
      try {
        return await guardedRequest(url, { ...options, resolver, policy: addressPolicy(policy), gate: createGate(policy, { onDecision: record }) });
      } catch (err) {
        if (err instanceof WebFailure && err.code === "private-address") record({ allowed: false, reason: "private-address" });
        throw err;
      }
    },
    async decide(raw, options) {
      const config = o.config();
      const revision = o.shadow?.revision() ?? null;
      const policy = compileEgressPolicy(config);
      const gate = createGate(policy, { onDecision: record });
      let url: URL | undefined;
      let resolution: { host: string; answers?: Awaited<ReturnType<Resolver>> } | undefined;
      const observedResolver: Resolver = async host => {
        resolution = { host };
        const answers = await resolver(host);
        if (answers.length <= 64) resolution.answers = answers.map(({ address, family }) => ({ address, family }));
        else resolution = undefined;
        return answers;
      };
      const finish = (decision: DryRun): DryRun => {
        if (o.shadow) {
          const facts = {
            config: { allowHosts: config.allowHosts, allowPorts: config.allowPorts, allowLoopback: config.allowLoopback },
            url: url ? { scheme: url.protocol.slice(0, -1), hostname: url.hostname, port: url.port === "" ? null : Number(url.port), credentials: !!(url.username || url.password) } : null,
            a2a: options?.purpose === "a2a", resolution,
          };
          const comparable = decision.allowed ? decision : { allowed: false, reason: decision.reason };
          o.shadow.submit("egress", revision, facts, comparable, decision.allowed ? "allowed" : decision.reason);
        }
        return decision;
      };
      try {
        url = new URL(raw);
      } catch {
        record({ allowed: false, reason: "invalid-url" });
        return finish({ allowed: false, reason: "invalid-url", message: "not a valid URL" });
      }
      try {
        gate.beforeResolve(url);
        if (options?.purpose === "a2a" && !hostAllowed(policy, bareHost(url), { exactOnly: true })) {
          record({ allowed: false, reason: "host-not-allowed" });
          return finish({ allowed: false, reason: "host-not-allowed", message: "A2A requires an exact allowed host name or IP literal" });
        }
        const pin = await resolveGuarded(url.hostname, o.shadow ? observedResolver : resolver, addressPolicy(policy, options?.purpose === 'a2a'));
        gate.afterResolve(url, pin);
        return finish({ allowed: true, host: bareHost(url), port: effectivePort(url), address: pin.address, family: pin.family });
      } catch (err) {
        if (err instanceof WebFailure) {
          const reason = (err as { reason?: DenyReason }).reason ?? (err.code === "private-address" ? "private-address" : err.code === "not-found" ? "not-found" : "invalid-url");
          if (reason === "private-address") record({ allowed: false, reason });
          return finish({ allowed: false, reason, message: err.message });
        }
        throw err;
      }
    },
    status() {
      const p = compileEgressPolicy(o.config());
      return {
        policy: { allowHosts: [...p.allowHosts], allowPorts: [...p.allowPorts], allowLoopback: p.allowLoopback, valid: p.errors.length === 0, errors: [...p.errors] },
        decisions: { allowed, denied: Object.values(denied).reduce((a, b) => a + b, 0), byReason: { ...denied } },
        since,
      };
    },
  };
}
