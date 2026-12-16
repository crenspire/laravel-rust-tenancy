//! Per-tenant cache keys and storage paths.

use std::future::Future;
use std::time::Duration;

use laravel::cache::{self, Lock, Repository, Store};
use laravel::config::cache::{Cache, StoreConfig};
use laravel::time::{ExactDuration, ZonedDateTimeArithmetic};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::value::RawValue;

use crate::config::TenancyConfig;
use crate::error::TenancyError;

/// The name of the cache store and cache driver that prefix every key with the current tenant's.
/// Select it with `CACHE_STORE=tenancy`.
pub const CACHE_STORE_NAME: &str = "tenancy";

/// The current tenant's cache prefix (`TENANCY_CACHE_PREFIX`), or `""` as no tenant.
fn prefix() -> String {
    match crate::current::id() {
        Some(id) => TenancyConfig::fill(
            &laravel::config().section::<TenancyConfig>().cache_prefix,
            &id.to_string(),
        ),
        None => String::new(),
    }
}

/// `key` with the current tenant's prefix (`tenant_{id}:` by default), or `key` itself as no
/// tenant, for a cache store other than the `tenancy` store:
///
/// ```no_run
/// # async fn example() -> laravel::Result<()> {
/// let plan: Option<String> = laravel::cache::get(&crenspire_tenancy::cache_key("plan")).await?;
/// # Ok(()) }
/// ```
///
/// # Panics
///
/// Panics outside the application.
#[must_use]
pub fn cache_key(key: &str) -> String {
    format!("{}{key}", prefix())
}

/// `path` inside the current tenant's directory (`TENANCY_STORAGE_PREFIX`, `tenants/{id}` by
/// default), or `path` itself as no tenant. Laravel's storage has no hook that prefixes paths, so
/// pass tenant files' paths through `path`:
///
/// ```no_run
/// # async fn example(pdf: Vec<u8>) -> laravel::Result<()> {
/// laravel::storage::put(&crenspire_tenancy::path("invoices/42.pdf"), pdf).await?; // tenants/7/invoices/42.pdf
/// # Ok(()) }
/// ```
///
/// # Panics
///
/// Panics outside the application.
#[must_use]
pub fn path(path: &str) -> String {
    let Some(id) = crate::current::id() else {
        return path.to_owned();
    };
    let prefix = TenancyConfig::fill(
        &laravel::config().section::<TenancyConfig>().storage_prefix,
        &id.to_string(),
    );
    let prefix = prefix.trim_end_matches('/');
    let path = path.trim_start_matches('/');
    if prefix.is_empty() {
        return path.to_owned();
    }

    format!("{prefix}/{path}")
}

/// A cache store whose keys and lock names carry the current tenant's prefix. It works with any
/// store, and unlike the `tenancy` store it supports locks.
///
/// ```no_run
/// use laravel::time::ToSpan;
///
/// # async fn example() -> laravel::Result<()> {
/// let cache = crenspire_tenancy::cache()?;
/// let plan: String = cache.remember("plan", 10.minutes(), async || Ok("pro".to_owned())).await?;
/// # Ok(()) }
/// ```
#[derive(Debug, Clone)]
pub struct TenantCache {
    repository: Repository,
}

/// The default cache store, with the current tenant's prefix on every key.
///
/// # Errors
///
/// Fails when the default store can't be resolved.
pub fn cache() -> laravel::Result<TenantCache> {
    Ok(TenantCache {
        repository: cache::store(&laravel::config().cache.default)?,
    })
}

/// The store `name`, with the current tenant's prefix on every key.
///
/// # Errors
///
/// Fails when there's no such store.
pub fn cache_store(name: &str) -> laravel::Result<TenantCache> {
    Ok(TenantCache {
        repository: cache::store(name)?,
    })
}

impl TenantCache {
    /// The store, without the tenant's prefix.
    #[must_use]
    pub const fn repository(&self) -> &Repository {
        &self.repository
    }

    /// The value of `key`.
    ///
    /// # Errors
    ///
    /// Fails as [`Repository::get`] does.
    pub async fn get<T: DeserializeOwned>(&self, key: &str) -> laravel::Result<Option<T>> {
        self.repository.get(&cache_key(key)).await
    }

    /// Store `value` under `key` for `ttl`.
    ///
    /// # Errors
    ///
    /// Fails as [`Repository::put`] does.
    pub async fn put(
        &self,
        key: &str,
        value: impl Serialize,
        ttl: impl Into<ZonedDateTimeArithmetic>,
    ) -> laravel::Result<()> {
        self.repository.put(&cache_key(key), value, ttl).await
    }

    /// The value of `key`, or the callback's value, which is stored for `ttl`.
    ///
    /// # Errors
    ///
    /// Fails as [`Repository::remember`] does.
    pub async fn remember<T, F, Fut>(
        &self,
        key: &str,
        ttl: impl Into<ZonedDateTimeArithmetic>,
        callback: F,
    ) -> laravel::Result<T>
    where
        T: Serialize + DeserializeOwned,
        F: FnOnce() -> Fut,
        Fut: Future<Output = laravel::Result<T>>,
    {
        self.repository.remember(&cache_key(key), ttl, callback).await
    }

    /// Add `by` to the counter `key`, and return its new value, or `None` when it's missing.
    ///
    /// # Errors
    ///
    /// Fails as [`Repository::increment`] does.
    pub async fn increment(&self, key: &str, by: i64) -> laravel::Result<Option<i64>> {
        self.repository.increment(&cache_key(key), by).await
    }

    /// Remove `key`, and return whether it existed.
    ///
    /// # Errors
    ///
    /// Fails as [`Repository::forget`] does.
    pub async fn forget(&self, key: &str) -> laravel::Result<bool> {
        self.repository.forget(&cache_key(key)).await
    }

    /// A lock named `name` for the current tenant.
    #[must_use]
    pub fn lock(&self, name: &str, ttl: impl Into<ZonedDateTimeArithmetic>) -> Lock {
        self.repository.lock(&cache_key(name), ttl)
    }
}

/// The `tenancy` cache store: it prefixes every key with the current tenant's and keeps the
/// values in `TENANCY_CACHE_STORE`.
///
/// Laravel Rust gives a store the keys with the cache prefix already applied and doesn't expose
/// another store's raw backend, so this store hands each value, as the JSON it received, to the
/// wrapped store's repository. The wrapped store applies the cache prefix again, which is
/// harmless. Locks aren't supported, because a repository can't take a lock for a given owner:
/// take tenant locks with [`TenantCache::lock`] instead.
#[derive(Debug, Clone, Default)]
pub struct TenancyStore;

impl TenancyStore {
    /// The store the values are kept in.
    fn inner() -> laravel::Result<Repository> {
        let config = laravel::config();
        let name = match &config.section::<TenancyConfig>().cache_store {
            Some(name) => name.clone(),
            None if config.cache.default == CACHE_STORE_NAME => "memory".to_owned(),
            None => config.cache.default.clone(),
        };

        cache::store(&name)
    }

    /// `key` as the outer repository prefixed it, with the tenant's prefix in place of the cache
    /// prefix.
    fn key(key: &str) -> String {
        let config = laravel::config();
        let key = key.strip_prefix(config.cache.prefix.as_str()).unwrap_or(key);

        cache_key(key)
    }

    fn raw(value: String) -> laravel::Result<Box<RawValue>> {
        Ok(RawValue::from_string(value)?)
    }
}

impl Store for TenancyStore {
    async fn get(&self, key: &str) -> laravel::Result<Option<String>> {
        let value: Option<Box<RawValue>> = Self::inner()?.get(&Self::key(key)).await?;

        Ok(value.map(|value| value.get().to_owned()))
    }

    async fn put(&self, key: &str, value: String, ttl: Duration) -> laravel::Result<()> {
        Self::inner()?
            .put(&Self::key(key), Self::raw(value)?, ExactDuration::from(ttl))
            .await
    }

    async fn add(&self, key: &str, value: String, ttl: Duration) -> laravel::Result<bool> {
        Self::inner()?
            .add(&Self::key(key), Self::raw(value)?, ExactDuration::from(ttl))
            .await
    }

    async fn increment(&self, key: &str, by: i64) -> laravel::Result<Option<i64>> {
        Self::inner()?.increment(&Self::key(key), by).await
    }

    async fn forget(&self, key: &str) -> laravel::Result<bool> {
        Self::inner()?.forget(&Self::key(key)).await
    }

    async fn flush(&self) -> laravel::Result<()> {
        if crate::current::is_tenant() {
            return Err(TenancyError::FlushTenantCache.into());
        }

        Self::inner()?.flush().await
    }

    async fn touch(&self, key: &str, ttl: Duration) -> laravel::Result<bool> {
        Self::inner()?.touch(&Self::key(key), ExactDuration::from(ttl)).await
    }

    async fn prune(&self) -> laravel::Result<bool> {
        Self::inner()?.prune().await
    }
}

/// Define the `tenancy` store in the cache configuration, unless the application defined it.
pub(crate) fn define_store(cache: &mut Cache) {
    if !cache.stores.contains_key(CACHE_STORE_NAME) {
        cache.add_store(CACHE_STORE_NAME, StoreConfig::custom(CACHE_STORE_NAME));
    }
}
