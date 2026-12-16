//! The package's errors.

use laravel::errors::Status;

/// What can go wrong with tenants. Each variant answers with a fitting status when a handler
/// returns it with `?`.
#[derive(Debug, thiserror::Error, Status)]
#[non_exhaustive]
pub enum TenancyError {
    /// No tenant has the key or domain.
    #[error("there's no tenant `{0}`")]
    #[status(404)]
    NotFound(String),

    /// A key that isn't a key of `TENANCY_KEY_TYPE`, such as `abc` for integer keys. It answers
    /// with a `404`, as a key that names no tenant does.
    #[error("`{key}` isn't a tenant key: {reason}")]
    #[status(404)]
    InvalidKey {
        /// The text that was read.
        key: String,
        /// Why it isn't a key.
        reason: String,
    },

    /// A write to a row of another tenant than the current one. It answers with a `404`, so it
    /// doesn't reveal that the row exists.
    #[error("the row belongs to tenant `{row}`, not to the current tenant `{current}`")]
    #[status(404)]
    WrongTenant {
        /// The key of the row's tenant.
        row: String,
        /// The key of the current tenant.
        current: String,
    },

    /// A new tenant without a name.
    #[error("a tenant needs a name")]
    #[status(422)]
    MissingName,

    /// A new tenant without a key, when `TENANCY_KEY_TYPE` is `string`.
    #[error("a tenant with a string key needs its key, such as `NewTenant::new(\"Acme\").id(\"acme\")`")]
    #[status(422)]
    MissingKey,

    /// An empty domain.
    #[error("a domain can't be empty")]
    #[status(422)]
    EmptyDomain,

    /// Something that only database mode does, asked for in single mode.
    #[error("tenants have databases of their own only in database mode (TENANCY_MODE=database)")]
    NotDatabaseMode,

    /// The tenant was created, but its database couldn't be created or migrated.
    #[error("the tenant `{key}` was created, but its database wasn't: {reason}")]
    DatabaseNotPrepared {
        /// The new tenant's key.
        key: String,
        /// What failed.
        reason: String,
    },

    /// A database name in a tenant's URL that the package won't put in a `CREATE DATABASE`
    /// statement.
    #[error(
        "the tenant database name `{0}` may contain only letters, digits, `_`, and `-`; create the database yourself \
         and set TENANCY_CREATE_DATABASE=false"
    )]
    UnsafeDatabaseName(String),

    /// The `tenancy` cache store was flushed as a tenant. The store it wraps can only flush every
    /// tenant's values at once.
    #[error("the tenancy cache store can't flush one tenant's values; flush it as no tenant to flush every tenant's")]
    FlushTenantCache,

    /// `tenants:run` was asked for a command that isn't registered as a tenant command.
    #[error(
        "tenants:run runs the commands registered with `TenancyServiceProvider::command::<T>()` ({registered}), not `{name}`"
    )]
    UnknownCommand {
        /// The command that was asked for.
        name: String,
        /// The registered commands, comma-separated.
        registered: String,
    },
}

impl TenancyError {
    /// Whether this is [`TenancyError::NotFound`] or [`TenancyError::InvalidKey`]: a tenant that
    /// doesn't exist.
    #[must_use]
    pub const fn is_not_found(&self) -> bool {
        matches!(self, Self::NotFound(_) | Self::InvalidKey { .. })
    }
}

/// Whether `error` is a [`TenancyError`] for a tenant that doesn't exist.
#[must_use]
pub fn is_not_found(error: &laravel::Error) -> bool {
    error
        .downcast_ref::<TenancyError>()
        .is_some_and(TenancyError::is_not_found)
}
