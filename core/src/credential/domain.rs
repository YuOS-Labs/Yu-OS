use super::*;

/// Validated credential namespace. Values are safe to use as one path segment
/// and as one capability-scope component.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct NamespaceId(String);

impl NamespaceId {
    pub(super) fn parse(value: &str) -> CredentialResult<Self> {
        validate_component("namespace", value)?;
        Ok(Self(value.to_string()))
    }

    pub(super) fn as_str(&self) -> &str {
        &self.0
    }
}

/// Validated namespace/name pair used across policy, storage, and OAuth.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct CredentialId {
    namespace: NamespaceId,
    name: String,
}

impl CredentialId {
    pub(super) fn parse(namespace: &str, name: &str) -> CredentialResult<Self> {
        let namespace = NamespaceId::parse(namespace)?;
        validate_component("credential name", name)?;
        Ok(Self {
            namespace,
            name: name.to_string(),
        })
    }

    pub(super) fn namespace(&self) -> &str {
        self.namespace.as_str()
    }

    pub(super) fn name(&self) -> &str {
        &self.name
    }
}

fn validate_component(kind: &str, value: &str) -> CredentialResult<()> {
    if value.is_empty()
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
    {
        return Err(CredentialError::invalid(
            "credential.validate",
            format!("{kind} must be alphanumeric (hyphens/underscores allowed)"),
        ));
    }
    Ok(())
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(super) struct LoginMetadata {
    pub(super) kind: Option<String>,
    pub(super) origin: Option<String>,
    pub(super) username: Option<String>,
    pub(super) title: Option<String>,
    pub(super) agent_access: Option<String>,
}

pub(super) fn normalize_origin(raw: &str) -> CredentialResult<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(CredentialError::invalid(
            "credential.origin",
            "origin must not be empty",
        ));
    }
    let with_scheme = if trimmed.contains("://") {
        trimmed.to_string()
    } else {
        format!("https://{trimmed}")
    };
    let parsed = url::Url::parse(&with_scheme).map_err(|_| {
        CredentialError::invalid(
            "credential.origin",
            format!("invalid origin URL: {trimmed}"),
        )
    })?;
    let scheme = parsed.scheme();
    if scheme != "http" && scheme != "https" {
        return Err(CredentialError::invalid(
            "credential.origin",
            "origin must use http or https",
        ));
    }
    let host = parsed.host_str().ok_or_else(|| {
        CredentialError::invalid("credential.origin", "origin must include a host")
    })?;
    let host = host.to_ascii_lowercase();
    let default_port = if scheme == "https" { 443 } else { 80 };
    match parsed.port() {
        Some(port) if port != default_port => Ok(format!("{scheme}://{host}:{port}")),
        _ => Ok(format!("{scheme}://{host}")),
    }
}

pub(super) fn validate_agent_access(value: &str) -> CredentialResult<String> {
    match value {
        "deny" | "ask" | "allow" => Ok(value.to_string()),
        _ => Err(CredentialError::invalid(
            "credential.agent_access",
            "agent_access must be one of: deny, ask, allow",
        )),
    }
}

pub(super) struct StoreRequest<'a> {
    pub(super) id: &'a CredentialId,
    pub(super) value: &'a str,
    pub(super) min_tier: u8,
    pub(super) ttl: Option<u64>,
    pub(super) refresh_cmd: Option<String>,
    pub(super) login: LoginMetadata,
}

pub(super) struct StoreResult {
    pub(super) stored_at: String,
    pub(super) expires_at: Option<String>,
    pub(super) key_source: Option<String>,
}

pub(super) struct CredentialMetadata {
    pub(super) name: String,
    pub(super) namespace: String,
    pub(super) min_tier: u8,
    pub(super) stored_at: String,
    pub(super) stored_by: Option<String>,
    pub(super) expires_at: Option<String>,
    pub(super) refresh_cmd: Option<String>,
    pub(super) expired: bool,
    pub(super) key_source: Option<String>,
    pub(super) kind: Option<String>,
    pub(super) origin: Option<String>,
    pub(super) username: Option<String>,
    pub(super) title: Option<String>,
    pub(super) agent_access: Option<String>,
}

pub(super) struct NamespaceSummary {
    pub(super) namespace: String,
    pub(super) count: usize,
}

pub(super) struct LoadedCredential {
    pub(super) name: String,
    pub(super) namespace: String,
    pub(super) min_tier: u8,
    pub(super) value: String,
    pub(super) refreshed: Option<bool>,
    pub(super) expires_at: Option<String>,
}

pub(super) struct LoadedBundle {
    pub(super) credentials: std::collections::BTreeMap<String, String>,
    pub(super) errors: std::collections::BTreeMap<String, String>,
}

/// Secret-store boundary consumed by OAuth. Implementations own persistence,
/// encryption, locking, and key material; OAuth sees only typed operations.
pub(super) trait CredentialStore {
    fn contains(&self, id: &CredentialId) -> CredentialResult<bool>;
    /// Load a value after the caller has handled capability authorization.
    ///
    /// `enforce_tier` controls record-tier enforcement only; it is not a
    /// substitute for `secret.read`. Broker-only callers may disable the tier
    /// check only after their process boundary has authorized the operation.
    fn load(&self, id: &CredentialId, enforce_tier: bool) -> CredentialResult<String>;
    fn minimum_tier(&self, id: &CredentialId) -> CredentialResult<Option<u8>>;
    fn store(&self, request: StoreRequest<'_>) -> CredentialResult<StoreResult>;
}

// ===========================================================================
// Credential and bundle data structures
// ===========================================================================

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct StoredCredential {
    pub(super) name: String,
    /// Namespace this credential belongs to.
    pub(super) namespace: String,
    /// Base64-encoded encrypted value (AES-256-GCM ciphertext + tag, or legacy
    /// XOR-obfuscated bytes).
    pub(super) value_b64: String,
    /// Base64-encoded 12-byte nonce.  `None` indicates a legacy XOR credential.
    #[serde(default)]
    pub(super) nonce_b64: Option<String>,
    /// Minimum tier required to load this credential (0 = ROOT only, 1 = OPERATE+, etc.)
    pub(super) min_tier: u8,
    pub(super) stored_at: String,
    pub(super) stored_by: Option<String>,
    /// ISO 8601 expiry timestamp.  `None` means the credential never expires.
    #[serde(default)]
    pub(super) expires_at: Option<String>,
    /// Command to execute when credential expires (auto-refresh).
    /// The command should output a new value to stdout.
    #[serde(default)]
    pub(super) refresh_cmd: Option<String>,
    /// Key backend used to encrypt `value_b64` (`"secret-service"` for PAM-unlocked
    /// desktop keyring; `None` for legacy machine-id / root-key records).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) key_source: Option<String>,
    /// Optional record kind (e.g. `"login"` for website/app passwords).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) kind: Option<String>,
    /// Normalized website/service origin (e.g. `"https://github.com"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) origin: Option<String>,
    /// Login username or email.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) username: Option<String>,
    /// Human-readable title for the entry.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) title: Option<String>,
    /// Agent access policy for login entries: `"deny"`, `"ask"`, or `"allow"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) agent_access: Option<String>,
}

// Manual Debug: never include the encrypted blob or nonce so accidental
// `tracing::debug!(?cred)` / `dbg!(&cred)` calls cannot regress into leaking
// ciphertext or correlatable metadata into logs. The encrypted value would
// only be useful if the operator also leaked the root key, but defense in
// depth is cheap and the audit explicitly called this out.
impl std::fmt::Debug for StoredCredential {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StoredCredential")
            .field("name", &self.name)
            .field("namespace", &self.namespace)
            .field("value_b64", &"***")
            .field("nonce_b64", &self.nonce_b64.as_ref().map(|_| "***"))
            .field("min_tier", &self.min_tier)
            .field("stored_at", &self.stored_at)
            .field("stored_by", &self.stored_by)
            .field("expires_at", &self.expires_at)
            .field("refresh_cmd", &self.refresh_cmd)
            .finish()
    }
}

impl std::fmt::Display for StoredCredential {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "credential({}/{})", self.namespace, self.name)
    }
}

/// A bundle manifest — a named group of credential keys.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct BundleManifest {
    pub(super) name: String,
    pub(super) namespace: String,
    pub(super) keys: Vec<String>,
    pub(super) created_at: String,
}
