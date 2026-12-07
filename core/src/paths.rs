//! Configuration locations for Incipit's extensions and library locations.
//!
//! These are *host* paths (the machine running Incipit), not library paths.
//! Override with `INCIPIT_HOME` for tests or portable setups.

use std::path::PathBuf;

/// Root for host-side state: extensions, extension state, saved locations.
pub fn config_dir() -> PathBuf {
    if let Ok(home) = std::env::var("INCIPIT_HOME") {
        return PathBuf::from(home);
    }

    let base = std::env::var("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("."));

    if cfg!(target_os = "macos") {
        base.join("Library").join("Application Support").join("Incipit")
    } else if cfg!(target_os = "windows") {
        std::env::var("APPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|_| base.join("Incipit"))
            .join("Incipit")
    } else {
        base.join(".config").join("incipit")
    }
}

/// Where installed extensions live (one directory per extension id).
pub fn extensions_dir() -> PathBuf {
    config_dir().join("extensions")
}

/// Saved named library locations (backend URI + config).
pub fn locations_file() -> PathBuf {
    config_dir().join("locations.json")
}

/// Trusted publisher keys for extension signing.
pub fn trusted_publishers_file() -> PathBuf {
    config_dir().join("trusted-publishers.json")
}

/// Extension enable/disable state.
pub fn extensions_state_file() -> PathBuf {
    config_dir().join("extensions-state.json")
}
