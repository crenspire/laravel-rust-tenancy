# Tenancy for Laravel Rust

<!-- crenspire:header -->
![Laravel Rust 0.4](https://img.shields.io/badge/Laravel%20Rust-0.4-ff2d20) ![Rust 1.99+](https://img.shields.io/badge/rust-1.99%2B-dea584) [![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)

Also available for Laravel Go: [crenspire/laravel-go-tenancy](https://github.com/crenspire/laravel-go-tenancy).

<!-- crenspire:docs -->
**Documentation:** [crenspire.github.io/laravel-rust-tenancy](https://crenspire.github.io/laravel-rust-tenancy/)

- [Introduction](#introduction)
- [Installation](#installation)
- [Configuration](#configuration)
- [What each mode isolates](#what-each-mode-isolates)
- [Identifying tenants](#identifying-tenants)
- [Creating and finding tenants](#creating-and-finding-tenants)
- [Running code as a tenant](#running-code-as-a-tenant)
- [Single database mode](#single-database-mode)
- [Database per tenant mode](#database-per-tenant-mode)
- [Cache and storage](#cache-and-storage)
- [Queued jobs and listeners](#queued-jobs-and-listeners)
- [Commands](#commands)
- [Testing](#testing)
- [Known limitations and roadmap](#known-limitations)

<a name="introduction"></a>
## Introduction

`crenspire-tenancy` makes a [Laravel Rust](https://laravel.com/rust) application multi-tenant, in the spirit of [stancl/tenancy](https://tenancyforlaravel.com) and [spatie/laravel-multitenancy](https://github.com/spatie/laravel-multitenancy). It identifies each request's tenant, runs the request (and the jobs it dispatches) as that tenant, and keeps tenants' data apart in one of two modes:

- **single**: every tenant shares the application's database, and tenant-owned tables have a `tenant_id` column.
- **database**: every tenant has a database of its own, and a tenant's queries run on it.

It's the Rust counterpart of the [`crenspire/tenancy`](https://github.com/crenspire/laravel-go-tenancy) Go package: same tables (`tenants`, `tenant_domains`), same environment variables, same commands, so both stacks can share a database while you move between them.

> [!NOTE]
> This package targets Laravel Rust 0.4, which is in beta. A framework release may break it.

<a name="installation"></a>
## Installation

```shell
cargo add crenspire-tenancy
```

Until the crate is published on crates.io, add it from GitHub instead:

```shell
cargo add crenspire-tenancy --git https://github.com/crenspire/laravel-rust-tenancy
```

Register the provider in `src/app.rs`, then run `laravel migrate` to create the `tenants` and `tenant_domains` tables:

```rust
use laravel::Application;

Application::configure()
    .with_providers(|providers| {
        providers.add(crenspire_tenancy::TenancyServiceProvider::new());
    })
```

<a name="configuration"></a>
## Configuration

| Variable | Default | Meaning |
| --- | --- | --- |
| `TENANCY_MODE` | `single` | `single` or `database` |
| `TENANCY_KEY_TYPE` | `int` | Key of the `tenants` table: `int`, `uuid`, or `string` |
| `TENANCY_COLUMN` | `tenant_id` | Tenant column of tenant-owned tables (single mode) |
| `TENANCY_IDENTIFY` | `domain` | Identifiers to try, in order: `domain`, `subdomain`, `header`, `path`, `resolver` |
| `TENANCY_CENTRAL_DOMAINS` | | The application's own hosts, comma-separated, such as `example.com` |
| `TENANCY_HEADER` | `X-Tenant` | Header carrying the tenant's key |
| `TENANCY_PATH_PARAMETER` | `tenant` | Route parameter carrying the tenant's key |
| `TENANCY_NOT_FOUND_STATUS` | `404` | Status for an unknown tenant; `0` continues as no tenant |
| `TENANCY_MIDDLEWARE` | | Add `IdentifyTenant` to `global`, `web`, and/or `api` (comma-separated) |
| `TENANCY_DATABASE_URL_TEMPLATE` | | Tenant database URL with `{id}`, such as `postgres://app:secret@db/tenant_{id}` |
| `TENANCY_DATABASE_MAX_CONNECTIONS` | `5` | Pool size of each tenant database |
| `TENANCY_CREATE_DATABASE` | `true` | Create a new tenant's database (PostgreSQL, MySQL, MariaDB) |
| `TENANCY_MIGRATE_ON_CREATE` | `true` | Run the tenant migrations on a new tenant's database |
| `TENANCY_CACHE_STORE` | `CACHE_STORE`, or `memory` | Store the `tenancy` cache store keeps its values in |
| `TENANCY_CACHE_PREFIX` | `tenant_{id}:` | Prefix of tenant cache keys |
| `TENANCY_STORAGE_PREFIX` | `tenants/{id}` | Directory of tenant files, for `crenspire_tenancy::path` |

They load into the `TenancyConfig` section, which you can change in `with_config`:

```rust
.with_config(|config, _| {
    config.section_mut::<crenspire_tenancy::TenancyConfig>().header = "X-Team".into();
})
```

Settings that are Rust values go on the service provider:

```rust
use crenspire_tenancy::{Lookup, TenancyServiceProvider};

.with_providers(|providers| {
    providers.add(
        TenancyServiceProvider::new()
            .resolver(|request| request.header("x-team").map(|team| Lookup::Domain(team.to_owned())))
            .database_url(|tenant| format!("postgres://app@db/{}", tenant.id))
            .migrations(crate::tenant_migrations())
            .command::<crate::console::SendReports>(),
    );
})
```

An invalid setting (an unknown mode, key type, or identifier, database mode without a URL template, a resolver identifier without a resolver) stops the application at startup with an error that names it.

<a name="what-each-mode-isolates"></a>
## What each mode isolates

| | single | database |
| --- | --- | --- |
| Identification, `current()` | Yes | Yes |
| Raw queries, query builder, models, transactions, validation rules | Only through `scope` / `condition` / `scoped` (Laravel Rust has no global scopes) | **Yes, automatically**: the default connection is the tenant's |
| New rows get `tenant_id` | Via `fill` in each model's `creating` hook | Not needed |
| Writes to another tenant's row refused | Via `verify` in `updating` / `deleting` hooks | Not possible |
| Signed-in user | Shared `users` table | Read from the tenant's database when `IdentifyTenant` runs first |
| Migrations | `migrate` | `migrate` for central tables, `tenants:migrate` for tenant tables |
| Cache | `CACHE_STORE=tenancy`, `cache_key`, or `cache()` | Same |
| Storage | `path` | Same |
| Log lines | Carry `tenant=<key>` | Same |
| Queued jobs | Carry the tenant; `TenantAware` restores it | Same, including the database |
| Database cache, session, and queue stores | Central | **Set `DB_CACHE_CONNECTION`, `SESSION_CONNECTION`, and `DB_QUEUE_CONNECTION`** to your central connection's name: without them they follow the default connection, which is the tenant's |

<a name="identifying-tenants"></a>
## Identifying tenants

`IdentifyTenant` finds a request's tenant and runs the rest of the request as that tenant:

```rust
use crenspire_tenancy::IdentifyTenant;

pub fn routes(route: &mut Router) {
    route.get("/", home::show); // central

    route.middleware(IdentifyTenant::new()).group(|route| {
        route.get("/dashboard", dashboard::show);
    });
}
```

Or set `TENANCY_MIDDLEWARE=global` (or `web`, `api`) to add it everywhere. Requests to a host in `TENANCY_CENTRAL_DOMAINS` that name no tenant then run as no tenant.

| Identifier | Reads | Looks up |
| --- | --- | --- |
| `domain` | The full host, such as `acme.com` | `tenant_domains.domain` |
| `subdomain` | The label before a central domain, such as `acme` in `acme.example.com` | `tenant_domains.domain` |
| `header` | `X-Tenant: 42` | `tenants.id` |
| `path` | The `{tenant}` route parameter, or the first path segment in global middleware | `tenants.id` |
| `resolver` | Whatever your resolver reads | A key, a domain, or a tenant it returns |

A request that names a tenant that doesn't exist, or names none on a host that isn't central, gets a `404` (`TENANCY_NOT_FOUND_STATUS`). `IdentifyTenant::optional()` lets requests that name no tenant through on every host.

> [!WARNING]
> The `header` and `path` identifiers let any client choose a tenant: check that the signed-in user belongs to it. In production, Laravel answers only hosts it trusts, so list your tenants' domains with `middleware.trust_hosts([..])`.

<a name="creating-and-finding-tenants"></a>
## Creating and finding tenants

```rust
use crenspire_tenancy::NewTenant;

let tenant = crenspire_tenancy::create(
    NewTenant::new("Acme").domains(["acme.com", "acme"]).data("plan", "pro"),
).await?;

let tenant = crenspire_tenancy::find(42).await?;          // or "acme", a Uuid, a TenantKey
let tenant = crenspire_tenancy::find_by_domain("acme.com").await?;
let tenants = crenspire_tenancy::all().await?;

crenspire_tenancy::add_domain(&tenant.id, "acme.org").await?;
crenspire_tenancy::remove_domain("acme.org").await?;
crenspire_tenancy::delete(&tenant.id).await?;
```

`int` keys are assigned by the database, `uuid` keys are generated (version 7), and `string` keys must be given with `.id("acme")`. A missing tenant is `TenancyError::NotFound`, which answers with a `404`. These functions always use the central database, even as a tenant.

<a name="running-code-as-a-tenant"></a>
## Running code as a tenant

```rust
let tenant = crenspire_tenancy::current(); // Option<Tenant>, behind IdentifyTenant
let id = crenspire_tenancy::id();

crenspire_tenancy::run(tenant, reports::send()).await??;

crenspire_tenancy::each(async |tenant| reports::send().await).await?;

crenspire_tenancy::central(read_plans()).await?; // as no tenant, on the central database
```

The tenant lives in a Tokio task-local, so wrap work you spawn in `carry`: `laravel::task::spawn(crenspire_tenancy::carry(work))`.

<a name="single-database-mode"></a>
## Single database mode

Add the tenant column with `crenspire_tenancy::column`, which uses `TENANCY_COLUMN` and the type `TENANCY_KEY_TYPE` gives:

```rust
tx.schema().create("projects", |table| {
    table.id();
    crenspire_tenancy::column(table); // tenant_id + index
    table.string("name");
    table.timestamps();
}).await
```

Fill and guard the column from the model's hooks:

```rust
#[model(hooks)]
pub struct Project { pub id: i64, pub tenant_id: i64, pub name: String }

impl Hooks for Project {
    async fn creating(project: &mut Draft<Self>) -> laravel::Result<()> {
        Ok(crenspire_tenancy::fill(project, Project::tenant_id)?)
    }

    async fn updating(&mut self, _: &Changes<Self>) -> laravel::Result<()> {
        Ok(crenspire_tenancy::verify(&self.tenant_id)?)
    }

    async fn deleting(&self) -> laravel::Result<()> {
        Ok(crenspire_tenancy::verify(&self.tenant_id)?)
    }
}
```

Create with `create!(Project { name: "Website", .. })`, so the hook supplies `tenant_id`. Query through the typed scope, which matches **no rows** as no tenant:

```rust
let projects = Project::query()
    .filter(crenspire_tenancy::scope(Project::tenant_id) & Project::archived.eq(false))
    .get()
    .await?;

let count = db::table("projects").scope(crenspire_tenancy::scoped).count().await?;
```

Bulk writes (`update`/`delete` on a query, `insert`, `upsert`) skip hooks, so scope them yourself.

<a name="database-per-tenant-mode"></a>
## Database per tenant mode

```ini
TENANCY_MODE=database
TENANCY_DATABASE_URL_TEMPLATE=postgres://app:secret@db.internal/tenant_{id}
TENANCY_MIDDLEWARE=global
DB_CACHE_CONNECTION=postgres
DB_QUEUE_CONNECTION=postgres
SESSION_CONNECTION=postgres
```

As a tenant, the package registers a connection named `tenant_{id}` with Laravel's `DatabaseManager` (once; its pool opens on the first query) and runs the request, command, or job inside `db::using_connection`, so every query on the default connection goes to the tenant's database. No driver list is needed: the URL's scheme picks the driver, as long as its Cargo feature is enabled. For SQLite, add `?mode=rwc` to the template so the file is created.

Tenant migrations are ordinary migration files kept outside the directory `migrations!` compiles:

```rust
// src/tenant_migrations.rs
#[path = "../database/tenant/2026_12_04_000001_create_notes_table.rs"]
mod create_notes_table;

pub fn tenant_migrations() -> crenspire_tenancy::TenantMigrations {
    crenspire_tenancy::tenant_migrations![
        "2026_12_04_000001_create_notes_table" => create_notes_table::migrate,
    ]
}
```

`crenspire_tenancy::create` creates the database (PostgreSQL, MySQL, MariaDB) and runs the tenant migrations; `tenants:migrate` runs them on every tenant. They're recorded in the tenant database's own `migrations` table.

<a name="cache-and-storage"></a>
## Cache and storage

The package registers a cache store named `tenancy` that prefixes every key with the tenant's and keeps the values in `TENANCY_CACHE_STORE`:

```ini
CACHE_STORE=tenancy
TENANCY_CACHE_STORE=redis
```

Flushing it as a tenant fails with `TenancyError::FlushTenantCache`. It doesn't support locks; for tenant locks, and with any other store, use `crenspire_tenancy::cache()?` (a prefixing wrapper with `get`, `put`, `remember`, `increment`, `forget`, `lock`) or `cache_key("plan")`. If your app defines its own `cache` config section, add `cache.add_store("tenancy", StoreConfig::custom("tenancy"))` to it.

Storage has no path hook, so pass tenant paths through `path`:

```rust
laravel::storage::put(&crenspire_tenancy::path("invoices/42.pdf"), pdf).await?; // tenants/7/invoices/42.pdf
```

<a name="queued-jobs-and-listeners"></a>
## Queued jobs and listeners

As a tenant, the context carries the hidden value `tenancy.tenant`, which Laravel serializes into every dispatched job. Add `TenantAware` to tenant-aware jobs:

```rust
#[job]
impl SendReport {
    fn middleware(&self) -> impl IntoMiddleware {
        crenspire_tenancy::TenantAware
    }

    async fn handle(self) -> laravel::Result<()> { /* ... */ Ok(()) }
}
```

A job whose tenant was deleted is deleted from the queue. Queued listeners have no middleware; wrap their work in `crenspire_tenancy::resume(work).await??`.

<a name="commands"></a>
## Commands

| Command | Does |
| --- | --- |
| `tenants:list` | Lists tenants and their domains |
| `tenants:create NAME [DOMAIN...] [--id=KEY]` | Creates a tenant (and its database in database mode) |
| `tenants:migrate [--tenants=1,2] [--fresh]` | Runs the tenant migrations on tenant databases (database mode) |
| `tenants:run [--tenants=1,2] COMMAND -- [options] [args]` | Runs a registered tenant command as each tenant |

Laravel Rust can't call another command in-process, so `tenants:run` runs `clap::Parser` structs that implement `TenantCommand` and are registered with `TenancyServiceProvider::new().command::<T>()`.

<a name="testing"></a>
## Testing

Your tests run as a tenant with `crenspire_tenancy::run(tenant, async { .. })`, and requests pick their tenant as in production, such as `app.get("http://acme.test/dashboard")` or `app.get("/x").header("X-Tenant", "1")`. In database mode, point `TENANCY_DATABASE_URL_TEMPLATE` at `sqlite:///<temp dir>/tenant_{id}.sqlite?mode=rwc`.

Run the package's own tests with:

```shell
cargo test
```

<a name="known-limitations"></a>
## Known limitations and roadmap

- No global scopes exist in Laravel Rust, so single mode is opt-in per model and per query.
- Database cache, session, and queue stores follow the scoped default connection: give them an explicit central connection in database mode.
- The `tenancy` cache store has no locks; `cache::memo()` doesn't know about tenants, so don't switch tenants with `run` inside a request that reads memoized values.
- Tenant connections stay registered until `Tenancy::disconnect` or `delete`; with many tenants, mind `TENANCY_DATABASE_MAX_CONNECTIONS` times the number of active tenants.
- `delete` doesn't drop a tenant's database; `tenants:migrate --fresh` drops tables but not views.
- Roadmap: tenant-aware broadcasting channels, a `tenants:seed` command, dropping databases on delete.

## More packages

This package is one of crenspire's community packages for Laravel Rust. See them all at [github.com/crenspire](https://github.com/crenspire).

## License

MIT. See [LICENSE](LICENSE).
