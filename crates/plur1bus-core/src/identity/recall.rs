//! `identity/recall.ts`: the recall scope provider (reads take the union, writes always take one canonical principal) over the
//! little the identity service has to answer for it.
use super::error::{IdentityError, IdentityErrorCode};
use super::principals::{derive_user_principal, is_user_principal};

/// What the provider reads from the identity service: `IdentityService.resolvePrincipals`. A v2 principal, then the v1
/// principals of every currently linked handle; `not-found` for an unknown harness principal.
pub trait PrincipalResolver {
    /// The v2 principal followed by the linked v1 principals.
    fn resolve_principals(&self, user_v2: &str) -> Result<Vec<String>, IdentityError>;
}

/// `RecallScopeProvider`: the engine integration port.
pub trait RecallScopeProvider {
    /// The principals a read covers.
    fn resolve_principals(&self, user_v2: &str) -> Result<Vec<String>, IdentityError>;
    /// The one principal a write is stored under.
    fn capture_principal(&self, user_v2: &str) -> Result<String, IdentityError>;
}

/// The provider over a service.
#[derive(Clone, Debug)]
pub struct ServiceRecallScopeProvider<S> {
    service: S,
}

/// `createRecallScopeProvider(service)`.
pub fn create_recall_scope_provider<S: PrincipalResolver>(
    service: S,
) -> ServiceRecallScopeProvider<S> {
    ServiceRecallScopeProvider { service }
}

impl<S: PrincipalResolver> RecallScopeProvider for ServiceRecallScopeProvider<S> {
    fn resolve_principals(&self, user_v2: &str) -> Result<Vec<String>, IdentityError> {
        self.service.resolve_principals(user_v2)
    }

    fn capture_principal(&self, user_v2: &str) -> Result<String, IdentityError> {
        if !is_user_principal(user_v2) || !user_v2.starts_with("user:v2:") {
            return Err(IdentityError::new(
                IdentityErrorCode::InvalidParams,
                "expected v2 principal",
            ));
        }
        self.service.resolve_principals(user_v2)?; // require a known harness user
        Ok(user_v2.to_owned())
    }
}

/// A provider that also knows the installation owner: `createRecallScopeProvider(service, owner)`. They are known by
/// `run/core.token` and have no row in `humans`, so the service does not know them. `terminal` is the key their terminal
/// still writes under beside their own, if any.
#[derive(Clone, Debug)]
pub struct WithInstallationOwner<P, F> {
    provider: P,
    owner: String,
    terminal: F,
}

/// Adds the person `id` to `provider` as its installation owner.
pub fn with_installation_owner<P: RecallScopeProvider, F: Fn() -> Option<String>>(
    provider: P,
    id: &str,
    terminal: F,
) -> Result<WithInstallationOwner<P, F>, IdentityError> {
    Ok(WithInstallationOwner {
        provider,
        owner: derive_user_principal(id)?,
        terminal,
    })
}

impl<P: RecallScopeProvider, F: Fn() -> Option<String>> RecallScopeProvider
    for WithInstallationOwner<P, F>
{
    fn resolve_principals(&self, user_v2: &str) -> Result<Vec<String>, IdentityError> {
        if user_v2 != self.owner {
            return self.provider.resolve_principals(user_v2);
        }
        Ok([Some(self.owner.clone()), (self.terminal)()]
            .into_iter()
            .flatten()
            .collect())
    }

    fn capture_principal(&self, user_v2: &str) -> Result<String, IdentityError> {
        if user_v2 != self.owner {
            return self.provider.capture_principal(user_v2);
        }
        Ok(self.owner.clone())
    }
}
