#![allow(dead_code)]

use crenspire_tenancy::{IdentifyTenant, NewTenant, TenancyServiceProvider, Tenant};
use laravel::db;
use laravel::foundation::ApplicationBuilder;
use laravel::model::{Changes, Draft, Hooks, model};
use laravel::testing::prelude::*;

db::migrations!(fn test_migrations = "tests/fixtures/migrations");

#[path = "../fixtures/tenant/2026_12_04_000002_create_notes_table.rs"]
mod create_notes_table;

/// A tenant-owned model, for single mode.
#[model(hooks)]
pub struct Project {
    pub id: i64,
    pub tenant_id: i64,
    pub name: String,
}

impl Hooks for Project {
    async fn creating(project: &mut Draft<Self>) -> laravel::Result<()> {
        Ok(crenspire_tenancy::fill(project, Project::tenant_id)?)
    }

    async fn updating(&mut self, _changes: &Changes<Self>) -> laravel::Result<()> {
        Ok(crenspire_tenancy::verify(&self.tenant_id)?)
    }

    async fn deleting(&self) -> laravel::Result<()> {
        Ok(crenspire_tenancy::verify(&self.tenant_id)?)
    }
}

/// The current tenant's name, or `central`.
pub async fn whoami() -> String {
    crenspire_tenancy::current().map_or_else(|| "central".to_owned(), |tenant| tenant.name)
}

/// Add a note to the current database, and answer with how many it holds.
pub async fn count_notes() -> laravel::Result<String> {
    db::table("notes").insert(db::Values::new().set("body", "hi")).await?;

    Ok(db::table("notes").count().await?.to_string())
}

/// The provider, with the test tenant migrations.
pub fn provider() -> TenancyServiceProvider {
    TenancyServiceProvider::new().migrations(crenspire_tenancy::tenant_migrations![
        "2026_12_04_000002_create_notes_table" => create_notes_table::migrate,
    ])
}

pub fn configure() -> ApplicationBuilder {
    configure_with(provider())
}

/// The test application, installing the package with `provider`.
pub fn configure_with(provider: TenancyServiceProvider) -> ApplicationBuilder {
    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([
            ("APP_ENV", "testing"),
            ("DB_CONNECTION", "sqlite"),
            ("DATABASE_URL", "sqlite::memory:"),
            ("CACHE_STORE", "memory"),
            ("QUEUE_CONNECTION", "sync"),
            ("SESSION_DRIVER", "memory"),
            ("TENANCY_CENTRAL_DOMAINS", "example.com"),
        ])
        .with_providers(|providers| {
            providers.add(provider);
        })
        .with_migrations(test_migrations())
        .with_routing(|routing, _| {
            routing.web(|route| {
                route.get("/whoami", whoami).middleware(IdentifyTenant::new());
                route.get("/optional", whoami).middleware(IdentifyTenant::optional());
                route
                    .get("/t/{tenant}/whoami", whoami)
                    .middleware(IdentifyTenant::new());
                route.get("/notes", count_notes).middleware(IdentifyTenant::new());
            });
        })
        .refresh_database()
}

pub fn create() -> Application {
    configure().create()
}

/// Database mode, with each tenant's SQLite file in a directory of its own.
pub fn database_mode() -> Application {
    let directory = std::env::temp_dir().join(format!("crenspire-tenancy-{}", laravel::str::uuid()));
    std::fs::create_dir_all(&directory).expect("the temporary directory can be created");
    let template = format!("sqlite://{}/tenant_{{id}}.sqlite?mode=rwc", directory.display());

    configure()
        .with_envs([
            ("TENANCY_MODE", "database"),
            ("TENANCY_DATABASE_URL_TEMPLATE", template.as_str()),
        ])
        .create()
}

pub async fn tenant(name: &str, domains: &[&str]) -> Tenant {
    crenspire_tenancy::create(NewTenant::new(name).domains(domains.iter().copied()))
        .await
        .expect("the tenant is created")
}
