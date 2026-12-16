mod common;

use common::Project;
use crenspire_tenancy::TenancyError;
use laravel::model::create;
use laravel::testing::prelude::*;

#[laravel::test(app = common::create)]
async fn tenant_rows_are_filled_scoped_and_guarded(_app: Application) -> laravel::Result<()> {
    let acme = common::tenant("Acme", &[]).await;
    let globex = common::tenant("Globex", &[]).await;

    let website =
        crenspire_tenancy::run(acme.clone(), async { create!(Project { name: "Website", .. }).await }).await??;
    assert_eq!(Some(website.tenant_id), acme.id.as_int());
    crenspire_tenancy::run(globex.clone(), async { create!(Project { name: "Shop", .. }).await }).await??;

    let names = crenspire_tenancy::run(acme.clone(), async {
        Project::query()
            .filter(crenspire_tenancy::scope(Project::tenant_id))
            .get()
            .await
    })
    .await??;
    assert_eq!(names.len(), 1);
    assert_eq!(names[0].name, "Website");

    // As no tenant, the scope matches nothing.
    let none = Project::query()
        .filter(crenspire_tenancy::scope(Project::tenant_id))
        .count()
        .await?;
    assert_eq!(none, 0);
    let counted = crenspire_tenancy::run(globex.clone(), async {
        laravel::db::table("projects")
            .scope(crenspire_tenancy::scoped)
            .count()
            .await
    })
    .await??;
    assert_eq!(counted, 1);

    // Another tenant can't delete the row.
    let error = crenspire_tenancy::run(globex, async { website.delete().await })
        .await?
        .unwrap_err();
    assert!(matches!(
        error.downcast_ref::<TenancyError>(),
        Some(TenancyError::WrongTenant { .. })
    ));
    assert_eq!(error.status(), 404);

    Ok(())
}

#[laravel::test(app = common::create)]
async fn keys_and_paths_carry_the_tenant(_app: Application) -> laravel::Result<()> {
    let acme = common::tenant("Acme", &[]).await;
    assert_eq!(crenspire_tenancy::cache_key("plan"), "plan");
    assert_eq!(crenspire_tenancy::path("invoices/1.pdf"), "invoices/1.pdf");

    let id = acme.id.to_string();
    let (key, path, current) = crenspire_tenancy::run(acme, async {
        (
            crenspire_tenancy::cache_key("plan"),
            crenspire_tenancy::path("/invoices/1.pdf"),
            crenspire_tenancy::current().map(|tenant| tenant.name),
        )
    })
    .await?;
    assert_eq!(key, format!("tenant_{id}:plan"));
    assert_eq!(path, format!("tenants/{id}/invoices/1.pdf"));
    assert_eq!(current.as_deref(), Some("Acme"));
    assert!(crenspire_tenancy::current().is_none());

    Ok(())
}

fn tenancy_cache() -> Application {
    common::configure().with_env("CACHE_STORE", "tenancy").create()
}

#[laravel::test(app = tenancy_cache)]
async fn the_tenancy_cache_store_keeps_tenants_apart(_app: Application) -> laravel::Result<()> {
    let acme = common::tenant("Acme", &[]).await;
    let globex = common::tenant("Globex", &[]).await;

    crenspire_tenancy::run(acme.clone(), laravel::cache::put("plan", "pro", 10.minutes())).await??;
    let theirs: Option<String> = crenspire_tenancy::run(globex, laravel::cache::get("plan")).await??;
    let ours: Option<String> = crenspire_tenancy::run(acme.clone(), laravel::cache::get("plan")).await??;
    assert_eq!(theirs, None);
    assert_eq!(ours.as_deref(), Some("pro"));

    let flushed = crenspire_tenancy::run(acme, laravel::cache::flush()).await?;
    assert!(flushed.is_err());

    Ok(())
}
