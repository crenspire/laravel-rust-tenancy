mod common;

use crenspire_tenancy::{NewTenant, TenantKey};
use laravel::testing::prelude::*;

#[laravel::test(app = common::create)]
async fn tenants_are_created_and_found(app: Application) -> laravel::Result<()> {
    let acme = common::tenant("Acme", &["acme.test", "Acme.example"]).await;
    common::tenant("Globex", &["globex.test"]).await;
    assert!(matches!(acme.id, TenantKey::Int(_)));

    let found = crenspire_tenancy::find(&acme.id).await?;
    assert_eq!(found.name, "Acme");
    assert_eq!(found.domains, ["acme.example", "acme.test"]);

    assert_eq!(crenspire_tenancy::find_by_domain("ACME.test").await?.id, acme.id);
    let missing = crenspire_tenancy::find_by_domain("nobody.test").await.unwrap_err();
    assert!(crenspire_tenancy::is_not_found(&missing));
    assert_eq!(missing.status(), 404);

    assert_eq!(crenspire_tenancy::all().await?.len(), 2);

    crenspire_tenancy::delete(&acme.id).await?;
    app.assert_database_missing("tenant_domains", json!({ "domain": "acme.test" }))
        .await;
    assert!(crenspire_tenancy::find(&acme.id).await.is_err());

    Ok(())
}

fn with_string_keys() -> Application {
    common::configure().with_env("TENANCY_KEY_TYPE", "string").create()
}

#[laravel::test(app = with_string_keys)]
async fn string_keys_must_be_given(_app: Application) -> laravel::Result<()> {
    assert!(crenspire_tenancy::create(NewTenant::new("Acme")).await.is_err());

    let acme = crenspire_tenancy::create(NewTenant::new("Acme").id("acme")).await?;
    assert_eq!(acme.id, TenantKey::String("acme".into()));
    assert_eq!(crenspire_tenancy::find("acme").await?.id, acme.id);

    Ok(())
}

fn with_uuid_keys() -> Application {
    common::configure().with_env("TENANCY_KEY_TYPE", "uuid").create()
}

#[laravel::test(app = with_uuid_keys)]
async fn uuid_keys_are_generated(_app: Application) -> laravel::Result<()> {
    let acme = common::tenant("Acme", &["acme.test"]).await;
    assert!(acme.id.as_uuid().is_some());
    assert_eq!(crenspire_tenancy::find_by_domain("acme.test").await?.id, acme.id);

    Ok(())
}

#[laravel::test(app = common::create)]
async fn the_commands_list_and_create_tenants(app: Application) {
    app.command("tenants:create Acme acme.test")
        .await
        .assert_successful()
        .assert_error_output_contains("Created the tenant Acme");
    app.command("tenants:list")
        .await
        .assert_successful()
        .assert_output_contains("acme.test");
}

#[laravel::test]
async fn invalid_settings_stop_the_application_from_booting() {
    let error = common::configure()
        .with_envs([
            ("TENANCY_IDENTIFY", "subdomain,cookie"),
            ("TENANCY_NOT_FOUND_STATUS", "200"),
        ])
        .create()
        .boot()
        .await
        .expect_err("booting should fail")
        .to_string();

    assert!(error.contains("cookie"), "{error}");
    assert!(error.contains("TENANCY_NOT_FOUND_STATUS"), "{error}");
}
