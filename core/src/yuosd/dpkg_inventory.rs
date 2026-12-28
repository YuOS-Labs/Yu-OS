//! Parse one complete dpkg-query snapshot without filtering package states.

use std::collections::HashSet;

/// The arguments of the one `dpkg-query` call whose output `parse` reads. These are the same
/// eight columns that `package_transactions/impact.rs` requests, byte for byte.
pub(crate) const FORMAT: &str = "--showformat=${binary:Package}\\t${Version}\\t${Architecture}\\t${db:Status-Status}\\t${Depends}\\t${Pre-Depends}\\t${Provides}\\t${Multi-Arch}\\n";
pub(crate) const MAX_BYTES: usize = 16 * 1024 * 1024;
pub(crate) const MAX_ROWS: usize = 8192;
/// Total dependency alternatives and Provides names in one inventory.
pub(crate) const MAX_TARGETS: usize = 262_144;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum State {
    Installed,
    HalfInstalled,
    Unpacked,
    HalfConfigured,
    TriggersAwaited,
    TriggersPending,
    ConfigFiles,
    NotInstalled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MultiArch {
    No,
    Same,
    Foreign,
    Allowed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Comparison {
    Earlier,
    EarlierEqual,
    Equal,
    LaterEqual,
    Later,
}

/// One alternative of a relation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Target {
    pub(crate) name: String,
    /// What follows the colon in `name:any`.
    pub(crate) architecture: Option<String>,
    pub(crate) version: Option<(Comparison, String)>,
}

/// Any one of its alternatives satisfies it. Never empty.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Relation {
    pub(crate) alternatives: Vec<Target>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Provided {
    pub(crate) name: String,
    pub(crate) version: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Package {
    /// Without an architecture suffix.
    pub(crate) name: String,
    /// Empty only in the states `ConfigFiles` and `NotInstalled`.
    pub(crate) version: String,
    /// Empty only in the state `NotInstalled`.
    pub(crate) architecture: String,
    pub(crate) state: State,
    pub(crate) depends: Vec<Relation>,
    pub(crate) pre_depends: Vec<Relation>,
    pub(crate) provides: Vec<Provided>,
    pub(crate) multi_arch: MultiArch,
}

impl State {
    /// Whether files of the package can be on the disk, so that it must still be protected.
    pub(crate) fn present(self) -> bool {
        !matches!(self, Self::ConfigFiles | Self::NotInstalled)
    }
}

/// Reads the complete output of a successful call, in its order. Anything that is not a
/// complete, well formed inventory is an error, so a failed read never looks like an
/// absent package. An error names the row and the rule, never the content.
pub(crate) fn parse(data: &[u8]) -> Result<Vec<Package>, String> {
    if data.is_empty() {
        return Err("Empty dpkg inventory".into());
    }
    if data.len() > MAX_BYTES {
        return Err(format!("Dpkg inventory exceeds {MAX_BYTES} bytes"));
    }

    let mut packages = Vec::new();
    let mut seen = HashSet::new();
    let mut targets = 0;
    for (index, bytes) in data.split_inclusive(|&b| b == b'\n').enumerate() {
        let number = index + 1;
        if number > MAX_ROWS {
            return Err(format!(
                "Dpkg inventory row {number} exceeds the limit of {MAX_ROWS} rows"
            ));
        }
        // Count Depends, Pre-Depends and Provides before allocating any of this
        // row's targets. The byte limit alone allows millions of short names.
        for field in bytes.split(|&b| b == b'\t').skip(4).take(3) {
            if !field.is_empty() {
                targets += 1 + field.iter().filter(|&&b| matches!(b, b',' | b'|')).count();
            }
        }
        if targets > MAX_TARGETS {
            return Err(format!(
                "Dpkg inventory row {number} exceeds the limit of {MAX_TARGETS} targets"
            ));
        }
        let package = parse_row(bytes, &mut seen)
            .map_err(|rule| format!("Invalid dpkg inventory row {number}: {rule}"))?;
        packages.push(package);
    }
    Ok(packages)
}

fn parse_row<'a>(
    bytes: &'a [u8],
    seen: &mut HashSet<(&'a str, &'a str)>,
) -> Result<Package, &'static str> {
    let row = std::str::from_utf8(bytes)
        .map_err(|_| "invalid UTF-8")?
        .strip_suffix('\n')
        .ok_or("missing final newline")?;
    if row.is_empty() {
        return Err("blank row");
    }
    if row.chars().any(|c| c.is_control() && c != '\t') {
        return Err("unexpected control character");
    }
    let columns: Vec<_> = row.split('\t').take(9).collect();
    let &[
        id,
        version,
        architecture,
        status,
        depends,
        pre_depends,
        provides,
        multi_arch,
    ] = columns.as_slice()
    else {
        return Err("expected eight columns");
    };
    let (name, suffix) = identity(id)?;
    if suffix.is_some_and(|s| s != architecture) {
        return Err("architecture suffix does not match");
    }
    let state = match status {
        "installed" => State::Installed,
        "half-installed" => State::HalfInstalled,
        "unpacked" => State::Unpacked,
        "half-configured" => State::HalfConfigured,
        "triggers-awaited" => State::TriggersAwaited,
        "triggers-pending" => State::TriggersPending,
        "config-files" => State::ConfigFiles,
        "not-installed" => State::NotInstalled,
        _ => return Err("unknown dpkg state"),
    };
    if version.is_empty() && state.present() {
        return Err("missing version");
    }
    if architecture.is_empty() {
        if state != State::NotInstalled {
            return Err("missing architecture");
        }
    } else if !is_architecture(architecture) {
        return Err("invalid architecture");
    }
    let multi_arch = match multi_arch {
        "" | "no" => MultiArch::No,
        "same" => MultiArch::Same,
        "foreign" => MultiArch::Foreign,
        "allowed" => MultiArch::Allowed,
        _ => return Err("unknown Multi-Arch value"),
    };
    if !seen.insert((name, architecture)) {
        return Err("duplicate package name and architecture");
    }
    Ok(Package {
        name: name.into(),
        version: version.into(),
        architecture: architecture.into(),
        state,
        depends: relations(depends).ok_or("invalid Depends relation")?,
        pre_depends: relations(pre_depends).ok_or("invalid Pre-Depends relation")?,
        provides: provided_names(provides).ok_or("invalid Provides relation")?,
        multi_arch,
    })
}

fn identity(id: &str) -> Result<(&str, Option<&str>), &'static str> {
    let (name, architecture) = match id.split_once(':') {
        Some((name, arch)) if is_architecture(arch) => (name, Some(arch)),
        Some(_) => return Err("invalid architecture qualifier"),
        None => (id, None),
    };
    // dpkg accepts a wider alphabet than Debian policy for package names.
    if !name.starts_with(|c: char| c.is_ascii_alphanumeric())
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.' | b'_'))
    {
        return Err("invalid package name");
    }
    Ok((name, architecture))
}

fn parse_list<T>(
    field: &str,
    separator: char,
    parse_item: impl Fn(&str) -> Option<T>,
) -> Option<Vec<T>> {
    let items = field.split(separator);
    let mut values = Vec::with_capacity(items.clone().count());
    for item in items {
        values.push(parse_item(item)?);
    }
    Some(values)
}

fn relations(field: &str) -> Option<Vec<Relation>> {
    if field.is_empty() {
        return Some(Vec::new());
    }
    parse_list(field, ',', |item| {
        let alternatives = parse_list(item, '|', parse_target)?;
        Some(Relation { alternatives })
    })
}

fn provided_names(field: &str) -> Option<Vec<Provided>> {
    if field.is_empty() {
        return Some(Vec::new());
    }
    parse_list(field, ',', |item| {
        // Parse a single target, so a pipe cannot introduce another provider.
        let target = parse_target(item)?;
        let version = match target.version {
            Some((Comparison::Equal, version)) => Some(version),
            Some(_) => return None,
            None => None,
        };
        Some(Provided {
            name: target.name,
            version,
        })
    })
}

fn parse_target(item: &str) -> Option<Target> {
    let item = item.trim_matches(' ');
    let (id, version) = match item.split_once('(') {
        Some((id, constraint)) => {
            let constraint = constraint.strip_suffix(')')?.trim_matches(' ');
            let (comparison, version) = [
                ("<<", Comparison::Earlier),
                ("<=", Comparison::EarlierEqual),
                ("=", Comparison::Equal),
                (">=", Comparison::LaterEqual),
                (">>", Comparison::Later),
            ]
            .into_iter()
            .find_map(|(op, comparison)| {
                constraint
                    .strip_prefix(op)
                    .map(|rest| (comparison, rest.trim_start_matches(' ')))
            })?;
            if !is_version(version) {
                return None;
            }
            (id.trim_end_matches(' '), Some((comparison, version.into())))
        }
        None => (item, None),
    };
    let (name, architecture) = identity(id).ok()?;
    Some(Target {
        name: name.into(),
        architecture: architecture.map(Into::into),
        version,
    })
}

// Keep these checks aligned with package_transactions/backend/protection/inventory.rs.
fn is_architecture(value: &str) -> bool {
    value.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
        && value
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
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

#[cfg(test)]
mod tests {
    include!("../../test/unit/yuosd/dpkg_inventory.rs");
}
