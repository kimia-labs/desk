//! Auto-update through Tauri's updater. It asks on launch and from Settings, and installs only
//! when the user clicks. The plugin refuses any download not signed for the public key built into
//! this app.
//!
//! Off unless the build's config has `plugins.updater` with a public key and an endpoint, which
//! only the release workflow adds (docs/release.md). Development builds never check.

use std::sync::Arc;

use desk_model::{Error, Result};
use tauri::{AppHandle, Manager};
use tauri_plugin_updater::{Update, UpdaterExt};

use crate::app::App;
use crate::dto::{UpdateInfo, UpdateStatus};

/// Managed state: is the updater set up in this build?
pub struct Updates(bool);

fn is_configured(config: &tauri::Config) -> bool {
    let Some(updater) = config.plugins.0.get("updater") else {
        return false;
    };
    let has_key = updater["pubkey"]
        .as_str()
        .is_some_and(|k| !k.trim().is_empty());
    has_key
        && updater["endpoints"]
            .as_array()
            .is_some_and(|e| !e.is_empty())
}

/// Call once in setup. A bad updater config costs updates, never the launch.
pub fn init(handle: &AppHandle) {
    let is_on = is_configured(handle.config())
        && handle
            .plugin(tauri_plugin_updater::Builder::new().build())
            .inspect_err(|e| tracing::error!(error = %e, "updater off: bad config"))
            .is_ok();
    handle.manage(Updates(is_on));
}

fn failed(what: &str) -> impl Fn(tauri_plugin_updater::Error) -> Error {
    move |e| Error::Other(format!("{what}: {e}"))
}

async fn latest(handle: &AppHandle) -> Result<Option<Update>> {
    let updater = handle.updater().map_err(failed("updates"))?;
    updater
        .check()
        .await
        .map_err(failed("couldn't check for updates"))
}

pub async fn check(handle: &AppHandle) -> Result<UpdateStatus> {
    let configured = handle.state::<Updates>().0;
    let available = match configured {
        true => latest(handle).await?,
        false => None,
    };
    Ok(UpdateStatus {
        configured,
        current: handle.package_info().version.to_string(),
        available: available.map(|u| UpdateInfo {
            notes: u.body.filter(|n| !n.trim().is_empty()),
            version: u.version,
        }),
    })
}

/// Downloads `version` (the one the user saw), checks its signature, installs and restarts.
/// Refused while an algo runs or an order is on its way, and none can start once installing.
pub async fn install(handle: &AppHandle, app: &Arc<App>, version: &str) -> Result<()> {
    if !handle.state::<Updates>().0 {
        return Err(Error::Other("updates aren't set up in this build".into()));
    }
    drop(app.exclusive().await?); // before a long download, and again after it
    let update = latest(handle).await?.filter(|u| u.version == version);
    let Some(update) = update else {
        return Err(Error::Rejected {
            code: "update_changed".into(),
            message: "that update was replaced by another. Check again".into(),
        });
    };
    // fails unless the signature matches the built-in public key and this version
    let bytes = update
        .download(|_, _| {}, || {})
        .await
        .map_err(failed("update not downloaded"))?;
    app.rest_dead_man().await;
    let _nothing_signs = app.exclusive().await?;
    app.lock();
    tauri::async_runtime::spawn_blocking(move || update.install(bytes))
        .await
        .map_err(|e| Error::Other(format!("update not installed: {e}")))?
        .map_err(failed("update not installed"))?;
    tracing::info!(version, "update installed; restarting");
    handle.restart()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn off_until_a_key_and_an_endpoint_are_set() {
        let on = |plugins: serde_json::Value| {
            let config = json!({"identifier": "x", "plugins": plugins});
            is_configured(&serde_json::from_value(config).unwrap())
        };
        assert!(!on(json!({})));
        assert!(!on(
            json!({"updater": {"pubkey": "", "endpoints": ["https://x.y/latest.json"]}})
        ));
        assert!(!on(json!({"updater": {"pubkey": "k", "endpoints": []}})));
        assert!(on(
            json!({"updater": {"pubkey": "k", "endpoints": ["https://x.y/latest.json"]}})
        ));
    }

    /// The repo holds no key or address: only the release workflow turns updates on.
    #[test]
    fn the_checked_in_config_has_updates_off() {
        let config = serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        assert!(!is_configured(&config));
        assert!(!include_str!("../tauri.release.conf.json").contains("updater"));
    }
}
