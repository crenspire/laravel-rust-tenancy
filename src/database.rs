//! Database per tenant mode: each tenant's connection, database, and migrations.
//!
//! Laravel Rust lets a package switch the database a request uses without touching the
//! application's code: [`DatabaseManager::add_connection`] registers a named connection at
//! runtime (its pool opens on the first query), and [`db::using_connection`] makes it the default
//! connection while a future runs, for raw queries, the query builder, models, transactions, and
//! validation rules alike. The package registers one connection per tenant, named `tenant_{id}`,
//! and runs the request, command, or job inside `using_connection`.

use std::fmt;

use laravel::config::database::ConnectionConfig;
use laravel::db::{self, AssertSqlSafe, Connection, DatabaseManager};

use crate::config::{Mode, TenancyConfig};
use crate::error::TenancyError;
use crate::key::TenantKey;
use crate::service::{Tenancy, tenancy};
use crate::tenant::Tenant;

/// The name of the connection that the package registers for the tenant whose key is `id`.
#[must_use]
pub fn connection_name(id: &TenantKey) -> String {
    format!("tenant_{id}")
}

impl Tenancy {
    /// The database URL of `tenant` in database mode, from the registered
    /// [`database_url`](crate::TenancyExtensions::database_url) function or
    /// `TENANCY_DATABASE_URL_TEMPLATE`.
    #[must_use]
    pub fn database_url(&self, tenant: &Tenant) -> String {
        if let Some(url) = &self.extensions.database_url {
            return url(tenant);
        }
        let template = self.config.database_url_template.as_deref().unwrap_or_default();

        TenancyConfig::fill(template, &tenant.id.to_string())
    }

    /// Register the connection of `tenant`'s database, if it isn't registered yet, and return its
    /// name. The connection opens its pool on its first query, with the central connection's time
    /// precision.
    pub(crate) fn connect(&self, tenant: &Tenant, central: &str) -> Result<String, TenancyError> {
        if self.config.mode != Mode::Database {
            return Err(TenancyError::NotDatabaseMode);
        }
        let name = connection_name(&tenant.id);
        let manager = db::manager();
        let _registering = self
            .connecting
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if manager.configuration(&name).is_err() {
            let precision = manager
                .configuration(central)
                .map_or(6, |central| central.time_precision);
            manager.add_connection(
                &name,
                ConnectionConfig::new(self.database_url(tenant))
                    .max_connections(self.config.database_max_connections)
                    .time_precision(precision),
            );
        }

        Ok(name)
    }

    /// The connection of `tenant`'s database in database mode, registering it on first use.
    ///
    /// # Errors
    ///
    /// Returns [`TenancyError::NotDatabaseMode`] in single mode, or an error when the URL's
    /// driver isn't enabled.
    pub fn connection(&self, tenant: &Tenant) -> laravel::Result<Connection> {
        let central = crate::current::state()
            .and_then(|state| state.central.clone())
            .unwrap_or_else(|| db::manager().default_connection_name());
        let name = self.connect(tenant, &central)?;

        db::connection(&name)
    }

    /// Unregister the connection of the tenant whose key is `id` and close its pool once its
    /// queries finish, such as after the tenant's database URL changed. The next use registers it
    /// again.
    pub fn disconnect(&self, id: &TenantKey) {
        if self.config.mode == Mode::Database {
            db::manager().remove_connection(&connection_name(id));
        }
    }

    /// Create a new tenant's database and run the tenant migrations on it, as
    /// `TENANCY_CREATE_DATABASE` and `TENANCY_MIGRATE_ON_CREATE` allow.
    pub(crate) async fn prepare_database(&self, tenant: &Tenant) -> laravel::Result<()> {
        if self.config.create_database {
            create_database(&db::manager(), &self.database_url(tenant)).await?;
        }
        if self.config.migrate_on_create && !self.extensions.migrations.is_empty() {
            self.migrate(tenant, false).await?;
        }

        Ok(())
    }

    /// Run the tenant migrations on `tenant`'s database in database mode, and return how many
    /// ran. With `fresh`, drop every table of the tenant's database first.
    ///
    /// # Errors
    ///
    /// Returns [`TenancyError::NotDatabaseMode`] in single mode, or the first migration's error.
    pub async fn migrate(&self, tenant: &Tenant, fresh: bool) -> laravel::Result<usize> {
        let connection = self.connection(tenant)?;
        let migrations = &self.extensions.migrations;

        // Migrations may query through the default connection, as Laravel's own do.
        self.run(tenant.clone(), migrations.run(&connection, fresh)).await?
    }
}

/// Run the tenant migrations on `tenant`'s database.
///
/// # Errors
///
/// See [`Tenancy::migrate`].
pub async fn migrate(tenant: &Tenant, fresh: bool) -> laravel::Result<usize> {
    tenancy().await?.migrate(tenant, fresh).await
}

/// A server's database name and the URL of a database to connect to while creating it.
struct DatabaseToCreate {
    name: String,
    server_url: String,
    postgres: bool,
}

impl fmt::Debug for DatabaseToCreate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DatabaseToCreate")
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

/// Split a PostgreSQL, MySQL, or MariaDB URL into its database name and a URL of the server's
/// maintenance database. Returns `None` for SQLite, which creates its file itself with
/// `?mode=rwc`, and for a URL without a database name.
fn database_to_create(url: &str) -> Option<DatabaseToCreate> {
    let (scheme, rest) = url.split_once("://")?;
    let postgres = match scheme.to_ascii_lowercase().as_str() {
        "postgres" | "postgresql" => true,
        "mysql" | "mariadb" => false,
        _ => return None,
    };
    let (authority, path) = rest.split_once('/')?;
    let (name, query) = match path.split_once('?') {
        Some((name, query)) => (name, Some(query)),
        None => (path, None),
    };
    if name.is_empty() {
        return None;
    }
    let maintenance = if postgres { "postgres" } else { "" };
    let server_url = match query {
        Some(query) => format!("{scheme}://{authority}/{maintenance}?{query}"),
        None => format!("{scheme}://{authority}/{maintenance}"),
    };

    Some(DatabaseToCreate {
        name: name.to_owned(),
        server_url,
        postgres,
    })
}

/// Create the database `url` names, unless it exists. It does nothing for SQLite.
///
/// # Errors
///
/// Returns [`TenancyError::UnsafeDatabaseName`] for a name with other characters than letters,
/// digits, `_`, and `-`, or the server's error, such as when the user may not create databases.
pub async fn create_database(manager: &DatabaseManager, url: &str) -> laravel::Result<()> {
    let Some(target) = database_to_create(url) else {
        return Ok(());
    };
    if !target
        .name
        .chars()
        .all(|character| character.is_ascii_alphanumeric() || character == '_' || character == '-')
    {
        return Err(TenancyError::UnsafeDatabaseName(target.name).into());
    }

    // An on-demand connection's pool closes when the handle drops.
    let server = manager.connect(ConnectionConfig::new(target.server_url.clone()).max_connections(1))?;
    let name = target.name.as_str();
    if target.postgres {
        let exists = db::query!(server, "SELECT 1 FROM pg_database WHERE datname = {name}")
            .scalar::<i32>()
            .await?
            .is_some();
        if !exists {
            server
                .query(AssertSqlSafe(format!("CREATE DATABASE \"{name}\"")))
                .statement()
                .await?;
        }
    } else {
        server
            .query(AssertSqlSafe(format!("CREATE DATABASE IF NOT EXISTS `{name}`")))
            .statement()
            .await?;
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::database_to_create;

    #[test]
    fn urls_split_into_the_database_and_the_server() {
        let postgres = database_to_create("postgres://app:secret@db:5432/tenant_7?sslmode=require").unwrap();
        assert_eq!(postgres.name, "tenant_7");
        assert_eq!(
            postgres.server_url,
            "postgres://app:secret@db:5432/postgres?sslmode=require"
        );
        assert!(postgres.postgres);

        let mysql = database_to_create("mysql://app@db/tenant_7").unwrap();
        assert_eq!(mysql.name, "tenant_7");
        assert_eq!(mysql.server_url, "mysql://app@db/");

        assert!(database_to_create("sqlite://storage/tenant_7.sqlite?mode=rwc").is_none());
        assert!(database_to_create("postgres://app@db").is_none());
    }
}
