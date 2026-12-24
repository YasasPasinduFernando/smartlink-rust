//! Optional StatusNotifierItem tray via `ksni` (D-Bus only, no GTK tray deps).
//!
//! When the `tray` feature is disabled or spawning fails (no SNI host), the GUI
//! continues without a tray — window close still exits the GUI process only.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;

use tracing::{info, warn};

/// Shared quit flag observed by the GTK loop.
#[derive(Clone, Default)]
pub struct TrayQuitFlag {
    inner: Arc<AtomicBool>,
}

impl TrayQuitFlag {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn request_quit(&self) {
        self.inner.store(true, Ordering::SeqCst);
    }

    pub fn is_set(&self) -> bool {
        self.inner.load(Ordering::SeqCst)
    }
}

/// Try to start a minimal tray. Returns `None` when unavailable.
pub fn try_spawn_tray(quit: TrayQuitFlag) -> Option<()> {
    #[cfg(feature = "tray")]
    {
        match spawn_ksni(quit) {
            Ok(()) => Some(()),
            Err(e) => {
                warn!(error = %e, "system tray unavailable; continuing without tray");
                None
            }
        }
    }
    #[cfg(not(feature = "tray"))]
    {
        let _ = quit;
        // Tray feature disabled at compile time — optional by design.
        info!("smartlink-gui built without tray feature");
        None
    }
}

#[cfg(feature = "tray")]
fn spawn_ksni(quit: TrayQuitFlag) -> Result<(), String> {
    thread::Builder::new()
        .name("smartlink-tray".into())
        .spawn(move || {
            let rt = match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(rt) => rt,
                Err(e) => {
                    warn!(error = %e, "tray tokio runtime failed");
                    return;
                }
            };
            rt.block_on(async move {
                use ksni::TrayMethods;
                let tray = SmartLinkTray { quit: quit.clone() };
                match tray.spawn().await {
                    Ok(_handle) => {
                        info!("StatusNotifierItem tray started");
                        // Keep the tray thread alive until quit is requested.
                        while !quit.is_set() {
                            tokio::time::sleep(std::time::Duration::from_millis(400)).await;
                        }
                    }
                    Err(e) => warn!(error = %e, "ksni tray spawn failed"),
                }
            });
        })
        .map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg(feature = "tray")]
struct SmartLinkTray {
    quit: TrayQuitFlag,
}

#[cfg(feature = "tray")]
impl ksni::Tray for SmartLinkTray {
    fn id(&self) -> String {
        "smartlink-gui".into()
    }

    fn title(&self) -> String {
        "SmartLink".into()
    }

    fn icon_name(&self) -> String {
        // Theme icon; packaging SVG can be installed as "smartlink".
        "network-wireless".into()
    }

    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        use ksni::menu::*;
        vec![
            StandardItem {
                label: "SmartLink GUI".into(),
                enabled: false,
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            StandardItem {
                label: "Quit GUI".into(),
                icon_name: "application-exit".into(),
                activate: Box::new(|this: &mut Self| this.quit.request_quit()),
                ..Default::default()
            }
            .into(),
        ]
    }
}
