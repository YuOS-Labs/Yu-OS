//! Desktop Secret Service (`org.freedesktop.secrets` / `gnome-keyring`)
//! backend for the `yu credential` 256-bit master key.
//!
//! When running inside a desktop session with an unlocked keyring (auto-unlocked
//! at sign-in by `pam_gnome_keyring.so`), new and migrated credentials are
//! encrypted with a random 32-byte master key stored in the user's login
//! keyring instead of being derived from `/etc/machine-id`.

use super::{CredentialError, CredentialResult};

pub(super) const KEY_SOURCE_SECRET_SERVICE: &str = "secret-service";

#[cfg(target_os = "linux")]
const SERVICE_NAME: &str = "org.freedesktop.secrets";
#[cfg(target_os = "linux")]
const SERVICE_PATH: &str = "/org/freedesktop/secrets";
#[cfg(target_os = "linux")]
const SERVICE_IFACE: &str = "org.freedesktop.Secret.Service";
#[cfg(target_os = "linux")]
const COLLECTION_IFACE: &str = "org.freedesktop.Secret.Collection";
#[cfg(target_os = "linux")]
const SESSION_IFACE: &str = "org.freedesktop.Secret.Session";
#[cfg(target_os = "linux")]
const ITEM_LABEL: &str = "Yu OS Credential Master Key";
#[cfg(target_os = "linux")]
const ATTR_APP: &str = "yuos-credential";
#[cfg(target_os = "linux")]
const ATTR_KEY: &str = "master-key";

#[derive(Clone, Copy, Debug)]
pub(super) struct KeyringStatus {
    pub(super) available: bool,
    pub(super) unlocked: bool,
    pub(super) has_master_key: bool,
}

#[cfg(target_os = "linux")]
fn enabled() -> bool {
    if std::env::var_os("YUOS_MACHINE_ID_PATH").is_some()
        || std::env::var_os("YUOS_CREDENTIAL_ROOT_KEY_PATH").is_some()
    {
        return false;
    }
    !matches!(
        std::env::var("YUOS_CREDENTIAL_KEYRING").ok().as_deref(),
        Some("off" | "0" | "false" | "disabled")
    )
}

#[cfg(target_os = "linux")]
fn same_real_and_effective_uid() -> bool {
    unsafe { libc::getuid() == libc::geteuid() }
}

#[cfg(target_os = "linux")]
fn connect_session_bus() -> Option<zbus::blocking::Connection> {
    if !enabled() {
        return None;
    }
    if let Ok(addr) = std::env::var("DBUS_SESSION_BUS_ADDRESS") {
        let trimmed = addr.trim();
        if !trimmed.is_empty() {
            if let Ok(conn) = zbus::blocking::connection::Builder::address(trimmed)
                .and_then(|b| b.build())
            {
                return Some(conn);
            }
        }
    }
    let euid = unsafe { libc::geteuid() };
    if euid != 0 {
        let sock = format!("/run/user/{euid}/bus");
        if std::path::Path::new(&sock).exists() {
            let addr = format!("unix:path={sock}");
            if let Ok(conn) = zbus::blocking::connection::Builder::address(addr.as_str())
                .and_then(|b| b.build())
            {
                return Some(conn);
            }
        }
    }
    None
}

#[cfg(target_os = "linux")]
fn item_attributes() -> std::collections::HashMap<&'static str, &'static str> {
    let mut attrs = std::collections::HashMap::with_capacity(2);
    attrs.insert("application", ATTR_APP);
    attrs.insert("key", ATTR_KEY);
    attrs
}

#[cfg(target_os = "linux")]
fn open_plain_session(
    conn: &zbus::blocking::Connection,
) -> Option<(zbus::blocking::Proxy<'_>, zbus::zvariant::OwnedObjectPath)> {
    let service = zbus::blocking::Proxy::new(conn, SERVICE_NAME, SERVICE_PATH, SERVICE_IFACE).ok()?;
    let (_output, session): (zbus::zvariant::OwnedValue, zbus::zvariant::OwnedObjectPath) = service
        .call("OpenSession", &("plain", zbus::zvariant::Value::from("")))
        .ok()?;
    Some((service, session))
}

#[cfg(target_os = "linux")]
fn close_session(conn: &zbus::blocking::Connection, session: &zbus::zvariant::OwnedObjectPath) {
    if let Ok(proxy) =
        zbus::blocking::Proxy::new(conn, SERVICE_NAME, session.as_str(), SESSION_IFACE)
    {
        let _: Result<(), _> = proxy.call("Close", &());
    }
}

#[cfg(target_os = "linux")]
fn resolve_collection(
    service: &zbus::blocking::Proxy<'_>,
) -> Option<zbus::zvariant::OwnedObjectPath> {
    for alias in ["default", "login"] {
        if let Ok(path) = service.call::<_, _, zbus::zvariant::OwnedObjectPath>("ReadAlias", &(alias,)) {
            if path.as_str() != "/" {
                return Some(path);
            }
        }
    }
    None
}

#[cfg(target_os = "linux")]
fn collection_locked(
    conn: &zbus::blocking::Connection,
    collection: &zbus::zvariant::OwnedObjectPath,
) -> Option<bool> {
    let proxy =
        zbus::blocking::Proxy::new(conn, SERVICE_NAME, collection.as_str(), COLLECTION_IFACE).ok()?;
    proxy.get_property::<bool>("Locked").ok()
}

#[cfg(target_os = "linux")]
fn decode_hex_key(raw: &[u8]) -> CredentialResult<[u8; 32]> {
    let text = std::str::from_utf8(raw).map_err(|_| {
        CredentialError::corrupt(
            "secret_service.decode",
            "keyring master key is not valid UTF-8",
        )
    })?;
    let bytes = hex::decode(text.trim()).map_err(|_| {
        CredentialError::corrupt(
            "secret_service.decode",
            "keyring master key is not valid hex",
        )
    })?;
    bytes.try_into().map_err(|bytes: Vec<u8>| {
        CredentialError::corrupt(
            "secret_service.decode",
            format!(
                "keyring master key has invalid length {} (expected 32)",
                bytes.len()
            ),
        )
    })
}

#[cfg(target_os = "linux")]
type SecretTuple = (zbus::zvariant::OwnedObjectPath, Vec<u8>, Vec<u8>, String);

#[cfg(target_os = "linux")]
fn read_existing_key(
    service: &zbus::blocking::Proxy<'_>,
    session: &zbus::zvariant::OwnedObjectPath,
) -> CredentialResult<Option<[u8; 32]>> {
    let attrs = item_attributes();
    let (unlocked, locked): (
        Vec<zbus::zvariant::OwnedObjectPath>,
        Vec<zbus::zvariant::OwnedObjectPath>,
    ) = service
        .call("SearchItems", &(attrs,))
        .map_err(|error| {
            CredentialError::unavailable(
                "secret_service.search",
                format!("failed to search desktop keyring: {error}"),
            )
        })?;

    if let Some(item) = unlocked.first() {
        let items: Vec<zbus::zvariant::ObjectPath<'_>> = vec![item.as_ref()];
        let secrets: std::collections::HashMap<zbus::zvariant::OwnedObjectPath, SecretTuple> =
            service
                .call("GetSecrets", &(items, session.as_ref()))
                .map_err(|error| {
                    CredentialError::unavailable(
                        "secret_service.get",
                        format!("failed to read master key from desktop keyring: {error}"),
                    )
                })?;
        let Some((_, _, value, _)) = secrets.get(item) else {
            return Err(CredentialError::unavailable(
                "secret_service.get",
                "desktop keyring returned no secret payload",
            ));
        };
        return Ok(Some(decode_hex_key(value)?));
    }

    if !locked.is_empty() {
        return Err(CredentialError::unavailable(
            "secret_service.locked",
            "desktop keyring is locked; sign in or unlock your keyring to access credentials",
        ));
    }

    Ok(None)
}

#[cfg(target_os = "linux")]
pub(super) fn load_master_key() -> CredentialResult<Option<[u8; 32]>> {
    if !enabled() {
        return Ok(None);
    }
    if same_real_and_effective_uid() {
        if let Ok(Some(cached)) = super::keyring::read_secret_service_key() {
            return Ok(Some(cached));
        }
    }
    let Some(conn) = connect_session_bus() else {
        return Ok(None);
    };
    let Some((service, session)) = open_plain_session(&conn) else {
        return Ok(None);
    };
    let result = read_existing_key(&service, &session);
    close_session(&conn, &session);
    if let Ok(Some(key)) = result {
        if same_real_and_effective_uid() {
            let _ = super::keyring::cache_secret_service_key(&key);
        }
    }
    result
}

#[cfg(target_os = "linux")]
pub(super) fn load_or_create_master_key() -> CredentialResult<Option<[u8; 32]>> {
    if !enabled() {
        return Ok(None);
    }
    if same_real_and_effective_uid() {
        if let Ok(Some(cached)) = super::keyring::read_secret_service_key() {
            return Ok(Some(cached));
        }
    }
    let Some(conn) = connect_session_bus() else {
        return Ok(None);
    };
    let Some((service, session)) = open_plain_session(&conn) else {
        return Ok(None);
    };

    let result = (|| -> CredentialResult<Option<[u8; 32]>> {
        if let Some(existing) = read_existing_key(&service, &session)? {
            return Ok(Some(existing));
        }
        let Some(collection_path) = resolve_collection(&service) else {
            return Ok(None);
        };
        if collection_locked(&conn, &collection_path) != Some(false) {
            return Ok(None);
        }

        let mut key = [0u8; 32];
        super::master_key::os_random_bytes(&mut key).map_err(|error| {
            CredentialError::io(
                "secret_service.random",
                "OS CSPRNG failed while creating keyring master key",
                error,
            )
        })?;
        let hex_key = hex::encode(key);

        let collection = zbus::blocking::Proxy::new(
            &conn,
            SERVICE_NAME,
            collection_path.as_str(),
            COLLECTION_IFACE,
        )
        .map_err(|error| {
            CredentialError::unavailable(
                "secret_service.collection",
                format!("failed to open keyring collection: {error}"),
            )
        })?;

        let attrs = item_attributes();
        let mut props: std::collections::HashMap<&str, zbus::zvariant::Value<'_>> =
            std::collections::HashMap::with_capacity(2);
        props.insert(
            "org.freedesktop.Secret.Item.Label",
            zbus::zvariant::Value::from(ITEM_LABEL),
        );
        props.insert(
            "org.freedesktop.Secret.Item.Attributes",
            zbus::zvariant::Value::from(attrs),
        );
        let secret = (
            session.as_ref(),
            Vec::<u8>::new(),
            hex_key.into_bytes(),
            "text/plain",
        );

        let (_item, _prompt): (
            zbus::zvariant::OwnedObjectPath,
            zbus::zvariant::OwnedObjectPath,
        ) = collection
            .call("CreateItem", &(props, secret, true))
            .map_err(|error| {
                CredentialError::unavailable(
                    "secret_service.create",
                    format!("failed to store master key in desktop keyring: {error}"),
                )
            })?;

        Ok(Some(key))
    })();

    close_session(&conn, &session);
    if let Ok(Some(key)) = result {
        if same_real_and_effective_uid() {
            let _ = super::keyring::cache_secret_service_key(&key);
        }
    }
    result
}

#[cfg(target_os = "linux")]
pub(super) fn probe_status() -> KeyringStatus {
    let Some(conn) = connect_session_bus() else {
        return KeyringStatus {
            available: false,
            unlocked: false,
            has_master_key: false,
        };
    };
    let Some((service, session)) = open_plain_session(&conn) else {
        return KeyringStatus {
            available: false,
            unlocked: false,
            has_master_key: false,
        };
    };
    let unlocked = resolve_collection(&service)
        .and_then(|col| collection_locked(&conn, &col))
        .map(|locked| !locked)
        .unwrap_or(false);
    let attrs = item_attributes();
    let has_master_key = service
        .call::<_, _, (Vec<zbus::zvariant::OwnedObjectPath>, Vec<zbus::zvariant::OwnedObjectPath>)>(
            "SearchItems",
            &(attrs,),
        )
        .map(|(u, l)| !u.is_empty() || !l.is_empty())
        .unwrap_or(false);
    close_session(&conn, &session);
    KeyringStatus {
        available: true,
        unlocked,
        has_master_key,
    }
}

#[cfg(not(target_os = "linux"))]
pub(super) fn load_master_key() -> CredentialResult<Option<[u8; 32]>> {
    Ok(None)
}

#[cfg(not(target_os = "linux"))]
pub(super) fn load_or_create_master_key() -> CredentialResult<Option<[u8; 32]>> {
    Ok(None)
}

#[cfg(not(target_os = "linux"))]
pub(super) fn probe_status() -> KeyringStatus {
    KeyringStatus {
        available: false,
        unlocked: false,
        has_master_key: false,
    }
}
