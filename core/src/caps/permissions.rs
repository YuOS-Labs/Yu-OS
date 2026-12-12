//! macOS (Entitlements + TCC) / Windows (MSIX + Privacy Settings) coarse
//! permission model for third-party Apps.
//!
//! Apps declare `"permissions": [...]` at the top level of `app.json`.
//! The 21 permissions are divided into three tiers:
//! - [`PermissionTier::Entitlement`] (Tier 1): granted automatically on
//!   declaration without prompting (`background` emits a notification);
//!   revocable in Settings.
//! - [`PermissionTier::Privacy`] (Tier 2): prompts once on first use and
//!   persists the user's choice per App; revocable in Settings › Privacy.
//! - [`PermissionTier::SettingsOnly`] (Tier 3): never prompts; must be
//!   manually enabled by the user in Settings › Privacy & Security.

use std::fmt;
use std::path::Path;

use serde::{Deserialize, Serialize};

use super::cap::{Cap, CapSet};
use super::risk::Risk;
use super::scope::Scope;
use super::verb::Verb;

/// Standard user folders under `$HOME` mounted when `files` is granted.
pub const USER_FOLDERS: &[&str] = &[
    "Documents",
    "Downloads",
    "Pictures",
    "Music",
    "Videos",
    "Desktop",
];

/// Authorization tier for a coarse App permission.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PermissionTier {
    /// Tier 1: Granted on declaration without prompting; revocable in Settings.
    Entitlement,
    /// Tier 2: Prompts once on first use, persisted per App; revocable in Settings.
    Privacy,
    /// Tier 3: Never prompts; user must manually enable in Settings.
    SettingsOnly,
}

impl PermissionTier {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Entitlement => "entitlement",
            Self::Privacy => "privacy",
            Self::SettingsOnly => "settings-only",
        }
    }
}

/// The coarse permissions an App can declare in `app.json`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum AppPermission {
    // Tier 1: Entitlement (declare -> granted, no prompt)
    Network,
    Background,
    Usb,
    Printing,
    // Tier 2: Privacy / TCC (prompt once on first use)
    Files,
    Camera,
    Microphone,
    Location,
    Bluetooth,
    Contacts,
    Calendar,
    CalendarInvitations,
    CalendarWrite,
    Screen,
    Notifications,
    Apps,
    Clipboard,
    Ai,
    Browser,
    // Tier 3: Settings only (manual toggle in Settings)
    FullDisk,
    Accessibility,
    InputMonitoring,
}

pub const ALL_APP_PERMISSIONS: &[AppPermission] = &[
    AppPermission::Network,
    AppPermission::Background,
    AppPermission::Usb,
    AppPermission::Printing,
    AppPermission::Files,
    AppPermission::Camera,
    AppPermission::Microphone,
    AppPermission::Location,
    AppPermission::Bluetooth,
    AppPermission::Contacts,
    AppPermission::Calendar,
    AppPermission::CalendarInvitations,
    AppPermission::CalendarWrite,
    AppPermission::Screen,
    AppPermission::Notifications,
    AppPermission::Apps,
    AppPermission::Clipboard,
    AppPermission::Ai,
    AppPermission::Browser,
    AppPermission::FullDisk,
    AppPermission::Accessibility,
    AppPermission::InputMonitoring,
];

impl AppPermission {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Network => "network",
            Self::Background => "background",
            Self::Usb => "usb",
            Self::Printing => "printing",
            Self::Files => "files",
            Self::Camera => "camera",
            Self::Microphone => "microphone",
            Self::Location => "location",
            Self::Bluetooth => "bluetooth",
            Self::Contacts => "contacts",
            Self::Calendar => "calendar",
            Self::CalendarInvitations => "calendar-invitations",
            Self::CalendarWrite => "calendar-write",
            Self::Screen => "screen",
            Self::Notifications => "notifications",
            Self::Apps => "apps",
            Self::Clipboard => "clipboard",
            Self::Ai => "ai",
            Self::Browser => "browser",
            Self::FullDisk => "full-disk",
            Self::Accessibility => "accessibility",
            Self::InputMonitoring => "input-monitoring",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim() {
            "network" => Some(Self::Network),
            "background" => Some(Self::Background),
            "usb" => Some(Self::Usb),
            "printing" => Some(Self::Printing),
            "files" => Some(Self::Files),
            "camera" => Some(Self::Camera),
            "microphone" => Some(Self::Microphone),
            "location" => Some(Self::Location),
            "bluetooth" => Some(Self::Bluetooth),
            "contacts" => Some(Self::Contacts),
            "calendar" => Some(Self::Calendar),
            "calendar-invitations" => Some(Self::CalendarInvitations),
            "calendar-write" => Some(Self::CalendarWrite),
            "screen" => Some(Self::Screen),
            "notifications" => Some(Self::Notifications),
            "apps" => Some(Self::Apps),
            "clipboard" => Some(Self::Clipboard),
            "ai" => Some(Self::Ai),
            "browser" => Some(Self::Browser),
            "full-disk" => Some(Self::FullDisk),
            "accessibility" => Some(Self::Accessibility),
            "input-monitoring" => Some(Self::InputMonitoring),
            _ => None,
        }
    }

    pub const fn tier(self) -> PermissionTier {
        match self {
            Self::Network | Self::Background | Self::Usb | Self::Printing => {
                PermissionTier::Entitlement
            }
            Self::Files
            | Self::Camera
            | Self::Microphone
            | Self::Location
            | Self::Bluetooth
            | Self::Contacts
            | Self::Calendar
            | Self::CalendarInvitations
            | Self::CalendarWrite
            | Self::Screen
            | Self::Notifications
            | Self::Apps
            | Self::Clipboard
            | Self::Ai
            | Self::Browser => PermissionTier::Privacy,
            Self::FullDisk | Self::Accessibility | Self::InputMonitoring => {
                PermissionTier::SettingsOnly
            }
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Network => "Network Access",
            Self::Background => "Background Activity & Startup",
            Self::Usb => "USB Devices",
            Self::Printing => "Printing",
            Self::Files => "Files and Folders",
            Self::Camera => "Camera",
            Self::Microphone => "Microphone",
            Self::Location => "Location Services",
            Self::Bluetooth => "Bluetooth",
            Self::Contacts => "Contacts",
            Self::Calendar => "Calendar",
            Self::CalendarInvitations => "Calendar Invitation Changes",
            Self::CalendarWrite => "Calendar & Tasks (Add Only)",
            Self::Screen => "Screen Recording",
            Self::Notifications => "Notifications",
            Self::Apps => "App Automation & Media",
            Self::Clipboard => "Pasteboard / Clipboard",
            Self::Ai => "System AI Models",
            Self::Browser => "Browser Control",
            Self::FullDisk => "Full Disk Access",
            Self::Accessibility => "Accessibility",
            Self::InputMonitoring => "Input Monitoring",
        }
    }

    pub const fn description(self) -> &'static str {
        match self {
            Self::Network => "Make outbound network connections, resolve DNS, and listen on local ports.",
            Self::Background => "Run scheduled background tasks and launch automatically at login.",
            Self::Usb => "Communicate directly with connected USB devices.",
            Self::Printing => "Send documents to local and network printers.",
            Self::Files => "Read and write files in Documents, Downloads, Pictures, Music, Videos, and Desktop.",
            Self::Camera => "Capture photo and video from your camera.",
            Self::Microphone => "Record audio from your microphone.",
            Self::Location => "Access your current geographic location.",
            Self::Bluetooth => "Discover and communicate with nearby Bluetooth devices.",
            Self::Contacts => "Read and update your system contacts.",
            Self::Calendar => "Read and update your calendar events.",
            Self::CalendarInvitations => "Apply one confirmed invitation change to your local calendar. Does not read your calendar or send a reply.",
            Self::CalendarWrite => "Add events and tasks to your local calendar without reading existing items.",
            Self::Screen => "Capture screenshots or record the contents of your screen.",
            Self::Notifications => "Display desktop alerts and notifications.",
            Self::Apps => "Invoke tools exposed by other Apps and control media playback.",
            Self::Clipboard => "Read text and media copied to your clipboard.",
            Self::Ai => "Use the system-configured AI models subject to your AI budget.",
            Self::Browser => "Inspect tabs, navigate pages, and interact with websites in your browser.",
            Self::FullDisk => "Read and write all files in your home folder and mounted volumes.",
            Self::Accessibility => "Inspect UI elements and control desktop windows.",
            Self::InputMonitoring => "Monitor or synthesize keyboard and pointer input.",
        }
    }

    pub const fn risk(self) -> Risk {
        match self {
            Self::Network
            | Self::Background
            | Self::Usb
            | Self::Printing
            | Self::Notifications => Risk::Low,
            Self::Files
            | Self::Camera
            | Self::Microphone
            | Self::Location
            | Self::Bluetooth
            | Self::Contacts
            | Self::Calendar
            | Self::CalendarInvitations
            | Self::CalendarWrite
            | Self::Apps
            | Self::Clipboard
            | Self::Ai => Risk::Medium,
            Self::Screen
            | Self::Browser
            | Self::FullDisk
            | Self::Accessibility
            | Self::InputMonitoring => Risk::High,
        }
    }

    /// Representative canonical `Cap` used when recording a prompt/approval entry.
    pub fn representative_cap(self) -> Cap {
        match self {
            Self::Network => Cap::new(Verb::NET_DIAL, Scope::Wild),
            Self::Background => Cap::new(Verb::TIME_CRON, Scope::Wild),
            Self::Usb => Cap::new(Verb::DEVICE_USB, Scope::Wild),
            Self::Printing => Cap::new(Verb::DEVICE_PRINTER, Scope::Wild),
            Self::Files => Cap::new(Verb::FS_READ, Scope::name("user-folders")),
            Self::Camera => Cap::new(Verb::DEVICE_CAMERA, Scope::Wild),
            Self::Microphone => Cap::new(Verb::DEVICE_MICROPHONE, Scope::Wild),
            Self::Location => Cap::new(Verb::DEVICE_LOCATION, Scope::Wild),
            Self::Bluetooth => Cap::new(Verb::DEVICE_BLUETOOTH, Scope::Wild),
            Self::Contacts => Cap::new(Verb::DATA_DB_READ, Scope::name("contacts")),
            Self::Calendar => Cap::new(Verb::DATA_DB_READ, Scope::name("calendar")),
            Self::CalendarInvitations => Cap::new(Verb::DATA_CALENDAR_INVITATION, Scope::name("local")),
            Self::CalendarWrite => Cap::new(Verb::DATA_CALENDAR_WRITE, Scope::name("local")),
            Self::Screen => Cap::new(Verb::DESKTOP_CAPTURE, Scope::Wild),
            Self::Notifications => Cap::new(Verb::UI_NOTIFY, Scope::Wild),
            Self::Apps => Cap::new(Verb::IPC_INVOKE, Scope::Wild),
            Self::Clipboard => Cap::new(Verb::CLIPBOARD_READ, Scope::Wild),
            Self::Ai => Cap::new(Verb::AI_CHAT, Scope::Wild),
            Self::Browser => Cap::new(Verb::BROWSER_NAV, Scope::Wild),
            Self::FullDisk => Cap::new(Verb::FS_WRITE, Scope::Wild),
            Self::Accessibility => Cap::new(Verb::UI_ACCESSIBILITY, Scope::Wild),
            Self::InputMonitoring => Cap::new(Verb::UI_INPUT, Scope::Wild),
        }
    }

    /// Infer the coarse permission corresponding to a legacy fine-grained `Verb`/`Scope`.
    pub fn from_verb_scope(verb: Verb, scope: &Scope) -> Option<Self> {
        match verb {
            Verb::NET_DIAL | Verb::NET_LISTEN | Verb::NET_RESOLVE | Verb::NET_PROBE => {
                Some(Self::Network)
            }
            Verb::TIME_CRON | Verb::TIME_DELAY | Verb::PROC_SPAWN | Verb::PROC_OBSERVE => {
                Some(Self::Background)
            }
            Verb::DEVICE_USB => Some(Self::Usb),
            Verb::DEVICE_PRINTER => Some(Self::Printing),
            Verb::FS_READ | Verb::FS_WRITE | Verb::FS_DELETE | Verb::FS_META | Verb::FS_WATCH => {
                match scope {
                    Scope::Wild => Some(Self::FullDisk),
                    Scope::Path(path) => {
                        let text = path.as_str();
                        if USER_FOLDERS.iter().any(|folder| text.contains(folder)) {
                            Some(Self::Files)
                        } else {
                            Some(Self::Files)
                        }
                    }
                    Scope::Name(name) if name == "user-folders" => Some(Self::Files),
                    _ => Some(Self::Files),
                }
            }
            Verb::FS_EXEC => Some(Self::FullDisk),
            Verb::DEVICE_CAMERA => Some(Self::Camera),
            Verb::DEVICE_MICROPHONE => Some(Self::Microphone),
            Verb::DEVICE_AUDIO => match scope {
                Scope::Name(name) if name == "output" => None,
                _ => Some(Self::Microphone),
            },
            Verb::DEVICE_LOCATION => Some(Self::Location),
            Verb::DEVICE_BLUETOOTH => Some(Self::Bluetooth),
            Verb::DATA_DB_READ | Verb::DATA_DB_WRITE => match scope {
                Scope::Name(name) if name == "contacts" || name.starts_with("contacts/") => {
                    Some(Self::Contacts)
                }
                Scope::Name(name) if name == "calendar" || name.starts_with("calendar/") => {
                    Some(Self::Calendar)
                }
                _ => None,
            },
            Verb::DESKTOP_CAPTURE => Some(Self::Screen),
            Verb::UI_NOTIFY => Some(Self::Notifications),
            Verb::DATA_CALENDAR_INVITATION => Some(Self::CalendarInvitations),
            Verb::DATA_CALENDAR_WRITE => Some(Self::CalendarWrite),
            Verb::IPC_PUBLISH
            | Verb::IPC_SUBSCRIBE
            | Verb::IPC_INVOKE
            | Verb::DESKTOP_LAUNCH
            | Verb::DESKTOP_MEDIA_OBSERVE
            | Verb::DESKTOP_MEDIA_CONTROL => Some(Self::Apps),
            Verb::CLIPBOARD_READ => Some(Self::Clipboard),
            Verb::AI_CHAT
            | Verb::AI_CHAT_UNTRUSTED
            | Verb::AI_EMBED
            | Verb::AI_DECIDE
            | Verb::AI_IMAGE_GENERATE
            | Verb::AI_IMAGE_ANALYZE
            | Verb::AI_AUDIO_TTS
            | Verb::AI_AUDIO_STT
            | Verb::AI_VISION_ANALYZE
            | Verb::AI_VIDEO_GENERATE
            | Verb::AI_VIDEO_ANALYZE => Some(Self::Ai),
            Verb::BROWSER_TABS_READ
            | Verb::BROWSER_NAV
            | Verb::BROWSER_DOM_READ
            | Verb::BROWSER_DOM_WRITE
            | Verb::BROWSER_INPUT_SECRET
            | Verb::BROWSER_EVAL => Some(Self::Browser),
            Verb::UI_ACCESSIBILITY | Verb::DESKTOP_WINDOW | Verb::DEVICE_DISPLAY => {
                Some(Self::Accessibility)
            }
            Verb::UI_INPUT => Some(Self::InputMonitoring),
            _ => None,
        }
    }

    /// Expand this coarse permission into internal [`Cap`]s for `home`.
    pub fn expand_caps(self, home: &Path) -> Vec<Cap> {
        match self {
            Self::Network => vec![
                Cap::new(Verb::NET_DIAL, Scope::Wild),
                Cap::new(Verb::NET_LISTEN, Scope::Wild),
                Cap::new(Verb::NET_RESOLVE, Scope::Wild),
                Cap::new(Verb::NET_PROBE, Scope::Wild),
            ],
            Self::Background => vec![
                Cap::new(Verb::TIME_CRON, Scope::Wild),
                Cap::new(Verb::TIME_DELAY, Scope::Wild),
                Cap::new(Verb::PROC_SPAWN, Scope::Wild),
                Cap::new(Verb::PROC_OBSERVE, Scope::Wild),
            ],
            Self::Usb => vec![Cap::new(Verb::DEVICE_USB, Scope::Wild)],
            Self::Printing => vec![Cap::new(Verb::DEVICE_PRINTER, Scope::Wild)],
            Self::Files => {
                let mut caps = Vec::with_capacity(USER_FOLDERS.len() * 5);
                for folder in USER_FOLDERS {
                    let base = home.join(folder);
                    let glob = Scope::path(format!("{}/**", base.display()));
                    for verb in [
                        Verb::FS_READ,
                        Verb::FS_WRITE,
                        Verb::FS_DELETE,
                        Verb::FS_META,
                        Verb::FS_WATCH,
                    ] {
                        caps.push(Cap::new(verb, glob.clone()));
                    }
                }
                caps
            }
            Self::Camera => vec![Cap::new(Verb::DEVICE_CAMERA, Scope::Wild)],
            Self::Microphone => vec![
                Cap::new(Verb::DEVICE_MICROPHONE, Scope::Wild),
                Cap::new(Verb::DEVICE_AUDIO, Scope::Wild),
            ],
            Self::Location => vec![Cap::new(Verb::DEVICE_LOCATION, Scope::Wild)],
            Self::Bluetooth => vec![Cap::new(Verb::DEVICE_BLUETOOTH, Scope::Wild)],
            Self::Contacts => vec![
                Cap::new(Verb::DATA_DB_READ, Scope::name("contacts")),
                Cap::new(Verb::DATA_DB_WRITE, Scope::name("contacts")),
                Cap::new(Verb::IPC_INVOKE, Scope::name("contacts")),
            ],
            Self::Calendar => vec![
                Cap::new(Verb::DATA_DB_READ, Scope::name("calendar")),
                Cap::new(Verb::DATA_DB_WRITE, Scope::name("calendar")),
                Cap::new(Verb::DATA_CALENDAR_WRITE, Scope::name("local")),
                Cap::new(Verb::IPC_INVOKE, Scope::name("calendar")),
            ],
            Self::CalendarInvitations | Self::CalendarWrite => vec![self.representative_cap()],
            Self::Screen => vec![Cap::new(Verb::DESKTOP_CAPTURE, Scope::Wild)],
            Self::Notifications => vec![Cap::new(Verb::UI_NOTIFY, Scope::Wild)],
            Self::Apps => vec![
                Cap::new(Verb::IPC_PUBLISH, Scope::Wild),
                Cap::new(Verb::IPC_SUBSCRIBE, Scope::Wild),
                Cap::new(Verb::IPC_INVOKE, Scope::Wild),
                Cap::new(Verb::DESKTOP_LAUNCH, Scope::Wild),
                Cap::new(Verb::DESKTOP_MEDIA_OBSERVE, Scope::Wild),
                Cap::new(Verb::DESKTOP_MEDIA_CONTROL, Scope::Wild),
            ],
            Self::Clipboard => vec![Cap::new(Verb::CLIPBOARD_READ, Scope::Wild)],
            Self::Ai => vec![
                Cap::new(Verb::AI_CHAT, Scope::Wild),
                Cap::new(Verb::AI_CHAT_UNTRUSTED, Scope::Wild),
                Cap::new(Verb::AI_EMBED, Scope::Wild),
                Cap::new(Verb::AI_DECIDE, Scope::Wild),
                Cap::new(Verb::AI_IMAGE_GENERATE, Scope::Wild),
                Cap::new(Verb::AI_IMAGE_ANALYZE, Scope::Wild),
                Cap::new(Verb::AI_AUDIO_TTS, Scope::Wild),
                Cap::new(Verb::AI_AUDIO_STT, Scope::Wild),
                Cap::new(Verb::AI_VISION_ANALYZE, Scope::Wild),
                Cap::new(Verb::AI_VIDEO_GENERATE, Scope::Wild),
                Cap::new(Verb::AI_VIDEO_ANALYZE, Scope::Wild),
            ],
            Self::Browser => vec![
                Cap::new(Verb::BROWSER_TABS_READ, Scope::Wild),
                Cap::new(Verb::BROWSER_NAV, Scope::Wild),
                Cap::new(Verb::BROWSER_DOM_READ, Scope::Wild),
                Cap::new(Verb::BROWSER_DOM_WRITE, Scope::Wild),
                Cap::new(Verb::BROWSER_INPUT_SECRET, Scope::Wild),
                Cap::new(Verb::BROWSER_EVAL, Scope::Wild),
            ],
            Self::FullDisk => vec![
                Cap::new(Verb::FS_READ, Scope::Wild),
                Cap::new(Verb::FS_WRITE, Scope::Wild),
                Cap::new(Verb::FS_DELETE, Scope::Wild),
                Cap::new(Verb::FS_META, Scope::Wild),
                Cap::new(Verb::FS_WATCH, Scope::Wild),
                Cap::new(Verb::FS_EXEC, Scope::Wild),
            ],
            Self::Accessibility => vec![
                Cap::new(Verb::UI_ACCESSIBILITY, Scope::Wild),
                Cap::new(Verb::DESKTOP_WINDOW, Scope::Wild),
                Cap::new(Verb::DEVICE_DISPLAY, Scope::Wild),
            ],
            Self::InputMonitoring => vec![Cap::new(Verb::UI_INPUT, Scope::Wild)],
        }
    }
}

impl fmt::Display for AppPermission {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl Serialize for AppPermission {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for AppPermission {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(deserializer)?;
        Self::parse(&raw).ok_or_else(|| {
            serde::de::Error::custom(format!(
                "unknown App permission `{raw}`; expected one of: {}",
                ALL_APP_PERMISSIONS
                    .iter()
                    .map(|p| p.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ))
        })
    }
}

/// Capabilities always available to every App without any permission declaration
/// (macOS App Sandbox defaults: own container data, own KV/DB/logs/keychain,
/// windows/dialogs, clipboard write, audio output).
pub fn always_allowed_caps(app_id: &str, home: &Path) -> CapSet {
    let data_dir = home.join(".local/share/yuos/apps").join(app_id);
    let data_glob = Scope::path(format!("{}/**", data_dir.display()));
    let own_prefix = Scope::name(format!("{app_id}/*"));
    let own_exact = Scope::name(app_id);
    CapSet::from_caps([
        Cap::new(Verb::FS_READ, data_glob.clone()),
        Cap::new(Verb::FS_WRITE, data_glob.clone()),
        Cap::new(Verb::FS_DELETE, data_glob.clone()),
        Cap::new(Verb::FS_META, data_glob.clone()),
        Cap::new(Verb::FS_WATCH, data_glob),
        Cap::new(Verb::DATA_KV_READ, own_prefix.clone()),
        Cap::new(Verb::DATA_KV_WRITE, own_prefix.clone()),
        Cap::new(Verb::DATA_KV_DELETE, own_prefix.clone()),
        Cap::new(Verb::DATA_KV_READ, own_exact.clone()),
        Cap::new(Verb::DATA_KV_WRITE, own_exact.clone()),
        Cap::new(Verb::DATA_KV_DELETE, own_exact.clone()),
        Cap::new(Verb::DATA_DB_READ, own_prefix.clone()),
        Cap::new(Verb::DATA_DB_WRITE, own_prefix.clone()),
        Cap::new(Verb::DATA_DB_READ, own_exact.clone()),
        Cap::new(Verb::DATA_DB_WRITE, own_exact.clone()),
        Cap::new(Verb::DATA_LOG_READ, own_exact.clone()),
        Cap::new(Verb::DATA_LOG_WRITE, own_exact.clone()),
        Cap::new(Verb::SECRET_READ, own_prefix.clone()),
        Cap::new(Verb::SECRET_WRITE, own_prefix),
        Cap::new(Verb::SECRET_READ, own_exact.clone()),
        Cap::new(Verb::SECRET_WRITE, own_exact.clone()),
        Cap::new(Verb::IPC_PUBLISH, Scope::name(format!("app:{app_id}"))),
        Cap::new(Verb::UI_WINDOW, Scope::Wild),
        Cap::new(Verb::UI_PROMPT, Scope::Wild),
        Cap::new(Verb::CLIPBOARD_WRITE, Scope::Wild),
        Cap::new(Verb::DEVICE_AUDIO, Scope::name("output")),
        Cap::new(Verb::DEVICE_SENSOR, Scope::Wild),
    ])
}

/// System management verbs that are never granted to third-party Apps.
pub fn is_forbidden_for_third_party(verb: Verb) -> bool {
    verb.as_str().starts_with("sys.")
        || matches!(
            verb,
            Verb::PROC_SIGNAL
                | Verb::NET_FIREWALL
                | Verb::NET_MANAGE
                | Verb::NET_RAW
                | Verb::AI_BYPASS
                | Verb::SECRET_GRANT
                | Verb::UI_PANEL
                | Verb::AGENT_SPAWN
                | Verb::AGENT_DELEGATE
                | Verb::MEMORY_READ
                | Verb::MEMORY_WRITE
                | Verb::IPC_PUBLISH
                | Verb::IPC_SUBSCRIBE
                | Verb::WORKSPACE_OBSERVE
                | Verb::WORKSPACE_MANAGE
        )
}
