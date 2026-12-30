import type { IdentityService } from "./service.ts";
import { deriveUserPrincipal, isUserPrincipal } from "./principals.ts";
import { IdentityError } from "./store.ts";

/** Engine integration port. Reads take the union; writes always take one canonical principal. */
export interface RecallScopeProvider {
  resolvePrincipals(userV2: string): string[];
  capturePrincipal(userV2: string): string;
}
/** The installation owner is known by run/core.token (rbac/guard.ts, R8) and has no row in `humans`, so the service does not know them.
 *  `terminal`: the key their terminal still writes under beside their own, or null. */
export interface InstallationOwner { id: string; terminal: () => string | null }
export function createRecallScopeProvider(service: IdentityService, owner?: InstallationOwner): RecallScopeProvider {
  const own = owner && deriveUserPrincipal(owner.id);
  const resolvePrincipals = (userV2: string): string[] => {
    if (!owner || userV2 !== own) return service.resolvePrincipals(userV2);
    const terminal = owner.terminal();
    return terminal ? [userV2, terminal] : [userV2];
  };
  return {
    resolvePrincipals,
    capturePrincipal(userV2) {
      if (!isUserPrincipal(userV2) || !userV2.startsWith("user:v2:")) throw new IdentityError("invalid-params", "expected v2 principal");
      resolvePrincipals(userV2); // require a known harness user
      return userV2;
    },
  };
}
