//! Pluggable storage backends.
//!
//! Core ships two backends: `fs` (a real library on disk) and `memory` (the
//! reference implementation the format's own tests run against). Every other
//! backend lives outside this crate — S3, GitHub, GitLab and Codeberg are
//! separate crates in `extensions/`, each with its own repository, manifest
//! and dependencies.
//!
//! A host links in the extensions it wants and registers them at startup:
//!
//! ```ignore
//! incipit_storage_s3::register();
//! incipit_storage_git::register();
//! ```
//!
//! Registration is compile-time linking, not dynamic loading: an extension
//! cannot be dropped into a running process, and the host decides what a
//! build can mount. That keeps the trust story simple — no `dlopen`, no
//! ABI juggling — while still letting core stay free of HTTP, credentials
//! and vendor SDKs.

use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex, OnceLock},
};

use crate::{error::Error, extensions::manifest::ExtensionManifest, storage::Storage};

/// Builds a backend from the URI remainder and its config object.
pub type Factory = fn(&str, &serde_json::Value) -> Result<Arc<dyn Storage>, Error>;

#[derive(Clone)]
struct Registration {
    manifest: ExtensionManifest,
    factory: Factory,
}

fn table() -> &'static Mutex<BTreeMap<String, Registration>> {
    static TABLE: OnceLock<Mutex<BTreeMap<String, Registration>>> = OnceLock::new();

    TABLE.get_or_init(|| Mutex::new(BTreeMap::new()))
}

/// Registers a backend for one scheme. Registering the same scheme twice
/// replaces the earlier factory, which is what a host wants when it prefers
/// one implementation over another.
pub fn register_backend(scheme: &str, manifest: ExtensionManifest, factory: Factory) {
    let scheme = scheme.to_lowercase();

    table()
        .lock()
        .expect("backend registry poisoned")
        .insert(scheme, Registration { manifest, factory });
}

/// The factory registered for a scheme, if any.
pub fn factory_for(scheme: &str) -> Option<Factory> {
    table()
        .lock()
        .expect("backend registry poisoned")
        .get(&scheme.to_lowercase())
        .map(|registration| registration.factory)
}

/// Manifests of every scheme registered by an extension crate.
pub fn registered_manifests() -> Vec<ExtensionManifest> {
    let mut seen: Vec<ExtensionManifest> = Vec::new();

    for registration in table()
        .lock()
        .expect("backend registry poisoned")
        .values()
    {
        if !seen.iter().any(|m| m.id == registration.manifest.id) {
            seen.push(registration.manifest.clone());
        }
    }

    seen
}

/// Schemes this build can mount: the two core backends plus everything the
/// host registered.
pub fn registered_schemes() -> Vec<String> {
    let mut schemes: Vec<String> = vec!["fs".into(), "memory".into()];

    for scheme in table()
        .lock()
        .expect("backend registry poisoned")
        .keys()
    {
        if !schemes.contains(scheme) {
            schemes.push(scheme.clone());
        }
    }

    schemes.sort();

    schemes
}
