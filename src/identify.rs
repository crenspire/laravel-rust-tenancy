//! The middleware that identifies each request's tenant.

use laravel::http::{Middleware, Next, Request, Response};

use crate::config::Identifier;
use crate::extensions::Lookup;
use crate::service::{Tenancy, tenancy};
use crate::tenant::Tenant;

/// The middleware that finds each request's tenant and runs the rest of the request as that
/// tenant, as [`run`](crate::run) does. It tries each identifier of `TENANCY_IDENTIFY` in order,
/// and the first that the request carries decides:
///
/// - a request that names an existing tenant runs as it (a domain or subdomain that no tenant
///   owns lets the next identifier try);
/// - a request that names a tenant that doesn't exist, or names none on a host outside
///   `TENANCY_CENTRAL_DOMAINS`, answers with `TENANCY_NOT_FOUND_STATUS` (`404`), or runs as no
///   tenant when that status is `0`;
/// - a request on a central domain that names no tenant runs as no tenant.
///
/// Attach it to your tenant routes, or add it everywhere with `TENANCY_MIDDLEWARE`:
///
/// ```no_run
/// use crenspire_tenancy::IdentifyTenant;
/// # use laravel::routing::Router;
/// # async fn dashboard() -> &'static str { "" }
///
/// # fn routes(route: &mut Router) {
/// route.middleware(IdentifyTenant::new()).group(|route| {
///     route.get("/dashboard", dashboard);
/// });
/// # }
/// ```
///
/// In database mode, run it before anything that reads the signed-in user, so the user is read
/// from the tenant's database.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct IdentifyTenant {
    optional: bool,
}

impl IdentifyTenant {
    /// The middleware, which answers with `TENANCY_NOT_FOUND_STATUS` when a request on a host
    /// that isn't central names no tenant.
    #[must_use]
    pub const fn new() -> Self {
        Self { optional: false }
    }

    /// The middleware, letting requests that name no tenant through as no tenant on every host.
    #[must_use]
    pub const fn optional() -> Self {
        Self { optional: true }
    }
}

/// What a request named.
enum Identified {
    /// The request names this tenant.
    Tenant(Tenant),
    /// The request names no tenant.
    Nothing,
    /// The request names a tenant that doesn't exist.
    Missing,
}

impl Middleware for IdentifyTenant {
    async fn handle(&self, request: Request, next: Next) -> laravel::Result<Response> {
        // A request that an earlier `IdentifyTenant` already identified keeps its tenant.
        if crate::current::is_tenant() {
            return Ok(next.run(request).await);
        }

        let tenancy = tenancy().await?;
        let host = request.host().to_ascii_lowercase();
        let identified = tenancy.identify(&request, &host).await?;
        let status = tenancy.config.not_found_status;
        match identified {
            Identified::Tenant(tenant) => tenancy.run(tenant, next.run(request)).await,
            Identified::Nothing if self.optional || tenancy.config.is_central(&host) => Ok(next.run(request).await),
            Identified::Nothing | Identified::Missing if status == 0 => Ok(next.run(request).await),
            Identified::Nothing | Identified::Missing => Err(laravel::abort(status)),
        }
    }
}

impl Tenancy {
    /// Find the tenant that `request` names.
    async fn identify(&self, request: &Request, host: &str) -> laravel::Result<Identified> {
        // A host that no tenant owns may still be a tenant's subdomain, so a domain that isn't
        // found lets the next identifier try.
        let mut missing = false;
        for identifier in &self.identifiers {
            let found = match identifier {
                Identifier::Domain => {
                    if host.is_empty() || self.config.is_central(host) {
                        continue;
                    }
                    self.find_by_domain(host).await
                }
                Identifier::Subdomain => {
                    let Some(label) = self.subdomain(host) else {
                        continue;
                    };
                    self.find_by_domain(&label).await
                }
                Identifier::Header => {
                    let Some(key) = request.header(self.config.header.as_str()).map(str::trim) else {
                        continue;
                    };
                    if key.is_empty() {
                        continue;
                    }
                    self.find(key).await
                }
                Identifier::Path => {
                    let Some(key) = self.path_key(request) else {
                        continue;
                    };
                    self.find(key).await
                }
                Identifier::Resolver => {
                    let Some(resolver) = &self.extensions.resolver else {
                        continue;
                    };
                    match resolver(request) {
                        None => continue,
                        Some(Lookup::Tenant(tenant)) => return Ok(Identified::Tenant(tenant)),
                        Some(Lookup::Key(key)) => self.find(key).await,
                        Some(Lookup::Domain(domain)) => self.find_by_domain(&domain).await,
                    }
                }
            };
            match found {
                Ok(tenant) => return Ok(Identified::Tenant(tenant)),
                Err(error) if crate::error::is_not_found(&error) => {
                    if matches!(identifier, Identifier::Domain | Identifier::Subdomain) {
                        missing = true;
                        continue;
                    }
                    return Ok(Identified::Missing);
                }
                Err(error) => return Err(error),
            }
        }

        Ok(if missing {
            Identified::Missing
        } else {
            Identified::Nothing
        })
    }

    /// The label of `host` before one of the central domains, such as `acme` for
    /// `acme.example.com`.
    fn subdomain(&self, host: &str) -> Option<String> {
        self.config.central_domains().find_map(|central| {
            let label = host.strip_suffix(&format!(".{central}"))?;
            (!label.is_empty() && !label.contains('.')).then(|| label.to_owned())
        })
    }

    /// The tenant key in the route parameter, or before routing (in global middleware), the
    /// path's first segment.
    fn path_key(&self, request: &Request) -> Option<String> {
        if request.current_route().is_some() {
            return request
                .route(&self.config.path_parameter)
                .map(str::trim)
                .filter(|key| !key.is_empty())
                .map(str::to_owned);
        }

        request
            .path()
            .trim_start_matches('/')
            .split('/')
            .next()
            .filter(|segment| !segment.is_empty())
            .map(str::to_owned)
    }
}
