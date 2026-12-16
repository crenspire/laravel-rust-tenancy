//! The package's service.

use std::fmt;
use std::sync::{Arc, Mutex};

use laravel::container::Inject;

use crate::config::{Identifier, TenancyConfig};
use crate::extensions::TenancyExtensions;

/// The package's service: its settings and what the application registered. Most code uses the
/// crate's free functions, which resolve it; inject it as `Inject<Tenancy>` to call its methods
/// directly.
pub struct Tenancy {
    pub(crate) config: TenancyConfig,
    pub(crate) identifiers: Vec<Identifier>,
    pub(crate) extensions: Arc<TenancyExtensions>,
    /// Held while a tenant's connection is registered, so two requests don't register it twice.
    pub(crate) connecting: Mutex<()>,
}

impl Tenancy {
    /// Build the service from the final settings and the application's registrations.
    ///
    /// # Errors
    ///
    /// Returns the settings' problems, as [`TenancyConfig::check`] does.
    pub fn new(config: TenancyConfig, extensions: Arc<TenancyExtensions>) -> Result<Self, String> {
        config.check(extensions.has_resolver(), extensions.has_database_url())?;
        let identifiers = config.identifiers(extensions.has_resolver())?;

        Ok(Self {
            config,
            identifiers,
            extensions,
            connecting: Mutex::new(()),
        })
    }

    /// The package's settings.
    #[must_use]
    pub const fn config(&self) -> &TenancyConfig {
        &self.config
    }

    /// What the application registered on the `TenancyServiceProvider`.
    #[must_use]
    pub fn extensions(&self) -> &TenancyExtensions {
        &self.extensions
    }

    /// The identifiers that [`IdentifyTenant`](crate::IdentifyTenant) tries, in order.
    #[must_use]
    pub fn identifiers(&self) -> &[Identifier] {
        &self.identifiers
    }
}

impl fmt::Debug for Tenancy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Tenancy")
            .field("config", &self.config)
            .field("identifiers", &self.identifiers)
            .field("extensions", &self.extensions)
            .finish_non_exhaustive()
    }
}

/// The application's [`Tenancy`] service.
///
/// # Errors
///
/// Fails when the application didn't register
/// [`TenancyServiceProvider`](crate::TenancyServiceProvider), or its settings are invalid.
///
/// # Panics
///
/// Panics outside the application, such as in a task spawned with `tokio::spawn`.
pub async fn tenancy() -> laravel::Result<Inject<Tenancy>> {
    laravel::resolve::<Tenancy>().await
}
