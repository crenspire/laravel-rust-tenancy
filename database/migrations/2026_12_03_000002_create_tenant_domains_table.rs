use laravel::db::Transaction;

use crate::TenancyConfig;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    let key_type = laravel::config().section::<TenancyConfig>().key_type;

    tx.schema()
        .create("tenant_domains", |table| {
            table.id();
            table.string("domain").unique();
            crate::key_column(table, "tenant_id", key_type).index();
            table
                .foreign(["tenant_id"])
                .references("tenants", ["id"])
                .cascade_on_delete();
            table.timestamps();
        })
        .await
}
