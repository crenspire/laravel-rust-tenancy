//! The current tenant, and running code as a tenant.

use std::future::Future;
use std::sync::Arc;

use laravel::context::{self, Context};
use laravel::db;

use crate::config::Mode;
use crate::key::TenantKey;
use crate::service::{Tenancy, tenancy};
use crate::tenant::Tenant;

/// The log value that every log line written as a tenant carries, holding the tenant's key.
pub const LOG_KEY: &str = "tenant";

/// The hidden context value that carries the tenant's key into queued jobs and queued listeners.
/// Laravel serializes a context's hidden values with each job dispatched from it, and
/// [`TenantAware`](crate::TenantAware) and [`resume`] read this one back.
pub const CONTEXT_KEY: &str = "tenancy.tenant";

/// What running as a tenant carries.
#[derive(Debug)]
pub(crate) struct State {
    pub(crate) tenant: Tenant,
    /// In database mode, the connection the tenant was entered from, which holds the `tenants`
    /// tables. `None` in single mode, and as no tenant.
    pub(crate) central: Option<String>,
}

tokio::task_local! {
    static STATE: Option<Arc<State>>;
}

pub(crate) fn state() -> Option<Arc<State>> {
    STATE.try_with(Clone::clone).ok().flatten()
}

/// The tenant the current code runs as: behind [`IdentifyTenant`](crate::IdentifyTenant), inside
/// [`run`], or in a job behind [`TenantAware`](crate::TenantAware).
///
/// The tenant lives in a Tokio task-local, so a task you spawn starts as no tenant. Wrap its
/// future in [`carry`] to keep the tenant: `laravel::task::spawn(crenspire_tenancy::carry(work))`.
#[must_use]
pub fn current() -> Option<Tenant> {
    state().map(|state| state.tenant.clone())
}

/// The key of the tenant the current code runs as.
#[must_use]
pub fn id() -> Option<TenantKey> {
    state().map(|state| state.tenant.id.clone())
}

/// Whether the current code runs as a tenant.
#[must_use]
pub fn is_tenant() -> bool {
    state().is_some()
}

/// Run `future` as `tenant`: [`current`] returns the tenant, log lines and queued jobs carry its
/// key, and in database mode every query on the default connection, including the query
/// builder's and your models', runs on the tenant's database.
///
/// ```no_run
/// # async fn send_reports() {}
/// # async fn example(tenant: crenspire_tenancy::Tenant) -> laravel::Result<()> {
/// crenspire_tenancy::run(tenant, send_reports()).await?;
/// # Ok(()) }
/// ```
///
/// # Errors
///
/// Fails when the package isn't registered, or in database mode when the tenant's connection
/// can't be registered. The future's own result is returned inside `Ok`.
pub async fn run<F: Future>(tenant: Tenant, future: F) -> laravel::Result<F::Output> {
    tenancy().await?.run(tenant, future).await
}

/// Run `work` as every tenant in turn, in the order of their keys, and stop at the first error.
///
/// ```no_run
/// # async fn example() -> laravel::Result<()> {
/// crenspire_tenancy::each(async |tenant| {
///     // Send this tenant's reports; queries here use the tenant's database.
///     let _ = &tenant.id;
///
///     Ok(())
/// })
/// .await?;
/// # Ok(()) }
/// ```
///
/// # Errors
///
/// Returns the first error from reading the tenants, entering one, or `work`.
pub async fn each(mut work: impl AsyncFnMut(Tenant) -> laravel::Result<()>) -> laravel::Result<()> {
    let tenancy = tenancy().await?;
    for tenant in tenancy.all().await? {
        tenancy.run(tenant.clone(), work(tenant)).await??;
    }

    Ok(())
}

/// Run `future` as no tenant, on the central database, such as to read a central table while
/// serving a tenant's request in database mode.
///
/// # Errors
///
/// Fails when the package isn't registered.
pub async fn central<F: Future>(future: F) -> laravel::Result<F::Output> {
    let Some(state) = state() else {
        return Ok(future.await);
    };
    let _context = ContextGuard::set(None);
    let future = STATE.scope(None, future);

    Ok(match &state.central {
        Some(name) => db::using_connection(name.clone(), future).await,
        None => future.await,
    })
}

/// Wrap `future` so it runs as the current tenant wherever it's polled, such as in a task you
/// spawn with `laravel::task::spawn`, which carries Laravel's context and the database
/// connection but not the tenant.
pub fn carry<F: Future>(future: F) -> impl Future<Output = F::Output> {
    STATE.scope(state(), future)
}

/// Run `future` as the tenant whose key the context's hidden values carry, as they do in a job
/// or a queued listener dispatched as a tenant. It runs `future` as it is when the code already
/// runs as a tenant, or the context carries no tenant.
///
/// Queued listeners have no middleware, so wrap their work in `resume`:
///
/// ```no_run
/// # async fn send_invoice() -> laravel::Result<()> { Ok(()) }
/// # async fn example() -> laravel::Result<()> {
/// crenspire_tenancy::resume(send_invoice()).await??;
/// # Ok(()) }
/// ```
///
/// # Errors
///
/// Returns [`TenancyError::NotFound`](crate::TenancyError::NotFound) when the tenant no longer
/// exists.
pub async fn resume<F: Future>(future: F) -> laravel::Result<F::Output> {
    if state().is_some() {
        return Ok(future.await);
    }
    let Some(key) = context::get_hidden::<String>(CONTEXT_KEY).filter(|key| !key.is_empty()) else {
        return Ok(future.await);
    };
    let tenancy = tenancy().await?;
    let tenant = tenancy.find(&key).await?;

    tenancy.run(tenant, future).await
}

impl Tenancy {
    /// Run `future` as `tenant`, as the crate's [`run`] does.
    ///
    /// # Errors
    ///
    /// In database mode, fails when the tenant's connection can't be registered.
    pub async fn run<F: Future>(&self, tenant: Tenant, future: F) -> laravel::Result<F::Output> {
        let outer = state();
        let (central, connection) = match self.config.mode {
            Mode::Single => (None, None),
            Mode::Database => {
                // The connection the tenant is entered from is central, unless the code already
                // runs as another tenant.
                let central = outer
                    .and_then(|outer| outer.central.clone())
                    .unwrap_or_else(|| db::manager().default_connection_name());
                let connection = self.connect(&tenant, &central)?;
                (Some(central), Some(connection))
            }
        };

        let _context = ContextGuard::set(Some(tenant.id.to_string()));
        let future = STATE.scope(Some(Arc::new(State { tenant, central })), future);

        Ok(match connection {
            Some(name) => db::using_connection(name, future).await,
            None => future.await,
        })
    }
}

/// Sets the context's tenant values for as long as it lives, and puts the previous ones back
/// when it drops, even when the future it guards is cancelled or panics.
struct ContextGuard {
    logged: Option<serde_json::Value>,
    hidden: Option<serde_json::Value>,
}

impl ContextGuard {
    fn set(key: Option<String>) -> Self {
        let guard = Self {
            logged: context::get(LOG_KEY),
            hidden: context::get_hidden(CONTEXT_KEY),
        };
        match key {
            Some(key) => {
                context::add(LOG_KEY, &key);
                context::add_hidden(CONTEXT_KEY, &key);
            }
            None => {
                context::forget(LOG_KEY);
                context::forget_hidden(CONTEXT_KEY);
            }
        }

        guard
    }
}

impl Drop for ContextGuard {
    fn drop(&mut self) {
        if Context::current().is_none() {
            return;
        }
        match self.logged.take() {
            Some(value) => context::add(LOG_KEY, value),
            None => context::forget(LOG_KEY),
        }
        match self.hidden.take() {
            Some(value) => context::add_hidden(CONTEXT_KEY, value),
            None => context::forget_hidden(CONTEXT_KEY),
        }
    }
}
