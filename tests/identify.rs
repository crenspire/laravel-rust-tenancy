mod common;

use laravel::testing::prelude::*;

#[laravel::test(app = common::create)]
async fn the_domain_identifies_the_tenant(app: Application) {
    common::tenant("Acme", &["acme.test"]).await;

    app.get("http://acme.test/whoami").await.assert_ok().assert_see("Acme");
    app.get("http://unknown.test/whoami").await.assert_not_found();
    app.get("http://example.com/whoami")
        .await
        .assert_ok()
        .assert_see("central");
    app.get("http://unknown.test/optional").await.assert_not_found();
}

fn by_subdomain() -> Application {
    common::configure()
        .with_env("TENANCY_IDENTIFY", "domain,subdomain")
        .create()
}

#[laravel::test(app = by_subdomain)]
async fn the_subdomain_identifies_the_tenant(app: Application) {
    common::tenant("Acme", &["acme"]).await;
    common::tenant("Globex", &["globex.test"]).await;

    app.get("http://acme.example.com/whoami")
        .await
        .assert_ok()
        .assert_see("Acme");
    app.get("http://globex.test/whoami")
        .await
        .assert_ok()
        .assert_see("Globex");
    app.get("http://nobody.example.com/whoami").await.assert_not_found();
}

fn by_header() -> Application {
    common::configure().with_env("TENANCY_IDENTIFY", "header").create()
}

#[laravel::test(app = by_header)]
async fn the_header_identifies_the_tenant(app: Application) {
    let acme = common::tenant("Acme", &[]).await;

    app.get("/whoami")
        .header("X-Tenant", acme.id.to_string())
        .await
        .assert_ok()
        .assert_see("Acme");
    app.get("/whoami").header("X-Tenant", "999999").await.assert_not_found();
    app.get("/whoami")
        .header("X-Tenant", "not-a-number")
        .await
        .assert_not_found();
    app.get("/whoami").await.assert_not_found();
    app.get("/optional").await.assert_ok().assert_see("central");
}

fn by_path() -> Application {
    common::configure().with_env("TENANCY_IDENTIFY", "path").create()
}

#[laravel::test(app = by_path)]
async fn the_path_identifies_the_tenant(app: Application) {
    let acme = common::tenant("Acme", &[]).await;

    app.get(&format!("/t/{}/whoami", acme.id))
        .await
        .assert_ok()
        .assert_see("Acme");
    app.get("/t/999999/whoami").await.assert_not_found();
}

fn continuing() -> Application {
    common::configure().with_env("TENANCY_NOT_FOUND_STATUS", "0").create()
}

#[laravel::test(app = continuing)]
async fn status_zero_continues_as_no_tenant(app: Application) {
    app.get("http://unknown.test/whoami")
        .await
        .assert_ok()
        .assert_see("central");
}

fn by_resolver() -> Application {
    use crenspire_tenancy::Lookup;

    common::configure_with(
        common::provider().resolver(|request| request.header("x-team").map(|team| Lookup::Domain(team.to_owned()))),
    )
    .create()
}

#[laravel::test(app = by_resolver)]
async fn a_resolver_identifies_the_tenant(app: Application) {
    common::tenant("Acme", &["acme"]).await;

    app.get("/whoami")
        .header("x-team", "acme")
        .await
        .assert_ok()
        .assert_see("Acme");
    app.get("/whoami").header("x-team", "nobody").await.assert_not_found();
}
