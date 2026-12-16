//! The package's settings, read from `TENANCY_*` environment variables.

use std::fmt;
use std::str::FromStr;

use laravel::config::Section;

/// How tenants' data is kept apart. `TENANCY_MODE` sets it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mode {
    /// `single`: every tenant shares the application's database, and tenant-owned tables have a
    /// tenant column (`TENANCY_COLUMN`, `tenant_id` by default).
    #[default]
    Single,
    /// `database`: every tenant has a database of its own, opened from
    /// `TENANCY_DATABASE_URL_TEMPLATE`, and a tenant's queries run on it.
    Database,
}

impl Mode {
    /// The mode's name, as `TENANCY_MODE` spells it.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Single => "single",
            Self::Database => "database",
        }
    }
}

impl fmt::Display for Mode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for Mode {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        match text.trim().to_ascii_lowercase().as_str() {
            "single" => Ok(Self::Single),
            "database" => Ok(Self::Database),
            _ => Err("use single or database".to_owned()),
        }
    }
}

/// The type of the `tenants` table's key. `TENANCY_KEY_TYPE` sets it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum KeyType {
    /// `int`: an auto-incrementing big integer that the database assigns.
    #[default]
    Int,
    /// `uuid`: a UUID, generated as a version 7 UUID when a tenant is created without one.
    Uuid,
    /// `string`: a string of up to 255 characters, such as a slug, which must be given.
    String,
}

impl KeyType {
    /// The key type's name, as `TENANCY_KEY_TYPE` spells it.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Int => "int",
            Self::Uuid => "uuid",
            Self::String => "string",
        }
    }
}

impl fmt::Display for KeyType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for KeyType {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        match text.trim().to_ascii_lowercase().as_str() {
            "int" => Ok(Self::Int),
            "uuid" => Ok(Self::Uuid),
            "string" => Ok(Self::String),
            _ => Err("use int, uuid, or string".to_owned()),
        }
    }
}

/// How the [`IdentifyTenant`](crate::IdentifyTenant) middleware finds a request's tenant.
/// `TENANCY_IDENTIFY` lists them, tried in order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Identifier {
    /// `domain`: the request's full host, such as `acme.com`, looked up in `tenant_domains`.
    Domain,
    /// `subdomain`: the label before one of `TENANCY_CENTRAL_DOMAINS`, such as `acme` in
    /// `acme.example.com`, looked up in `tenant_domains`.
    Subdomain,
    /// `header`: the tenant's key in the `TENANCY_HEADER` header (`X-Tenant`).
    Header,
    /// `path`: the tenant's key in the `TENANCY_PATH_PARAMETER` route parameter (`{tenant}`), or
    /// the path's first segment in global middleware, which runs before routing.
    Path,
    /// `resolver`: the resolver the application registered with
    /// [`TenancyExtensions::resolver`](crate::TenancyExtensions::resolver).
    Resolver,
}

impl Identifier {
    /// The identifier's name, as `TENANCY_IDENTIFY` spells it.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Domain => "domain",
            Self::Subdomain => "subdomain",
            Self::Header => "header",
            Self::Path => "path",
            Self::Resolver => "resolver",
        }
    }
}

impl FromStr for Identifier {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        match text.trim().to_ascii_lowercase().as_str() {
            "domain" => Ok(Self::Domain),
            "subdomain" => Ok(Self::Subdomain),
            "header" => Ok(Self::Header),
            "path" => Ok(Self::Path),
            "resolver" => Ok(Self::Resolver),
            _ => Err(format!(
                "TENANCY_IDENTIFY lists `{text}`: use domain, subdomain, header, path, or resolver"
            )),
        }
    }
}

/// The package's settings. Every field reads the environment variable of the same name as the
/// Go package, so both stacks can share one `.env` while you move between them.
///
/// Override a field in `src/app.rs` with
/// `.with_config(|config, _| config.section_mut::<TenancyConfig>().header = "X-Team".into())`.
#[derive(Debug, Clone, Section)]
pub struct TenancyConfig {
    /// `single` or `database`.
    #[env("TENANCY_MODE", default = Mode::Single)]
    pub mode: Mode,
    /// The type of the `tenants` table's key: `int`, `uuid`, or `string`.
    #[env("TENANCY_KEY_TYPE", default = KeyType::Int)]
    pub key_type: KeyType,
    /// The tenant column of tenant-owned tables, in single mode.
    #[env("TENANCY_COLUMN", default = "tenant_id")]
    pub column: String,
    /// The identifiers to try, in order: `domain`, `subdomain`, `header`, `path`, `resolver`.
    /// Empty means `domain`, or `resolver` when the application registered a resolver.
    #[env("TENANCY_IDENTIFY", separator = ",")]
    pub identify: Vec<String>,
    /// The application's own hosts, such as `example.com`, which serve central pages.
    #[env("TENANCY_CENTRAL_DOMAINS", separator = ",")]
    pub central_domains: Vec<String>,
    /// The header that carries the tenant's key, for the `header` identifier.
    #[env("TENANCY_HEADER", default = "X-Tenant")]
    pub header: String,
    /// The route parameter that carries the tenant's key, for the `path` identifier.
    #[env("TENANCY_PATH_PARAMETER", default = "tenant")]
    pub path_parameter: String,
    /// The status for a request that names a tenant that doesn't exist, or names none on a host
    /// that isn't central. `0` lets such requests through as no tenant.
    #[env("TENANCY_NOT_FOUND_STATUS", default = 404)]
    pub not_found_status: u16,
    /// Where the package adds [`IdentifyTenant`](crate::IdentifyTenant): `global`, `web`, and/or
    /// `api`. Empty adds it nowhere, so you attach it to your tenant routes.
    #[env("TENANCY_MIDDLEWARE", separator = ",")]
    pub middleware: Vec<String>,
    /// Each tenant's database URL in database mode, with `{id}` for the tenant's key, such as
    /// `postgres://app:secret@db/tenant_{id}`.
    #[env("TENANCY_DATABASE_URL_TEMPLATE")]
    pub database_url_template: Option<String>,
    /// The pool size of each tenant database.
    #[env("TENANCY_DATABASE_MAX_CONNECTIONS", default = 5)]
    pub database_max_connections: u32,
    /// Create a new tenant's PostgreSQL, MySQL, or MariaDB database in database mode.
    #[env("TENANCY_CREATE_DATABASE", default = true)]
    pub create_database: bool,
    /// Run the tenant migrations on a new tenant's database in database mode.
    #[env("TENANCY_MIGRATE_ON_CREATE", default = true)]
    pub migrate_on_create: bool,
    /// The store that the `tenancy` cache store keeps its values in. Unset means `CACHE_STORE`,
    /// or `memory` when `CACHE_STORE` is `tenancy`.
    #[env("TENANCY_CACHE_STORE")]
    pub cache_store: Option<String>,
    /// The prefix of tenant cache keys, with `{id}` for the tenant's key.
    #[env("TENANCY_CACHE_PREFIX", default = "tenant_{id}:")]
    pub cache_prefix: String,
    /// The directory of tenant files, with `{id}` for the tenant's key, for [`path`](crate::path).
    #[env("TENANCY_STORAGE_PREFIX", default = "tenants/{id}")]
    pub storage_prefix: String,
}

/// Where [`TenancyConfig::middleware`] adds the identification middleware.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MiddlewareGroup {
    Global,
    Web,
    Api,
}

impl TenancyConfig {
    /// The identifiers to try, in order, with the default applied. `has_resolver` says whether
    /// the application registered a resolver.
    ///
    /// # Errors
    ///
    /// Returns the message of the first identifier that isn't one.
    pub fn identifiers(&self, has_resolver: bool) -> Result<Vec<Identifier>, String> {
        if self.identify.is_empty() {
            return Ok(vec![if has_resolver {
                Identifier::Resolver
            } else {
                Identifier::Domain
            }]);
        }

        self.identify.iter().map(|name| name.parse()).collect()
    }

    /// The central domains, trimmed and in lowercase.
    pub(crate) fn central_domains(&self) -> impl Iterator<Item = String> + '_ {
        self.central_domains
            .iter()
            .map(|domain| domain.trim().to_ascii_lowercase())
            .filter(|domain| !domain.is_empty())
    }

    /// Whether `host` is one of the central domains.
    #[must_use]
    pub fn is_central(&self, host: &str) -> bool {
        let host = host.trim().to_ascii_lowercase();

        self.central_domains().any(|central| central == host)
    }

    pub(crate) fn middleware_groups(&self) -> Vec<MiddlewareGroup> {
        self.middleware
            .iter()
            .filter_map(|group| match group.trim().to_ascii_lowercase().as_str() {
                "global" => Some(MiddlewareGroup::Global),
                "web" => Some(MiddlewareGroup::Web),
                "api" => Some(MiddlewareGroup::Api),
                _ => None,
            })
            .collect()
    }

    /// Check the settings, and return every problem at once, each naming its variable. The
    /// service provider runs this at boot, so a misconfiguration stops the application from
    /// starting. `has_resolver` and `has_database_url` say whether the application registered a
    /// resolver and a database URL function.
    ///
    /// `TENANCY_MODE` and `TENANCY_KEY_TYPE` are checked as they're read: Laravel refuses to
    /// start with a value that doesn't parse.
    ///
    /// # Errors
    ///
    /// Returns the problems, one per line.
    pub fn check(&self, has_resolver: bool, has_database_url: bool) -> Result<(), String> {
        let mut problems = Vec::new();

        if self.mode == Mode::Database && !has_database_url {
            match &self.database_url_template {
                Some(template) if template.contains("{id}") => {}
                _ => problems.push(
                    "database mode needs TENANCY_DATABASE_URL_TEMPLATE with {id} in it, such as \
                     postgres://app@db/tenant_{id}"
                        .to_owned(),
                ),
            }
        }
        if self.column.trim().is_empty() {
            problems.push("TENANCY_COLUMN is empty".to_owned());
        }
        match self.identifiers(has_resolver) {
            Err(problem) => problems.push(problem),
            Ok(identifiers) => {
                if identifiers.contains(&Identifier::Resolver) && !has_resolver {
                    problems.push(
                        "TENANCY_IDENTIFY lists resolver, but no resolver is registered: call \
                         `TenancyServiceProvider::resolver(..)`"
                            .to_owned(),
                    );
                }
                if identifiers.contains(&Identifier::Subdomain) && self.central_domains().next().is_none() {
                    problems
                        .push("the subdomain identifier needs TENANCY_CENTRAL_DOMAINS, such as example.com".to_owned());
                }
                if identifiers.contains(&Identifier::Header) && self.header.trim().is_empty() {
                    problems.push("the header identifier needs TENANCY_HEADER".to_owned());
                }
                if identifiers.contains(&Identifier::Path) && self.path_parameter.trim().is_empty() {
                    problems.push("the path identifier needs TENANCY_PATH_PARAMETER".to_owned());
                }
            }
        }
        if self.not_found_status != 0 && !(400..=599).contains(&self.not_found_status) {
            problems.push(format!(
                "TENANCY_NOT_FOUND_STATUS is {}: use an error status from 400 to 599, or 0 to continue without a \
                 tenant",
                self.not_found_status
            ));
        }
        for group in &self.middleware {
            if !matches!(group.trim().to_ascii_lowercase().as_str(), "global" | "web" | "api") {
                problems.push(format!("TENANCY_MIDDLEWARE lists `{group}`: use global, web, or api"));
            }
        }
        if self
            .cache_store
            .as_deref()
            .is_some_and(|store| store == crate::cache::CACHE_STORE_NAME)
        {
            problems.push(
                "TENANCY_CACHE_STORE can't be tenancy itself: name the store that keeps the values, such as \
                 database or redis"
                    .to_owned(),
            );
        }

        if problems.is_empty() {
            Ok(())
        } else {
            Err(problems.join("\n"))
        }
    }

    /// Replace `{id}` in `template` with `key`.
    pub(crate) fn fill(template: &str, key: &str) -> String {
        template.replace("{id}", key)
    }
}
