//! Reads the protected component packages out of one complete dpkg inventory.
//!
//! The input is the standard output of a successful `dpkg-query --show` with the eight
//! columns that `package_transactions/impact.rs` requests. Nothing here runs a command,
//! reads a file or decides what may be removed: the dependency names are only the ones
//! the packages declare, whichever alternative or virtual provider satisfies them.

use std::collections::BTreeSet;

use super::expectations::Profile;
use super::manifest::Component;

const MAX_BYTES: usize = 16 * 1024 * 1024;
const MAX_ROWS: usize = 8192;

/// One row of the inventory that names a package providing a protected component.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Provider {
    /// Without an architecture suffix.
    pub(crate) package: String,
    /// Empty when dpkg has none for a package that is not installed.
    pub(crate) architecture: String,
    /// dpkg's `db:Status-Status`, one of the states `profile::classify` knows.
    pub(crate) status: String,
    /// Every package name `depends` and `pre_depends` mention, once each, sorted.
    pub(crate) dependencies: Vec<String>,
    /// The fields as dpkg printed them, for a later resolver.
    pub(crate) depends: String,
    pub(crate) pre_depends: String,
}

/// Must match packaging/deb/stage-component.sh.
fn component_of(package: &str) -> Option<Component> {
    match package {
        "yuos-core" => Some(Component::Core),
        "yuos-base" => Some(Component::Base),
        "yuos-desktop" | "yuos-desktop-ubuntu" => Some(Component::Desktop),
        _ => None,
    }
}

/// Returns the component packages in the order dpkg listed them. An empty list means the
/// snapshot is complete and names none of them. Anything that is not a complete, well
/// formed snapshot is an error, so a failed read never looks like an absent package.
pub(crate) fn parse_inventory(data: &[u8]) -> Result<Vec<Provider>, String> {
    let fail = |reason: &str| format!("Invalid dpkg inventory: {reason}");
    if data.is_empty() {
        return Err(fail("it is empty"));
    }
    if data.len() > MAX_BYTES {
        return Err(fail("it is too large"));
    }
    let text = std::str::from_utf8(data).map_err(|_| fail("it is not UTF-8"))?;
    // This also covers NUL and CR.
    if text
        .chars()
        .any(|c| c.is_control() && c != '\t' && c != '\n')
    {
        return Err(fail("it contains a control character"));
    }
    let Some(rows) = text.strip_suffix('\n') else {
        return Err(fail("its last row is incomplete"));
    };

    let mut providers: Vec<Provider> = Vec::new();
    for (index, row) in rows.split('\n').enumerate() {
        if index >= MAX_ROWS {
            return Err(fail("it has too many rows"));
        }
        let fail = |reason: &str| fail(&format!("row {} {reason}", index + 1));
        let columns: Vec<&str> = row.split('\t').collect();
        let &[
            id,
            version,
            architecture,
            status,
            depends,
            pre_depends,
            _provides,
            multi_arch,
        ] = columns.as_slice()
        else {
            return Err(fail(if row.is_empty() {
                "is blank"
            } else {
                "does not have eight columns"
            }));
        };

        let (package, suffix) = match id.split_once(':') {
            Some((package, suffix)) => (package, Some(suffix)),
            None => (id, None),
        };
        // dpkg's own rule, which is wider than Debian policy.
        let named = package.starts_with(|c: char| c.is_ascii_alphanumeric())
            && package
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.' | b'_'));
        if !named {
            return Err(fail("has an invalid package name"));
        }
        if !architecture.is_empty() && !is_architecture(architecture) {
            return Err(fail("has an invalid architecture"));
        }
        // An empty suffix is not a qualifier, even where dpkg has no architecture.
        if suffix.is_some_and(|suffix| suffix.is_empty() || suffix != architecture) {
            return Err(fail("has an architecture suffix that does not match"));
        }
        if !matches!(
            status,
            "installed"
                | "half-installed"
                | "unpacked"
                | "half-configured"
                | "triggers-awaited"
                | "triggers-pending"
                | "config-files"
                | "not-installed"
        ) {
            return Err(fail("has an unknown dpkg state"));
        }
        if !matches!(multi_arch, "" | "no" | "same" | "foreign" | "allowed") {
            return Err(fail("has an unknown Multi-Arch value"));
        }

        if component_of(package).is_none() {
            continue;
        }
        // dpkg forgets these only for a package that is not installed.
        if status != "not-installed" && (version.is_empty() || architecture.is_empty()) {
            return Err(fail("lacks a version or an architecture"));
        }
        // The same name for two architectures is also a duplicate.
        if providers.iter().any(|provider| provider.package == package) {
            return Err(fail("repeats a component package"));
        }
        let mut names = BTreeSet::new();
        for field in [depends, pre_depends] {
            if !relation_names(field, &mut names) {
                return Err(fail("has a dependency field that cannot be parsed"));
            }
        }
        providers.push(Provider {
            package: package.into(),
            architecture: architecture.into(),
            status: status.into(),
            dependencies: names.into_iter().map(str::to_string).collect(),
            depends: depends.into(),
            pre_depends: pre_depends.into(),
        });
    }

    check_observable(&providers).map_err(|error| fail(&error))?;
    Ok(providers)
}

/// Reads the direct dependencies one archive declares, before it is installed. `None` means
/// the archive is not one of the component packages.
///
/// The caller must have verified the archive and bound `package` (without an architecture
/// suffix), `version` and `architecture` to it. `metadata` must be the unmodified output of
/// `dpkg-deb --show` for that same archive, with the eight columns that
/// `package_transactions/impact.rs` requests. This only checks that the two agree.
///
/// The status column is a constant in that format, so a result is no evidence that the
/// package is installed on this machine. It is not a source of trust or a permission either.
/// Errors never repeat the values passed in.
pub(crate) fn candidate_dependencies(
    package: &str,
    version: &str,
    architecture: &str,
    metadata: &[u8],
) -> Result<Option<Vec<String>>, String> {
    // The row parser follows dpkg's wider rules and bounds no length, so both sides could agree
    // on an identity that `app_store::apt::identity` rejects. Its limits are repeated here: 255
    // bytes for the name, and the same for the architecture behind a `fixture:` prefix.
    if package.len() > 255
        || !is_package_name(package)
        || !is_version(version)
        || architecture.len() > 255 - "fixture:".len()
        || !is_architecture(architecture)
    {
        return Err("Invalid candidate archive identity".into());
    }
    let invalid = || "Invalid candidate archive metadata".to_string();
    let providers = parse_inventory(metadata).map_err(|_| invalid())?;
    // Rows that are not components leave no provider, so count the rows themselves.
    let row = std::str::from_utf8(metadata)
        .ok()
        .and_then(|text| text.strip_suffix('\n'))
        .filter(|row| !row.contains('\n'))
        .ok_or_else(invalid)?;
    if !row
        .split('\t')
        .take(4)
        .eq([package, version, architecture, "installed"])
    {
        return Err("Candidate archive metadata does not match its identity".into());
    }
    Ok(providers
        .into_iter()
        .next()
        .map(|provider| provider.dependencies))
}

/// Whether the expectation record would accept exactly these facts, so that a snapshot
/// parsed here cannot fail later for its names, states or number of dependencies.
fn check_observable(providers: &[Provider]) -> Result<(), String> {
    let mut profile = Profile::default();
    for component in [Component::Core, Component::Base, Component::Desktop] {
        let dependencies: Vec<(&Provider, Vec<&str>)> = providers
            .iter()
            .filter(|provider| component_of(&provider.package) == Some(component))
            .map(|provider| {
                let names = provider.dependencies.iter().map(String::as_str).collect();
                (provider, names)
            })
            .collect();
        let snapshot: Vec<(&str, &str, &[&str])> = dependencies
            .iter()
            .map(|(provider, names)| {
                (
                    provider.package.as_str(),
                    provider.status.as_str(),
                    names.as_slice(),
                )
            })
            .collect();
        profile.observe(component, &snapshot, false)?;
    }
    Ok(())
}

fn is_architecture(value: &str) -> bool {
    value.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
        && value
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// The names `expectations::check_dependencies` accepts, which excludes an architecture suffix.
fn is_package_name(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
        && name.bytes().all(|b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'+' | b'-' | b'.')
        })
}

/// Adds the package name of every alternative in a binary package relationship field, as
/// dpkg prints it: `name[:arch] [(op version)]`, joined by `|` and then by `,`. Returns
/// false for anything else. Neither separator can occur inside a valid alternative.
fn relation_names<'a>(field: &'a str, names: &mut BTreeSet<&'a str>) -> bool {
    if field.is_empty() {
        return true;
    }
    for alternative in field.split([',', '|']) {
        let Some(name) = alternative_name(alternative) else {
            return false;
        };
        names.insert(name);
    }
    true
}

/// The form in deb-version(7), `[epoch:]upstream[-revision]`: a numeric epoch, an upstream
/// version that starts with a digit, and no part that is announced but empty. The first
/// colon ends the epoch and the last hyphen starts the revision.
fn is_version(version: &str) -> bool {
    let part = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'+' | b'~');
    let (epoch, rest) = match version.split_once(':') {
        Some((epoch, rest)) => (Some(epoch), rest),
        None => (None, version),
    };
    let (upstream, revision) = match rest.rsplit_once('-') {
        Some((upstream, revision)) => (upstream, Some(revision)),
        None => (rest, None),
    };
    // dpkg keeps the epoch in a C int.
    epoch.is_none_or(|epoch| {
        epoch.bytes().all(|b| b.is_ascii_digit()) && epoch.parse::<i32>().is_ok()
    }) && upstream.starts_with(|c: char| c.is_ascii_digit())
        && upstream
            .bytes()
            .all(|b| part(b) || b == b'-' || (b == b':' && epoch.is_some()))
        && revision.is_none_or(|revision| !revision.is_empty() && revision.bytes().all(part))
}

fn alternative_name(alternative: &str) -> Option<&str> {
    let alternative = alternative.trim_matches(' ');
    let target = match alternative.split_once('(') {
        Some((target, constraint)) => {
            let constraint = constraint.strip_suffix(')')?.trim_matches(' ');
            let version = ["<<", "<=", ">=", ">>", "="]
                .iter()
                .find_map(|operator| constraint.strip_prefix(operator))?
                .trim_start_matches(' ');
            if !is_version(version) {
                return None;
            }
            target.trim_end_matches(' ')
        }
        None => alternative,
    };
    let name = match target.split_once(':') {
        Some((name, qualifier)) if is_architecture(qualifier) => name,
        Some(_) => return None,
        None => target,
    };
    is_package_name(name).then_some(name)
}

#[cfg(test)]
mod tests {
    include!("../../../../../test/unit/yuosd/package_transactions/backend/protection/inventory.rs");
}

#[cfg(test)]
mod candidate_tests {
    include!("../../../../../test/unit/yuosd/package_transactions/backend/protection/candidate.rs");
}
