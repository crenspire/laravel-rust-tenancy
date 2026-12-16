//! Single database mode: scoping queries to the current tenant, and filling and checking the
//! tenant column of tenant-owned models.
//!
//! Laravel Rust has no global scopes, as Laravel Go hasn't, so tenant-owned queries opt in. Unlike
//! Go, though, Rust gives the package typed columns (`Project::tenant_id`), conditions you can
//! combine with `&`, and `Builder::scope`, so a scoped query reads like any other query, and a
//! typo in the column is a compile error.

use laravel::db::schema::{Blueprint, ColumnDefinition};
use laravel::db::{self, Builder, Condition, col};
use laravel::model::{Column, Draft};

use crate::config::{KeyType, TenancyConfig};
use crate::error::TenancyError;
use crate::key::{TenantColumn, TenantKey};

/// A condition that matches no rows, for queries run as no tenant.
fn nothing() -> Condition {
    db::any(std::iter::empty::<Condition>())
}

/// A condition that limits a model query to the current tenant's rows, by the model's tenant
/// column. As no tenant, it matches **no rows**, so a route that forgot
/// [`IdentifyTenant`](crate::IdentifyTenant) can't read every tenant's rows.
///
/// ```ignore
/// let projects = Project::query()
///     .filter(crenspire_tenancy::scope(Project::tenant_id) & Project::archived.eq(false))
///     .get()
///     .await?;
/// ```
#[must_use]
pub fn scope<M, T>(column: Column<M, T>) -> Condition {
    match crate::current::id() {
        Some(id) => column.expr().eq(id),
        None => nothing(),
    }
}

/// A condition that limits a query-builder query to the current tenant's rows, by
/// `TENANCY_COLUMN` (`tenant_id`). As no tenant, it matches no rows.
///
/// ```no_run
/// use laravel::db;
///
/// # async fn example() -> laravel::Result<()> {
/// let count = db::table("projects").filter(crenspire_tenancy::condition()).count().await?;
/// # Ok(()) }
/// ```
///
/// # Panics
///
/// Panics outside the application.
#[must_use]
pub fn condition() -> Condition {
    let column = laravel::config().section::<TenancyConfig>().column.clone();

    condition_on(&column)
}

/// A condition that limits a query to the current tenant's rows by `column`, such as
/// `"projects.tenant_id"` in a join. As no tenant, it matches no rows.
#[must_use]
pub fn condition_on(column: &str) -> Condition {
    match crate::current::id() {
        Some(id) => col(column).eq(id),
        None => nothing(),
    }
}

/// Limit `query` to the current tenant's rows by `TENANCY_COLUMN`, for
/// [`Builder::scope`]: `db::table("projects").scope(crenspire_tenancy::scoped)`.
///
/// # Panics
///
/// Panics outside the application.
pub fn scoped<M>(query: Builder<M>) -> Builder<M> {
    query.filter(condition())
}

/// Set a new model's tenant column to the current tenant, from the model's `creating` hook. When
/// the create already sets the column, check that it's the current tenant's. It does nothing as
/// no tenant.
///
/// ```ignore
/// use laravel::model::{Draft, Hooks, model};
///
/// #[model(hooks)]
/// pub struct Project {
///     pub id: i64,
///     pub tenant_id: i64,
///     pub name: String,
/// }
///
/// impl Hooks for Project {
///     async fn creating(project: &mut Draft<Self>) -> laravel::Result<()> {
///         Ok(crenspire_tenancy::fill(project, Project::tenant_id)?)
///     }
///
///     async fn updating(&mut self, _: &laravel::model::Changes<Self>) -> laravel::Result<()> {
///         Ok(crenspire_tenancy::verify(&self.tenant_id)?)
///     }
///
///     async fn deleting(&self) -> laravel::Result<()> {
///         Ok(crenspire_tenancy::verify(&self.tenant_id)?)
///     }
/// }
/// ```
///
/// # Errors
///
/// Returns [`TenancyError::WrongTenant`] when the create sets another tenant, or
/// [`TenancyError::InvalidKey`] when the current key doesn't fit the column's type.
pub fn fill<M, T>(draft: &mut Draft<M>, column: Column<M, T>) -> Result<(), TenancyError>
where
    T: TenantColumn + db::IntoExpr + Clone + Send + Sync + 'static,
{
    let Some(id) = crate::current::id() else {
        return Ok(());
    };
    if let Some(value) = draft.get(column)
        && value.key_text().is_some()
    {
        return check(&id, value);
    }
    draft.set(column, T::from_key(&id)?);

    Ok(())
}

/// Check that `value`, a row's tenant column, is the current tenant's, from a model's `updating`
/// and `deleting` hooks. It does nothing as no tenant.
///
/// # Errors
///
/// Returns [`TenancyError::WrongTenant`], which answers with a `404`, when the row is another
/// tenant's.
pub fn verify<T: TenantColumn>(value: &T) -> Result<(), TenancyError> {
    match crate::current::id() {
        Some(id) => check(&id, value),
        None => Ok(()),
    }
}

fn check<T: TenantColumn>(id: &TenantKey, value: &T) -> Result<(), TenancyError> {
    let current = id.to_string();
    let row = value.key_text().unwrap_or_default();
    if row.eq_ignore_ascii_case(&current) {
        return Ok(());
    }

    Err(TenancyError::WrongTenant { row, current })
}

/// Add a column that holds a tenant's key to `table`, in a migration: a big integer for `int`
/// keys, a UUID for `uuid` keys, and a string for `string` keys. Chain `.index()`, `.nullable()`,
/// or a foreign key as you need.
pub fn key_column<'t>(table: &'t mut Blueprint, name: &str, key_type: KeyType) -> &'t mut ColumnDefinition {
    match key_type {
        KeyType::Int => table.foreign_id(name),
        KeyType::Uuid => table.uuid(name),
        KeyType::String => table.string(name),
    }
}

/// Add the tenant column (`TENANCY_COLUMN`) and its index to a tenant-owned table, in a
/// migration, with the type `TENANCY_KEY_TYPE` gives:
///
/// ```ignore
/// pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
///     tx.schema()
///         .create("projects", |table| {
///             table.id();
///             crenspire_tenancy::column(table);
///             table.string("name");
///             table.timestamps();
///         })
///         .await
/// }
/// ```
///
/// Add a foreign key yourself when you want one, such as
/// `table.foreign(["tenant_id"]).references("tenants", ["id"]).cascade_on_delete()`.
///
/// # Panics
///
/// Panics outside the application. Migrations run inside it.
pub fn column(table: &mut Blueprint) -> &mut ColumnDefinition {
    let config = laravel::config();
    let config = config.section::<TenancyConfig>();

    key_column(table, &config.column, config.key_type).index()
}
