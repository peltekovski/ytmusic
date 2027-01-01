//! Updates of YTMusic itself.
//!
//! A check fetches `latest.json` from the public releases page; it says nothing
//! about this PC. On Windows the update can be installed, and only if its signature
//! matches the public key in `tauri.conf.json`. Elsewhere people build the app
//! themselves, so it only says that there is newer source. `YTMUSIC_UPDATE_URL` points a development
//! build at another address, to try updates without publishing.

use serde::Serialize;

#[cfg(not(windows))]
pub use notice::*;
#[cfg(windows)]
pub use install::*;

#[derive(Serialize)]
pub struct Offer {
    version: String,
    /// First paragraph of the release notes.
    summary: String,
    /// Whether the app can install it, or only point to the source.
    installs: bool,
}

/// The first paragraph, on one line.
fn summary(notes: &str) -> String {
    notes.replace("\r\n", "\n").split("\n\n").next().unwrap_or("").replace('\n', " ")
}

#[cfg(windows)]
mod install {
    use super::{summary, Offer};
    use crate::{App, Problem, Reply};
    use std::sync::Mutex;
    use tauri::{AppHandle, Emitter, State};
    use tauri_plugin_updater::{Error, Update, UpdaterExt};

    /// What the last check found, so that exactly that gets installed.
    #[derive(Default)]
    pub struct Pending(Mutex<Option<Update>>);

    fn problem(message: &str, e: Error) -> Problem {
        let message = match e {
            Error::Minisign(_) | Error::SignatureUtf8(_) | Error::Base64(_) => {
                "The update's signature is wrong, so it was not installed. Try again later, or get the installer from the releases page.".into()
            }
            Error::Reqwest(_) | Error::Network(_) => format!("{message} Check your internet connection and try again."),
            _ => message.to_string(),
        };
        Problem { message, detail: e.to_string() }
    }

    #[tauri::command]
    pub async fn check_app_update(app: AppHandle, pending: State<'_, Pending>) -> Reply<Option<Offer>> {
        let failed = |e| problem("Could not check for a new version of YTMusic.", e);
        let mut builder = app.updater_builder();
        if let Ok(url) = std::env::var("YTMUSIC_UPDATE_URL") {
            let url = tauri::Url::parse(&url).map_err(|e| format!("YTMUSIC_UPDATE_URL is \"{url}\", which is not an address: {e}"))?;
            builder = builder.endpoints(vec![url]).map_err(failed)?;
        }
        let found = builder.build().map_err(failed)?.check().await.map_err(failed)?;
        let offer = found.as_ref().map(|u| Offer {
            version: u.version.clone(),
            summary: summary(u.body.as_deref().unwrap_or("")),
            installs: true,
        });
        *pending.0.lock().unwrap() = found;
        Ok(offer)
    }

    /// Downloads, verifies and installs. The installer closes this app and starts the new one.
    #[tauri::command]
    pub async fn install_app_update(app: AppHandle, state: State<'_, App>, pending: State<'_, Pending>) -> Reply<()> {
        let busy = || {
            if state.downloads.busy() || state.converts.busy() {
                return Err(Problem::from("Downloads or conversions are running. Install the update when they're finished.".to_string()));
            }
            Ok(())
        };
        busy()?;
        let update = pending.0.lock().unwrap().clone().ok_or_else(|| "Check for an update first.".to_string())?;
        let (mut got, mut shown) = (0u64, 0);
        let bytes = update
            .download(
                |chunk, total| {
                    got += chunk as u64;
                    let percent = total.map_or(0, |t| got * 100 / t.max(1));
                    if percent != shown {
                        shown = percent;
                        // Fails only while the window is closing.
                        let _ = app.emit("app-update", percent);
                    }
                },
                || {},
            )
            .await
            .map_err(|e| problem("The update could not be downloaded.", e))?;
        // The download takes a while; something may have been started meanwhile.
        busy()?;
        update.install(bytes).map_err(|e| problem("The update could not be installed.", e))?;
        app.restart();
    }
}

#[cfg(not(windows))]
mod notice {
    use super::{summary, Offer};
    use crate::{tools, Problem, Reply};
    use tauri::AppHandle;

    #[derive(serde::Deserialize)]
    struct Latest {
        version: String,
        #[serde(default)]
        notes: String,
    }

    #[tauri::command(async)]
    pub fn check_app_update(app: AppHandle) -> Reply<Option<Offer>> {
        let built_in = app.config().plugins.0["updater"]["endpoints"][0].as_str().unwrap_or_default().to_string();
        let url = std::env::var("YTMUSIC_UPDATE_URL").unwrap_or(built_in);
        let failed = |e: ureq::Error| Problem {
            message: "Could not check for a new version of YTMusic. Check your internet connection and try again.".into(),
            detail: format!("{url}: {e}"),
        };
        let latest: Latest = tools::agent().get(&url).call().map_err(failed)?.body_mut().read_json().map_err(failed)?;
        let newer = tools::newer(&latest.version, &app.package_info().version.to_string());
        Ok(newer.then(|| Offer { summary: summary(&latest.notes), version: latest.version, installs: false }))
    }

    #[tauri::command]
    pub fn install_app_update() -> Reply<()> {
        Err("This copy was built from source. Get the new source and build it again.".to_string().into())
    }
}
