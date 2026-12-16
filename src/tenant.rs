//! Tenants and their domains: the `tenants` and `tenant_domains` tables.

use std::fmt;

use laravel::db::{self, Connection, FromRow, Value, Values, col};
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value as Json};

use crate::config::{KeyType, Mode};
use crate::error::TenancyError;
use crate::key::TenantKey;
use crate::service::{Tenancy, tenancy};

/// A row of the `tenants` table, with its domains from `tenant_domains`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Tenant {
    /// The tenant's key.
    pub id: TenantKey,
    /// The tenant's name.
    pub name: String,
    /// The tenant's data, from the `data` JSON column, such as its plan.
    pub data: Map<String, Json>,
    /// When the tenant was created.
    pub created_at: Option<Timestamp>,
    /// When the tenant was last updated.
    pub updated_at: Option<Timestamp>,
    /// The tenant's domains (or subdomain labels), in lowercase and in alphabetical order.
    pub domains: Vec<String>,
}

impl Tenant {
    /// The value under `key` in the tenant's data.
    #[must_use]
    pub fn get(&self, key: &str) -> Option<&Json> {
        self.data.get(key)
    }
}

impl fmt::Display for Tenant {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} ({})", self.name, self.id)
    }
}

/// A tenant to [`create`].
///
/// ```no_run
/// use crenspire_tenancy::NewTenant;
///
/// # async fn example() -> laravel::Result<()> {
/// let tenant = crenspire_tenancy::create(
///     NewTenant::new("Acme").domains(["acme.com", "acme"]).data("plan", "pro"),
/// )
/// .await?;
/// # Ok(()) }
/// ```
#[derive(Debug, Clone, Default)]
#[must_use]
pub struct NewTenant {
    id: Option<String>,
    name: String,
    data: Map<String, Json>,
    domains: Vec<String>,
}

impl NewTenant {
    /// A tenant named `name`.
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            ..Self::default()
        }
    }

    /// Give the tenant its key: required for `string` keys, generated for `uuid` keys, and
    /// assigned by the database for `int` keys when not given.
    pub fn id(mut self, id: impl fmt::Display) -> Self {
        self.id = Some(id.to_string());
        self
    }

    /// Add a domain, or a subdomain label for the `subdomain` identifier.
    pub fn domain(mut self, domain: impl Into<String>) -> Self {
        self.domains.push(domain.into());
        self
    }

    /// Add domains.
    pub fn domains(mut self, domains: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.domains.extend(domains.into_iter().map(Into::into));
        self
    }

    /// Set `key` in the tenant's data.
    pub fn data(mut self, key: impl Into<String>, value: impl Into<Json>) -> Self {
        self.data.insert(key.into(), value.into());
        self
    }
}

/// A `tenants` row as the database returns it.
#[derive(FromRow)]
struct TenantRow {
    id: TenantKey,
    name: String,
    #[db(json)]
    data: Option<Map<String, Json>>,
    created_at: Option<Timestamp>,
    updated_at: Option<Timestamp>,
}

fn normalize_domain(domain: &str) -> Result<String, TenancyError> {
    let domain = domain.trim().to_ascii_lowercase();
    if domain.is_empty() {
        return Err(TenancyError::EmptyDomain);
    }

    Ok(domain)
}

impl Tenancy {
    /// The connection that holds the `tenants` tables: the default connection, or in database
    /// mode while running as a tenant, the connection the tenant was entered from.
    ///
    /// # Errors
    ///
    /// Returns an error when the connection isn't defined.
    pub fn central_connection(&self) -> laravel::Result<Connection> {
        match crate::current::state().and_then(|state| state.central.clone()) {
            Some(name) => db::connection(&name),
            None => db::default_connection(),
        }
    }

    fn tenant_from_row(&self, row: TenantRow, domains: Vec<String>) -> Result<Tenant, TenancyError> {
        Ok(Tenant {
            id: row.id.to_type(self.config.key_type)?,
            name: row.name,
            data: row.data.unwrap_or_default(),
            created_at: row.created_at,
            updated_at: row.updated_at,
            domains,
        })
    }

    async fn domains_of(&self, connection: &Connection, id: &TenantKey) -> laravel::Result<Vec<String>> {
        connection
            .table("tenant_domains")
            .filter(col("tenant_id").eq(id))
            .order_by("domain")
            .pluck("domain")
            .await
    }

    /// The tenant whose key is `id`, such as `42`, `"acme"`, a [`TenantKey`], or a UUID.
    ///
    /// # Errors
    ///
    /// Returns [`TenancyError::NotFound`] (a `404`) when there's none, or
    /// [`TenancyError::InvalidKey`] when `id` isn't a key of `TENANCY_KEY_TYPE`.
    pub async fn find(&self, id: impl fmt::Display) -> laravel::Result<Tenant> {
        let key = TenantKey::parse(self.config.key_type, &id.to_string())?;
        let connection = self.central_connection()?;
        let row: Option<TenantRow> = connection.table("tenants").filter(col("id").eq(&key)).first().await?;
        let Some(row) = row else {
            return Err(TenancyError::NotFound(key.to_string()).into());
        };
        let domains = self.domains_of(&connection, &key).await?;

        Ok(self.tenant_from_row(row, domains)?)
    }

    /// The tenant that owns `domain`, matched without regard to case.
    ///
    /// # Errors
    ///
    /// Returns [`TenancyError::NotFound`] when no tenant owns the domain.
    pub async fn find_by_domain(&self, domain: &str) -> laravel::Result<Tenant> {
        let domain = normalize_domain(domain)?;
        let id: Option<TenantKey> = self
            .central_connection()?
            .table("tenant_domains")
            .filter(col("domain").eq(&domain))
            .value("tenant_id")
            .await?;
        let Some(id) = id else {
            return Err(TenancyError::NotFound(domain).into());
        };

        self.find(id).await
    }

    /// Every tenant, in the order of their keys.
    ///
    /// # Errors
    ///
    /// Returns the database's error.
    pub async fn all(&self) -> laravel::Result<Vec<Tenant>> {
        let connection = self.central_connection()?;
        let rows: Vec<TenantRow> = connection.table("tenants").order_by("id").get().await?;
        let mut tenants = Vec::with_capacity(rows.len());
        for row in rows {
            let domains = self.domains_of(&connection, &row.id).await?;
            tenants.push(self.tenant_from_row(row, domains)?);
        }

        Ok(tenants)
    }

    /// Insert a tenant and its domains, and return it. In database mode, then create its
    /// database (unless `TENANCY_CREATE_DATABASE` is off, or it's SQLite) and run the tenant
    /// migrations on it (unless `TENANCY_MIGRATE_ON_CREATE` is off).
    ///
    /// # Errors
    ///
    /// Returns [`TenancyError::MissingName`], [`TenancyError::MissingKey`],
    /// [`TenancyError::EmptyDomain`], the database's error (such as a domain another tenant owns),
    /// or [`TenancyError::DatabaseNotPrepared`] when the tenant was saved but its database wasn't.
    pub async fn create(&self, tenant: NewTenant) -> laravel::Result<Tenant> {
        let name = tenant.name.trim().to_owned();
        if name.is_empty() {
            return Err(TenancyError::MissingName.into());
        }
        let domains = tenant
            .domains
            .iter()
            .map(|domain| normalize_domain(domain))
            .collect::<Result<Vec<_>, _>>()?;
        let given = tenant
            .id
            .as_deref()
            .map(|id| TenantKey::parse(self.config.key_type, id))
            .transpose()?;
        let key = match (self.config.key_type, given) {
            (_, Some(key)) => Some(key),
            (KeyType::Uuid, None) => Some(TenantKey::Uuid(laravel::str::uuid7())),
            (KeyType::String, None) => return Err(TenancyError::MissingKey.into()),
            (KeyType::Int, None) => None,
        };

        let now = laravel::now().timestamp();
        let mut values = Values::new()
            .set("name", name.as_str())
            .set("created_at", now)
            .set("updated_at", now);
        if !tenant.data.is_empty() {
            values = values.set("data", Value::json(&tenant.data));
        }

        let connection = self.central_connection()?;
        let id = connection
            .transaction(async |_| {
                let id = match key {
                    Some(key) => {
                        connection.table("tenants").insert(values.set("id", &key)).await?;
                        key
                    }
                    None => TenantKey::Int(connection.table("tenants").insert_get_id(values, "id").await?),
                };
                for domain in &domains {
                    connection
                        .table("tenant_domains")
                        .insert(domain_row(&id, domain, now))
                        .await?;
                }

                Ok(id)
            })
            .await?;

        let mut sorted = domains;
        sorted.sort();
        sorted.dedup();
        let created = Tenant {
            id,
            name,
            data: tenant.data,
            created_at: Some(now),
            updated_at: Some(now),
            domains: sorted,
        };

        if self.config.mode == Mode::Database
            && let Err(error) = self.prepare_database(&created).await
        {
            return Err(TenancyError::DatabaseNotPrepared {
                key: created.id.to_string(),
                reason: error.to_string(),
            }
            .into());
        }

        Ok(created)
    }

    /// Add `domain` to the tenant whose key is `id`.
    ///
    /// # Errors
    ///
    /// Returns [`TenancyError::NotFound`] when there's no such tenant, or the database's error,
    /// such as when another tenant owns the domain.
    pub async fn add_domain(&self, id: impl fmt::Display, domain: &str) -> laravel::Result<()> {
        let tenant = self.find(id).await?;
        let domain = normalize_domain(domain)?;
        self.central_connection()?
            .table("tenant_domains")
            .insert(domain_row(&tenant.id, &domain, laravel::now().timestamp()))
            .await?;

        Ok(())
    }

    /// Remove `domain` from whichever tenant owns it, and return whether one did.
    ///
    /// # Errors
    ///
    /// Returns the database's error.
    pub async fn remove_domain(&self, domain: &str) -> laravel::Result<bool> {
        let domain = normalize_domain(domain)?;
        let removed = self
            .central_connection()?
            .table("tenant_domains")
            .filter(col("domain").eq(&domain))
            .delete()
            .await?;

        Ok(removed > 0)
    }

    /// Delete the tenant whose key is `id`, and its domains. In database mode, forget its
    /// connection, but leave its database in place: drop it yourself once you no longer need it.
    ///
    /// # Errors
    ///
    /// Returns [`TenancyError::NotFound`] when there's no such tenant, or the database's error.
    pub async fn delete(&self, id: impl fmt::Display) -> laravel::Result<()> {
        let tenant = self.find(id).await?;
        let connection = self.central_connection()?;
        connection
            .transaction(async |_| {
                connection
                    .table("tenant_domains")
                    .filter(col("tenant_id").eq(&tenant.id))
                    .delete()
                    .await?;
                connection
                    .table("tenants")
                    .filter(col("id").eq(&tenant.id))
                    .delete()
                    .await?;

                Ok(())
            })
            .await?;
        self.disconnect(&tenant.id);

        Ok(())
    }
}

fn domain_row(id: &TenantKey, domain: &str, now: Timestamp) -> Values {
    Values::new()
        .set("domain", domain)
        .set("tenant_id", id)
        .set("created_at", now)
        .set("updated_at", now)
}

/// The tenant whose key is `id`. It always reads the central database, even as a tenant.
///
/// # Errors
///
/// See [`Tenancy::find`].
pub async fn find(id: impl fmt::Display) -> laravel::Result<Tenant> {
    tenancy().await?.find(id).await
}

/// The tenant that owns `domain`.
///
/// # Errors
///
/// See [`Tenancy::find_by_domain`].
pub async fn find_by_domain(domain: &str) -> laravel::Result<Tenant> {
    tenancy().await?.find_by_domain(domain).await
}

/// Every tenant, in the order of their keys.
///
/// # Errors
///
/// See [`Tenancy::all`].
pub async fn all() -> laravel::Result<Vec<Tenant>> {
    tenancy().await?.all().await
}

/// Insert a tenant, and in database mode create and migrate its database.
///
/// # Errors
///
/// See [`Tenancy::create`].
pub async fn create(tenant: NewTenant) -> laravel::Result<Tenant> {
    tenancy().await?.create(tenant).await
}

/// Add a domain to a tenant.
///
/// # Errors
///
/// See [`Tenancy::add_domain`].
pub async fn add_domain(id: impl fmt::Display, domain: &str) -> laravel::Result<()> {
    tenancy().await?.add_domain(id, domain).await
}

/// Remove a domain from whichever tenant owns it.
///
/// # Errors
///
/// See [`Tenancy::remove_domain`].
pub async fn remove_domain(domain: &str) -> laravel::Result<bool> {
    tenancy().await?.remove_domain(domain).await
}

/// Delete a tenant and its domains.
///
/// # Errors
///
/// See [`Tenancy::delete`].
pub async fn delete(id: impl fmt::Display) -> laravel::Result<()> {
    tenancy().await?.delete(id).await
}
