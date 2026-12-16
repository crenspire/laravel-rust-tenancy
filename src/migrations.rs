//! Migrations of tenant databases, for database mode.
//!
//! Laravel Rust runs the migrations registered with `with_migrations` on one connection at a
//! time, but it doesn't let a package run *another* set of migrations on a connection of its
//! choosing: `db::migrate()` always runs the application's set, and the migrator is internal. So
//! tenant migrations are a list of `migrate` functions that this module runs itself, recording
//! them in the tenant database's `migrations` table in the same shape as Laravel's.

use std::fmt;
use std::future::Future;
use std::pin::Pin;

use laravel::db::{Connection, Driver, Transaction, Values};

/// The future of a tenant migration's `migrate` function.
pub type MigrationFuture<'a> = Pin<Box<dyn Future<Output = laravel::Result<()>> + Send + 'a>>;

/// A tenant migration's `migrate` function, which runs in a transaction like a migration whose
/// `migrate` takes `&mut Transaction<'_>`.
pub type Migrate = for<'a, 'b> fn(&'a mut Transaction<'b>) -> MigrationFuture<'a>;

/// The migrations of each tenant's database, in name order.
///
/// Write each one as an ordinary migration file, keep them out of the directory that
/// `laravel::db::migrations!` compiles (such as in `database/tenant/`), and list them with
/// [`tenant_migrations!`](crate::tenant_migrations):
///
/// ```ignore
/// // src/tenant_migrations.rs
/// #[path = "../database/tenant/2026_12_04_000001_create_notes_table.rs"]
/// mod create_notes_table;
///
/// pub fn tenant_migrations() -> crenspire_tenancy::TenantMigrations {
///     crenspire_tenancy::tenant_migrations![
///         "2026_12_04_000001_create_notes_table" => create_notes_table::migrate,
///     ]
/// }
/// ```
#[derive(Clone, Default)]
pub struct TenantMigrations {
    migrations: Vec<(&'static str, Migrate)>,
}

impl TenantMigrations {
    /// An empty set.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Add the migration `name`, whose `migrate` function is `migrate`. A non-capturing closure
    /// such as `|tx| Box::pin(create_notes_table::migrate(tx))` coerces to [`Migrate`].
    #[must_use]
    pub fn add(mut self, name: &'static str, migrate: Migrate) -> Self {
        self.migrations.retain(|(existing, _)| *existing != name);
        self.migrations.push((name, migrate));
        self.migrations.sort_by_key(|(name, _)| *name);
        self
    }

    /// Add every migration of `other`.
    pub fn extend(&mut self, other: Self) {
        for (name, migrate) in other.migrations {
            self.migrations.retain(|(existing, _)| *existing != name);
            self.migrations.push((name, migrate));
        }
        self.migrations.sort_by_key(|(name, _)| *name);
    }

    /// The migrations' names, in the order they run.
    #[must_use]
    pub fn names(&self) -> Vec<&'static str> {
        self.migrations.iter().map(|(name, _)| *name).collect()
    }

    /// Whether there are no migrations.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.migrations.is_empty()
    }

    /// Run the migrations that haven't run on `connection`, in one new batch, and return how many
    /// ran. With `fresh`, drop every table first.
    ///
    /// # Errors
    ///
    /// Returns the first error from the database or from a migration, naming the migration.
    pub async fn run(&self, connection: &Connection, fresh: bool) -> laravel::Result<usize> {
        if fresh {
            drop_all_tables(connection).await?;
        }
        if !connection.schema().has_table("migrations").await? {
            connection
                .schema()
                .create("migrations", |table| {
                    table.increments("id");
                    table.string("migration");
                    table.integer("batch");
                })
                .await?;
        }

        let ran: Vec<(String, i64)> = connection
            .table("migrations")
            .select(["migration", "batch"])
            .use_write_connection()
            .get()
            .await?;
        let batch = ran.iter().map(|(_, batch)| *batch).max().unwrap_or(0) + 1;
        let pending: Vec<_> = self
            .migrations
            .iter()
            .filter(|(name, _)| !ran.iter().any(|(ran, _)| ran == name))
            .collect();

        for (name, migrate) in &pending {
            connection
                .transaction(async |tx| {
                    migrate(tx).await?;
                    // Queries on the transaction's connection join it, so the record commits
                    // with the migration.
                    connection
                        .table("migrations")
                        .insert(Values::new().set("migration", *name).set("batch", batch))
                        .await?;

                    Ok(())
                })
                .await
                .map_err(|error| error.context(format!("tenant migration `{name}` failed")))?;
        }

        Ok(pending.len())
    }
}

impl fmt::Debug for TenantMigrations {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list().entries(self.names()).finish()
    }
}

/// Drop every table on `connection`. Foreign keys may make a table wait for the tables that
/// reference it, so it drops in passes until nothing is left or a pass drops nothing.
async fn drop_all_tables(connection: &Connection) -> laravel::Result<()> {
    let mut remaining = connection.schema().tables().await?;
    while !remaining.is_empty() {
        let before = remaining.len();
        let mut failed = Vec::new();
        let mut last_error = None;
        for table in remaining {
            let name = match connection.driver() {
                Driver::Sqlite => table.name.clone(),
                _ => format!("{}.{}", table.schema, table.name),
            };
            if let Err(error) = connection.schema().drop_if_exists(name).await {
                last_error = Some(error);
                failed.push(table);
            }
        }
        if failed.len() == before
            && let Some(error) = last_error
        {
            return Err(error.context("dropping the tenant database's tables failed"));
        }
        remaining = failed;
    }

    Ok(())
}

/// Build [`TenantMigrations`] from `"name" => path::to::migrate` pairs, where each `migrate`
/// takes `&mut Transaction<'_>`:
///
/// ```ignore
/// crenspire_tenancy::tenant_migrations![
///     "2026_12_04_000001_create_notes_table" => create_notes_table::migrate,
///     "2026_12_05_000001_add_pinned_to_notes" => add_pinned_to_notes::migrate,
/// ]
/// ```
#[macro_export]
macro_rules! tenant_migrations {
    ($($name:literal => $migrate:path),* $(,)?) => {
        $crate::TenantMigrations::new()
            $(.add($name, |tx| ::std::boxed::Box::pin($migrate(tx))))*
    };
}
