//! Multi-tenancy for [Laravel Rust](https://laravel.com/rust), in the spirit of stancl/tenancy and
//! spatie/laravel-multitenancy. The Rust counterpart of the `crenspire/tenancy` Go package: same
//! tables, same `TENANCY_*` variables, same commands.
//!
//! It identifies each request's tenant ([`IdentifyTenant`]: by domain, subdomain, header, path,
//! or a resolver of your own), runs the request as that tenant ([`current`], [`run`], [`each`],
//! [`central`]), and keeps tenants' data apart in one of two modes:
//!
//! - **single**: every tenant shares one database, and tenant-owned tables have a `tenant_id`
//!   column that [`scope`] and [`condition`] filter on and [`fill`] sets.
//! - **database**: every tenant has a database of its own, and while running as a tenant every
//!   query on the default connection runs on it ([`laravel::db::using_connection`]).
//!
//! Register the provider in `src/app.rs`:
//!
//! ```ignore
//! Application::configure().with_providers(|providers| {
//!     providers.add(crenspire_tenancy::TenancyServiceProvider::new());
//! })
//! ```
//!
//! This crate targets Laravel Rust 0.3, which is in beta; a framework release may break it.

#![deny(missing_docs)]
#![warn(missing_debug_implementations)]

mod cache;
mod commands;
mod config;
mod current;
mod database;
mod error;
mod extensions;
mod identify;
mod key;
mod migrations;
mod queue;
mod scope;
mod service;
mod tenant;

use laravel::config::{Config, Env};
use laravel::container::{Container, Registrar};
use laravel::foundation::ServiceProvider;
use laravel::http::Request;

pub use crate::cache::{CACHE_STORE_NAME, TenancyStore, TenantCache, cache, cache_key, cache_store, path};
pub use crate::config::{Identifier, KeyType, Mode, TenancyConfig};
pub use crate::current::{CONTEXT_KEY, LOG_KEY, carry, central, current, each, id, is_tenant, resume, run};
pub use crate::database::{connection_name, create_database, migrate};
pub use crate::error::{TenancyError, is_not_found};
pub use crate::extensions::{CommandFuture, DatabaseUrl, Lookup, Resolver, TenancyExtensions, TenantCommand};
pub use crate::identify::IdentifyTenant;
pub use crate::key::{TenantColumn, TenantKey};
pub use crate::migrations::{Migrate, MigrationFuture, TenantMigrations};
pub use crate::queue::TenantAware;
pub use crate::scope::{column, condition, condition_on, fill, key_column, scope, scoped, verify};
pub use crate::service::{Tenancy, tenancy};
pub use crate::tenant::{NewTenant, Tenant, add_domain, all, create, delete, find, find_by_domain, remove_domain};

laravel::db::migrations!(fn package_migrations = "database/migrations");

/// The package's migrations: the central `tenants` and `tenant_domains` tables, whose key type
/// `TENANCY_KEY_TYPE` decides when they run. The provider registers them.
#[must_use]
pub fn migrations() -> laravel::db::Migrations {
    package_migrations()
}

/// The package's service provider. Register it with `with_providers`, with the package's settings
/// that are Rust values ([`TenancyExtensions`]):
///
/// ```no_run
/// use crenspire_tenancy::{Lookup, TenancyServiceProvider};
/// use laravel::Application;
///
/// Application::configure().with_providers(|providers| {
///     providers.add(
///         TenancyServiceProvider::new()
///             .resolver(|request| request.header("x-team").map(|team| Lookup::Domain(team.to_owned()))),
///     );
/// });
/// ```
#[derive(Debug, Clone, Default)]
pub struct TenancyServiceProvider {
    extensions: TenancyExtensions,
}

impl TenancyServiceProvider {
    /// A provider with no Rust settings: every setting comes from the environment.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Find a request's tenant with `resolver`, for the `resolver` identifier. See
    /// [`TenancyExtensions::resolver`].
    #[must_use]
    pub fn resolver(mut self, resolver: impl Fn(&Request) -> Option<Lookup> + Send + Sync + 'static) -> Self {
        self.extensions.resolver(resolver);
        self
    }

    /// Return each tenant's database URL with `url`, in place of `TENANCY_DATABASE_URL_TEMPLATE`.
    /// See [`TenancyExtensions::database_url`].
    #[must_use]
    pub fn database_url(mut self, url: impl Fn(&Tenant) -> String + Send + Sync + 'static) -> Self {
        self.extensions.database_url(url);
        self
    }

    /// Add the migrations of each tenant's database in database mode. See
    /// [`TenancyExtensions::migrations`].
    #[must_use]
    pub fn migrations(mut self, migrations: TenantMigrations) -> Self {
        self.extensions.migrations(migrations);
        self
    }

    /// Let `tenants:run` run `T` as each tenant. See [`TenancyExtensions::command`].
    #[must_use]
    pub fn command<T: TenantCommand>(mut self) -> Self {
        self.extensions.command::<T>();
        self
    }
}

impl ServiceProvider for TenancyServiceProvider {
    fn config(&self, config: &mut Config, env: &Env) {
        config.discover(env!("CARGO_CRATE_NAME"), env);
        crate::cache::define_store(&mut config.cache);
    }

    fn register(&self, app: &mut Registrar) {
        app.instance(self.extensions.clone());
        app.singleton(|app: Container| async move {
            let config = app.config().section::<TenancyConfig>().clone();
            let extensions = app.resolve::<TenancyExtensions>().await?;

            Tenancy::new(config, extensions).map_err(|problems| laravel::abort_with(500, problems))
        });
        app.migrations().add(migrations());
        app.cache()
            .extend(CACHE_STORE_NAME, |_app, _definition| async { Ok(TenancyStore) });
        app.discover(env!("CARGO_CRATE_NAME"));

        for group in app.config().section::<TenancyConfig>().middleware_groups() {
            match group {
                config::MiddlewareGroup::Global => {
                    app.middleware().append(IdentifyTenant::new());
                }
                config::MiddlewareGroup::Web => {
                    app.middleware().web(|web| {
                        web.append(IdentifyTenant::new());
                    });
                }
                config::MiddlewareGroup::Api => {
                    app.middleware().api(|api| {
                        api.append(IdentifyTenant::new());
                    });
                }
            }
        }
    }

    async fn boot(&self, app: &Container) -> laravel::Result<()> {
        // Building the service checks the settings, so a misconfiguration stops the application.
        app.resolve::<Tenancy>().await?;

        Ok(())
    }
}
