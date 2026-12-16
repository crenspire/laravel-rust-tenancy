//! The `tenants:*` console commands.

use laravel::console::{Console, command};
use laravel::container::Inject;

use crate::config::Mode;
use crate::error::TenancyError;
use crate::service::Tenancy;
use crate::tenant::{NewTenant, Tenant};

/// The tenants that a `--tenants` option names, or every tenant when it's empty.
async fn selected(tenancy: &Tenancy, keys: Option<&str>) -> laravel::Result<Vec<Tenant>> {
    let keys: Vec<&str> = keys
        .unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|key| !key.is_empty())
        .collect();
    if keys.is_empty() {
        return tenancy.all().await;
    }
    let mut tenants = Vec::with_capacity(keys.len());
    for key in keys {
        tenants.push(tenancy.find(key).await?);
    }

    Ok(tenants)
}

/// List the tenants and their domains.
#[command("tenants:list")]
pub async fn list_tenants(console: &mut Console, tenancy: Inject<Tenancy>) -> laravel::Result<()> {
    let tenants = tenancy.all().await?;
    if tenants.is_empty() {
        console.info("There are no tenants.");
        return Ok(());
    }

    console.table(
        ["ID", "Name", "Domains", "Created"],
        tenants.iter().map(|tenant| {
            [
                tenant.id.to_string(),
                tenant.name.clone(),
                tenant.domains.join(", "),
                tenant
                    .created_at
                    .map(|created| created.strftime("%Y-%m-%d %H:%M").to_string())
                    .unwrap_or_default(),
            ]
        }),
    );

    Ok(())
}

/// Create a tenant, and in database mode its migrated database.
#[command("tenants:create")]
pub async fn create_tenant(
    /// The tenant's name.
    name: String,
    /// The tenant's domains, or subdomain labels.
    domains: Vec<String>,
    /// The tenant's key: required for string keys, generated otherwise.
    #[arg(long, value_name = "KEY")]
    id: Option<String>,
    console: &mut Console,
    tenancy: Inject<Tenancy>,
) -> laravel::Result<()> {
    let mut tenant = NewTenant::new(name).domains(domains);
    if let Some(id) = id {
        tenant = tenant.id(id);
    }
    let created = tenancy.create(tenant).await?;
    console.success(format!("Created the tenant {} ({}).", created.name, created.id));

    Ok(())
}

/// Run the tenant migrations on each tenant's database.
#[command("tenants:migrate")]
pub async fn migrate_tenants(
    /// Migrate only the tenants with these comma-separated keys.
    #[arg(long, value_name = "KEYS")]
    tenants: Option<String>,
    /// Drop every table of each tenant's database first.
    #[arg(long)]
    fresh: bool,
    console: &mut Console,
    tenancy: Inject<Tenancy>,
) -> laravel::Result<()> {
    if tenancy.config().mode != Mode::Database {
        return Err(laravel::Error::msg(
            "tenants:migrate runs only in database mode (TENANCY_MODE=database); in single mode, `migrate` migrates \
             every tenant's tables",
        ));
    }
    if tenancy.extensions().tenant_migrations().is_empty() {
        console.warn("There are no tenant migrations: register them with `TenancyServiceProvider::migrations(..)`.");
        return Ok(());
    }
    for tenant in selected(&tenancy, tenants.as_deref()).await? {
        let ran = tenancy
            .migrate(&tenant, fresh)
            .await
            .map_err(|error| error.context(format!("tenant {}", tenant.id)))?;
        console.step(format!("Tenant {} ({}): ran {ran} migrations.", tenant.id, tenant.name));
    }

    Ok(())
}

/// Run a tenant command as each tenant.
#[command("tenants:run")]
pub async fn run_as_tenants(
    /// A command registered with `TenancyServiceProvider::command::<T>()`.
    command: String,
    /// The command's own options and arguments, after `--`.
    #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
    arguments: Vec<String>,
    /// Run only as the tenants with these comma-separated keys.
    #[arg(long, value_name = "KEYS")]
    tenants: Option<String>,
    console: &mut Console,
    tenancy: Inject<Tenancy>,
) -> laravel::Result<()> {
    let Some(run) = tenancy.extensions().commands.get(&command).copied() else {
        return Err(TenancyError::UnknownCommand {
            registered: tenancy.extensions().command_names().join(", "),
            name: command,
        }
        .into());
    };

    for tenant in selected(&tenancy, tenants.as_deref()).await? {
        console.step(format!("Tenant {} ({}): {command}", tenant.id, tenant.name));
        let mut argv = Vec::with_capacity(arguments.len() + 1);
        argv.push(command.clone());
        argv.extend(arguments.iter().cloned());
        let id = tenant.id.to_string();
        tenancy
            .run(tenant, run(argv, console))
            .await?
            .map_err(|error| error.context(format!("tenant {id}")))?;
    }

    Ok(())
}
