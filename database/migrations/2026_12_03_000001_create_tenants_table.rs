use laravel::db::Transaction;

use crate::{KeyType, TenancyConfig};

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    let key_type = laravel::config().section::<TenancyConfig>().key_type;

    tx.schema()
        .create("tenants", |table| {
            match key_type {
                KeyType::Int => {
                    table.id();
                }
                KeyType::Uuid => {
                    table.uuid("id").primary();
                }
                KeyType::String => {
                    table.string("id").primary();
                }
            }
            table.string("name");
            table.json("data").nullable();
            table.timestamps();
        })
        .await
}
