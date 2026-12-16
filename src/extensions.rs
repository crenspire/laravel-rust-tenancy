//! What an application registers in Rust rather than in the environment: a resolver, a
//! database URL function, tenant migrations, and tenant commands.

use std::collections::BTreeMap;
use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use laravel::console::{Console, clap};
use laravel::http::Request;

use crate::migrations::TenantMigrations;
use crate::tenant::Tenant;

/// What a [resolver](TenancyExtensions::resolver) found in a request.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum Lookup {
    /// A tenant's key, such as one from a query string or a JWT claim, looked up in `tenants`.
    Key(String),
    /// A domain or subdomain label, looked up in `tenant_domains`.
    Domain(String),
    /// The tenant itself, when the resolver already has it.
    Tenant(Tenant),
}

/// A function that reads which tenant a request names, for the `resolver` identifier. It returns
/// `None` when the request names no tenant.
pub type Resolver = Arc<dyn Fn(&Request) -> Option<Lookup> + Send + Sync>;

/// A function that returns a tenant's database URL in database mode, in place of
/// `TENANCY_DATABASE_URL_TEMPLATE`.
pub type DatabaseUrl = Arc<dyn Fn(&Tenant) -> String + Send + Sync>;

/// The future of a tenant command.
pub type CommandFuture<'c> = Pin<Box<dyn Future<Output = laravel::Result<()>> + Send + 'c>>;

/// Parses a tenant command's arguments and runs it.
pub(crate) type RunCommand = for<'c> fn(Vec<String>, &'c mut Console) -> CommandFuture<'c>;

/// A command that `tenants:run` may run as each tenant.
///
/// Laravel has no API for a command to run another command in the same process, so a tenant
/// command is a [`clap::Parser`] struct registered with
/// [`TenancyServiceProvider::command`](crate::TenancyServiceProvider::command), rather than one of
/// the application's `#[command]` functions:
///
/// ```no_run
/// use crenspire_tenancy::TenantCommand;
/// use laravel::console::{Console, clap};
///
/// /// Send the monthly reports.
/// #[derive(clap::Parser)]
/// #[command(name = "reports:send")]
/// pub struct SendReports {
///     /// Only reports of this kind.
///     #[arg(long)]
///     kind: Option<String>,
/// }
///
/// impl TenantCommand for SendReports {
///     async fn handle(self, console: &mut Console) -> laravel::Result<()> {
///         console.info("Sending...");
///
///         Ok(())
///     }
/// }
/// ```
pub trait TenantCommand: clap::Parser + Send + 'static {
    /// Run the command as the current tenant.
    fn handle(self, console: &mut Console) -> impl Future<Output = laravel::Result<()>> + Send;
}

fn run_command<T: TenantCommand>(arguments: Vec<String>, console: &mut Console) -> CommandFuture<'_> {
    Box::pin(async move {
        let command = T::try_parse_from(arguments).map_err(|error| laravel::Error::msg(error.to_string()))?;

        command.handle(console).await
    })
}

/// The package's settings that are Rust values rather than environment variables. Set them on the
/// [`TenancyServiceProvider`](crate::TenancyServiceProvider):
///
/// ```no_run
/// use crenspire_tenancy::{Lookup, TenancyServiceProvider};
/// # fn configure(builder: laravel::foundation::ApplicationBuilder) -> laravel::foundation::ApplicationBuilder {
/// builder.with_providers(|providers| {
///     providers.add(
///         TenancyServiceProvider::new()
///             .resolver(|request| request.header("x-team").map(|team| Lookup::Domain(team.to_owned())))
///             .database_url(|tenant| format!("postgres://app@db/{}", tenant.id)),
///     );
/// })
/// # }
/// ```
#[derive(Default, Clone)]
pub struct TenancyExtensions {
    pub(crate) resolver: Option<Resolver>,
    pub(crate) database_url: Option<DatabaseUrl>,
    pub(crate) migrations: TenantMigrations,
    pub(crate) commands: BTreeMap<String, RunCommand>,
}

impl TenancyExtensions {
    /// Find a request's tenant with `resolver`, for the `resolver` identifier. When
    /// `TENANCY_IDENTIFY` is unset, registering a resolver makes it the only identifier.
    pub fn resolver(&mut self, resolver: impl Fn(&Request) -> Option<Lookup> + Send + Sync + 'static) -> &mut Self {
        self.resolver = Some(Arc::new(resolver));
        self
    }

    /// Return each tenant's database URL with `url`, in place of `TENANCY_DATABASE_URL_TEMPLATE`,
    /// such as a URL kept in the tenant's data.
    pub fn database_url(&mut self, url: impl Fn(&Tenant) -> String + Send + Sync + 'static) -> &mut Self {
        self.database_url = Some(Arc::new(url));
        self
    }

    /// Add the migrations of each tenant's database in database mode, which `tenants:migrate`
    /// runs. The application's own migrations run on the central database.
    pub fn migrations(&mut self, migrations: TenantMigrations) -> &mut Self {
        self.migrations.extend(migrations);
        self
    }

    /// Let `tenants:run` run `T` as each tenant, under the name its `#[command(name = ..)]`
    /// gives.
    pub fn command<T: TenantCommand>(&mut self) -> &mut Self {
        let name = <T as clap::CommandFactory>::command().get_name().to_owned();
        self.commands.insert(name, run_command::<T>);
        self
    }

    /// The registered tenant migrations.
    #[must_use]
    pub const fn tenant_migrations(&self) -> &TenantMigrations {
        &self.migrations
    }

    /// The names of the registered tenant commands.
    #[must_use]
    pub fn command_names(&self) -> Vec<&str> {
        self.commands.keys().map(String::as_str).collect()
    }

    /// Whether a resolver is registered.
    #[must_use]
    pub const fn has_resolver(&self) -> bool {
        self.resolver.is_some()
    }

    /// Whether a database URL function is registered.
    #[must_use]
    pub const fn has_database_url(&self) -> bool {
        self.database_url.is_some()
    }
}

impl fmt::Debug for TenancyExtensions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TenancyExtensions")
            .field("resolver", &self.resolver.is_some())
            .field("database_url", &self.database_url.is_some())
            .field("migrations", &self.migrations)
            .field("commands", &self.command_names())
            .finish()
    }
}
