//! Running queued jobs as the tenant that dispatched them.

use laravel::context;
use laravel::queue::{Attempt, Middleware, Next};

use crate::current::CONTEXT_KEY;
use crate::service::tenancy;

/// Job middleware that runs a job as the tenant it was dispatched as.
///
/// Laravel serializes a context's hidden values into every job dispatched from it, and as a
/// tenant the context carries the tenant's key, so a job only needs this middleware to run as
/// the tenant again, on its database in database mode. Laravel has no global job middleware, so
/// list it on each tenant-aware job:
///
/// ```ignore
/// use crenspire_tenancy::TenantAware;
/// use laravel::queue::{IntoMiddleware, job};
///
/// #[job]
/// impl SendReport {
///     fn middleware(&self) -> impl IntoMiddleware {
///         TenantAware
///     }
///
///     async fn handle(self) -> laravel::Result<()> {
///         // crenspire_tenancy::current() is the dispatching tenant...
///         Ok(())
///     }
/// }
/// ```
///
/// A job whose tenant was deleted is deleted from the queue rather than retried.
#[derive(Debug, Clone, Copy, Default)]
pub struct TenantAware;

impl Middleware for TenantAware {
    async fn handle(self, attempt: &Attempt, next: Next) -> laravel::Result<()> {
        if crate::current::is_tenant() {
            return next.run().await;
        }
        let Some(key) = context::get_hidden::<String>(CONTEXT_KEY).filter(|key| !key.is_empty()) else {
            return next.run().await;
        };
        let tenancy = tenancy().await?;
        let tenant = match tenancy.find(&key).await {
            Ok(tenant) => tenant,
            Err(error) if crate::error::is_not_found(&error) => {
                attempt.delete();
                return Ok(());
            }
            Err(error) => return Err(error),
        };

        tenancy.run(tenant, next.run()).await?
    }
}
