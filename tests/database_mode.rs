mod common;

use laravel::testing::prelude::*;

#[laravel::test(app = common::database_mode)]
async fn each_tenant_gets_a_migrated_database_of_its_own(app: Application) -> laravel::Result<()> {
    let acme = common::tenant("Acme", &["acme.test"]).await;
    common::tenant("Globex", &["globex.test"]).await;

    app.get("http://acme.test/notes").await.assert_ok().assert_see("1");
    app.get("http://acme.test/notes").await.assert_ok().assert_see("2");
    app.get("http://globex.test/notes").await.assert_ok().assert_see("1");

    // The tenants tables stay on the central database, even as a tenant.
    let found = crenspire_tenancy::run(acme.clone(), async {
        let name = laravel::db::default_connection()?.name().to_owned();
        let tenant = crenspire_tenancy::find_by_domain("globex.test").await?;
        let central =
            crenspire_tenancy::central(async { laravel::db::default_connection().map(|c| c.name().to_owned()) })
                .await??;
        Ok::<_, laravel::Error>((name, tenant.name, central))
    })
    .await??;
    assert_eq!(found.0, format!("tenant_{}", acme.id));
    assert_eq!(found.1, "Globex");
    assert_eq!(found.2, "sqlite");

    app.command("tenants:migrate")
        .await
        .assert_successful()
        .assert_error_output_contains("ran 0 migrations");

    Ok(())
}
