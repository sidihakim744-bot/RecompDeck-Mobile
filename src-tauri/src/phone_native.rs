//! The phone's world, answered in one place: whether first-time setup is done, what Android says
//! about notifications and the device, and the closed list of what this phone version can do
//! compared to the computer one (the capability manifest). The phone layout asks here instead of
//! guessing, so the start-up routing and the Capabilities screen both read the core's answer.
//!
//! Anything no existing helper can tell us is `null`, never a made-up value: there is no
//! connectivity or night-mode helper in the Android project yet (`ScreenPlugin.kt` answers
//! orientation, insets, device, haptics and text sharing only), so `networkType` and
//! `systemTheme` stay null until one exists. The device facts come from `android::device` (the
//! same plugin call `android_device` makes) and the notification permission from the
//! notification plugin, the one `show_notification` already asks through.

use serde::Serialize;
use serde_json::{json, Value};
use tauri::{AppHandle, State};

use crate::App;

/// One line of the capability manifest: a desktop capability and where the phone stands on it
/// today. `labelKey` and `note` are the fixed English texts the page translates with `t()`;
/// `status` is one of `supported`, `partial`, `missing`, `blocked`. The page registers the same
/// texts with `N_()` in `ui/phone.js` (the i18n tooling only collects literals there), and a
/// test there keeps the two in step.
#[derive(Serialize, Clone, Copy)]
pub struct Capability {
    pub id: &'static str,
    #[serde(rename = "labelKey")]
    pub label_key: &'static str,
    pub status: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<&'static str>,
}

/// The manifest, in the code on purpose: it is a statement about this build, not player data, so
/// no data file the player could edit. Statuses say what the phone does today, not what the core
/// could do: the badges and the host choice exist in the core already, the phone just doesn't
/// offer them yet.
const CAPABILITIES: &[Capability] = &[
    Capability { id: "cover_badges", label_key: "Cover Badges", status: "missing", note: Some("The core knows which copies match each game, but the phone covers don't show those badges yet.") },
    Capability { id: "host_chooser", label_key: "Download Host Choice", status: "missing", note: Some("The phone uses the core's recommended download; picking a specific host yourself isn't offered yet.") },
    Capability { id: "setup_wizard", label_key: "First-Time Setup Wizard", status: "partial", note: Some("A shorter first-time setup runs on the phone today; the full seven-screen wizard isn't here yet.") },
    Capability { id: "torrent", label_key: "Torrent Downloads", status: "missing", note: Some("Torrents, picking their files and several at once work on a computer; the phone has no torrent screen yet.") },
    Capability { id: "downloads", label_key: "Downloads and Queue", status: "partial", note: Some("Resume, cancel and the queue are here; pausing a running download isn't offered yet.") },
    Capability { id: "library_tags", label_key: "Library Statuses and Tags", status: "partial", note: Some("Game statuses show on the phone; your own tags aren't shown or edited there yet.") },
    Capability { id: "lifecycle_events", label_key: "Game Lifecycle Events", status: "missing", note: Some("Not applicable on mobile: Android apps don't report the lifecycle events a PC game does.") },
    Capability { id: "startup_rescan", label_key: "Rescan at Startup", status: "partial", note: Some("Games installed on the phone are picked up at startup and on return; scanning folders is computer-only.") },
    Capability { id: "theme_packs", label_key: "Theme Packs", status: "missing", note: Some("Not on mobile: the phone has Dark, OLED and Light looks, but no theme packs.") },
    Capability { id: "command_palette", label_key: "Command Palette", status: "missing", note: Some("There's no Ctrl+K palette on a keyboard-less phone yet; search covers finding games.") },
    Capability { id: "big_picture", label_key: "Big Picture Phone Mode", status: "supported", note: None },
    Capability { id: "install_notifications", label_key: "Install-Finished Notifications", status: "supported", note: Some("A notification when a download ends, when Android has granted the notification permission.") },
];

/// The whole manifest, as the page shows it.
pub fn capabilities() -> Vec<Capability> {
    CAPABILITIES.to_vec()
}

/// The manifest alone, for the Capabilities screen.
#[tauri::command]
pub fn phone_capabilities() -> Vec<Capability> {
    capabilities()
}

/// The phone's world as `phone_state` answers it. Pure, so the shape (and the honest nulls) are
/// tested without a device: `first_run_done` from the settings, `notifications` the permission
/// word or null when nobody could ask, `device` what `android::device` said or null off Android.
pub fn state_json(first_run_done: bool, notifications: Option<&str>, device: Option<Value>) -> Value {
    json!({
        "firstRunDone": first_run_done,
        "notifications": notifications,
        "networkType": Value::Null,
        "systemTheme": Value::Null,
        "device": device,
        "capabilities": capabilities(),
    })
}

/// The notification permission as one word (`granted`, `denied`, `prompt`), through the plugin
/// `show_notification` uses. Null off Android, where this state is not for: on a computer the
/// plugin always says granted, which would only pretend to be a phone answer.
#[cfg(target_os = "android")]
fn notifications_word(app: &AppHandle) -> Option<&'static str> {
    use tauri_plugin_notification::{NotificationExt, PermissionState};
    match app.notification().permission_state() {
        Ok(PermissionState::Granted) => Some("granted"),
        Ok(PermissionState::Denied) => Some("denied"),
        Ok(PermissionState::Prompt | PermissionState::PromptWithRationale) => Some("prompt"),
        Err(_) => None,
    }
}

/// What the phone knows about where it starts and what surrounds it: first-run done or not (the
/// start-up routing's one question), the notification permission, the network type and system
/// theme (null until an Android helper can answer them), the device facts, and the manifest.
#[tauri::command(async)]
pub fn phone_state(app: AppHandle, st: State<'_, App>) -> Value {
    let first_run_done = st.lib.lock().unwrap().settings.setup_done;
    #[cfg(target_os = "android")]
    let (notifications, device) = (notifications_word(&app), crate::android::device().ok());
    #[cfg(not(target_os = "android"))]
    let (notifications, device) = {
        let _ = &app;
        (None, None)
    };
    state_json(first_run_done, notifications, device)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifest_ids_are_unique() {
        let mut ids: Vec<&str> = CAPABILITIES.iter().map(|c| c.id).collect();
        let n = ids.len();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), n);
    }

    #[test]
    fn manifest_statuses_are_the_closed_set() {
        for c in CAPABILITIES {
            assert!(["supported", "partial", "missing", "blocked"].contains(&c.status), "{}", c.id);
            assert!(!c.label_key.is_empty(), "{}", c.id);
        }
    }

    #[test]
    fn state_answers_first_run_and_the_honest_nulls() {
        let v = state_json(false, Some("prompt"), None);
        assert_eq!(v["firstRunDone"], json!(false));
        assert_eq!(v["notifications"], json!("prompt"));
        assert!(v["networkType"].is_null());
        assert!(v["systemTheme"].is_null());
        assert!(v["device"].is_null());
        assert_eq!(v["capabilities"].as_array().unwrap().len(), CAPABILITIES.len());
    }

    #[test]
    fn state_passes_the_device_through() {
        let dev = json!({ "sw": 411, "pad": false });
        let v = state_json(true, None, Some(dev.clone()));
        assert_eq!(v["firstRunDone"], json!(true));
        assert!(v["notifications"].is_null());
        assert_eq!(v["device"], dev);
    }

    #[test]
    fn manifest_serializes_with_camel_case_label_key() {
        let v = serde_json::to_value(&CAPABILITIES[0]).unwrap();
        assert_eq!(v["id"], json!("cover_badges"));
        assert_eq!(v["labelKey"], json!("Cover Badges"));
        assert_eq!(v["status"], json!("missing"));
        assert!(v["note"].as_str().is_some_and(|s| !s.is_empty()));
        // No note, no key: an absent note never becomes an empty string the page would translate.
        let bare = serde_json::to_value(&CAPABILITIES.iter().find(|c| c.id == "big_picture").unwrap()).unwrap();
        assert!(bare.get("note").is_none());
    }
}
