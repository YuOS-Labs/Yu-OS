//! Which protected components this machine should have, and the packages each one needs.
//!
//! Implements the expectation records in `docs/app-lifecycle-architecture.md` 4.5.1, in
//! memory only. Callers supply verified package facts and save the encoded result.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::manifest::Component;
use super::profile::{Health, Mark, classify};

const SCHEMA: u8 = 1;
const MAX_NAME: usize = 255;
/// Together with `MAX_NAME` this keeps every valid profile below `MAX_BYTES`.
const MAX_DEPENDENCIES: usize = 512;
const MAX_BYTES: usize = 2 * 1024 * 1024;

/// Lets serde name the marks. The compiler rejects this copy if it differs from `Mark`.
#[derive(Serialize, Deserialize)]
#[serde(remote = "Mark", rename_all = "snake_case")]
enum MarkName {
    Never,
    Expected,
    Retired,
    Unconfirmed,
}

/// What the mark is based on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Source {
    /// Nothing has been seen.
    Nothing,
    Dpkg,
    /// Only the system updater's rollback record names it.
    Rollback,
    /// The initialized record could not be used.
    Lost,
    Transaction,
    Administrator,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    #[serde(with = "MarkName")]
    mark: Mark,
    source: Source,
    /// Direct dependencies by the providing package they were verified for.
    packages: BTreeMap<String, BTreeSet<String>>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Pending {
    transaction: String,
    /// The record to restore if the transaction changed nothing.
    original: Record,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    current: Record,
    pending: Option<Pending>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Stored {
    schema: u8,
    core: Entry,
    base: Entry,
    desktop: Entry,
}

/// Always valid, so it can always be encoded and read back. It does not implement serde's
/// traits because those would let other modules build one without the checks in `decode`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Profile(Stored);

/// Only for a machine whose profile was never initialized. A record that exists but
/// cannot be used is `Profile::unconfirmed`.
impl Default for Profile {
    fn default() -> Self {
        Self::uniform(Mark::Never, Source::Nothing)
    }
}

impl Profile {
    /// Replaces an initialized record that is missing or unreadable.
    pub(crate) fn unconfirmed() -> Self {
        Self::uniform(Mark::Unconfirmed, Source::Lost)
    }

    fn uniform(mark: Mark, source: Source) -> Self {
        let entry = Entry {
            current: Record {
                mark,
                source,
                packages: BTreeMap::new(),
            },
            pending: None,
        };
        Self(Stored {
            schema: SCHEMA,
            core: entry.clone(),
            base: entry.clone(),
            desktop: entry,
        })
    }

    pub(crate) fn mark(&self, component: Component) -> Mark {
        self.entry(component).current.mark
    }

    /// Whether `package`, with or without an architecture suffix, is a direct dependency
    /// that the component still protects.
    pub(crate) fn requires(&self, component: Component, package: &str) -> bool {
        let name = package.split_once(':').map_or(package, |(name, _)| name);
        // Never seen and retired components hold no packages.
        self.entry(component)
            .current
            .packages
            .values()
            .any(|dependencies| dependencies.contains(name))
    }

    /// Applies a complete, verified snapshot of every package that provides `component`:
    /// its name, the last field of its dpkg status and its direct dependencies. An empty
    /// snapshot means dpkg knows none of them, so a failed read must not be passed as one.
    /// A status dpkg does not define is an error and changes nothing.
    ///
    /// `rollback` says the system updater's rollback record names the component. It only
    /// matters while nothing else is known about it.
    ///
    /// During a transaction this can only add protection. The original record stays as it
    /// was, so observe again after `finish`.
    pub(crate) fn observe(
        &mut self,
        component: Component,
        snapshot: &[(&str, &str, &[&str])],
        rollback: bool,
    ) -> Result<(), String> {
        let mut seen = BTreeSet::new();
        for (package, state, dependencies) in snapshot {
            check_provider(component, package)?;
            // With an expected mark, only an unrecognized state is unknown.
            if classify(&[*state], Mark::Expected).0 == Health::Unknown {
                return Err(format!("{package} has unknown dpkg state {state:?}"));
            }
            check_dependencies(package, dependencies.iter().copied())?;
            if !seen.insert(package) {
                return Err(format!("{package} is listed twice in one snapshot"));
            }
        }

        self.update(component, |entry| {
            let record = &mut entry.current;
            let states: Vec<&str> = snapshot.iter().map(|(_, state, _)| *state).collect();
            // Judged without a saved mark, only a package that is there is expected.
            let present = classify(&states, Mark::Never).1 == Mark::Expected;
            let (_, mark) = classify(&states, record.mark);
            if entry.pending.is_some() {
                if present {
                    record.merge(snapshot, Mark::Expected);
                }
            } else if present {
                record.mark = Mark::Expected;
                record.source = Source::Dpkg;
                record.packages.clear();
                record.merge(snapshot, Mark::Expected);
            } else if mark != record.mark {
                record.mark = mark;
                record.source = Source::Dpkg;
                record.merge(snapshot, mark);
            } else if mark == Mark::Never && rollback {
                record.mark = Mark::Unconfirmed;
                record.source = Source::Rollback;
            }
            Ok(())
        })
    }

    /// Records, before dispatch, that `transaction` is about to install `package`. Until
    /// it finishes, both the old and the new dependencies are protected.
    pub(crate) fn begin(
        &mut self,
        transaction: &str,
        package: &str,
        dependencies: &[&str],
    ) -> Result<(), String> {
        check_transaction(transaction)?;
        let component = component_of(package)?;
        check_dependencies(package, dependencies.iter().copied())?;
        self.update(component, |entry| {
            if let Some(pending) = &entry.pending {
                return Err(format!(
                    "{component:?} already has unfinished transaction {}",
                    pending.transaction
                ));
            }
            entry.pending = Some(Pending {
                transaction: transaction.into(),
                original: entry.current.clone(),
            });
            entry.current.mark = Mark::Expected;
            entry.current.source = Source::Transaction;
            entry.current.add(package, dependencies);
            Ok(())
        })
    }

    /// Ends `transaction`. `verified_unchanged` must be true only if it is proven that the
    /// transaction changed nothing. Otherwise the component stays expected, with all known
    /// dependencies, until the next observation.
    pub(crate) fn finish(
        &mut self,
        transaction: &str,
        component: Component,
        verified_unchanged: bool,
    ) -> Result<(), String> {
        check_transaction(transaction)?;
        self.update(component, |entry| match entry.pending.take() {
            Some(pending) if pending.transaction == transaction => {
                if verified_unchanged {
                    entry.current = pending.original;
                }
                Ok(())
            }
            _ => Err(format!(
                "{component:?} has no unfinished transaction {transaction}"
            )),
        })
    }

    /// Stops protecting a component that is gone. The caller has confirmed this with an
    /// administrator and read the current dpkg states of all its packages under the lock.
    pub(crate) fn retire(&mut self, component: Component, states: &[&str]) -> Result<(), String> {
        self.update(component, |entry| {
            if entry.pending.is_some() {
                return Err(format!("{component:?} has an unfinished transaction"));
            }
            // Only packages that are certainly gone leave a retired mark as it is.
            if classify(states, Mark::Retired).1 != Mark::Retired {
                return Err(format!(
                    "{component:?} is still installed, damaged or in an unknown state"
                ));
            }
            if classify(states, entry.current.mark).1 == Mark::Never {
                return Err(format!("{component:?} was never installed"));
            }
            entry.current = Record {
                mark: Mark::Retired,
                source: Source::Administrator,
                packages: BTreeMap::new(),
            };
            Ok(())
        })
    }

    pub(crate) fn encode(&self) -> Result<Vec<u8>, String> {
        let data = serde_json::to_vec(&self.0)
            .map_err(|error| format!("Cannot encode component expectations: {error}"))?;
        if data.len() > MAX_BYTES {
            return Err("Component expectations are too large".into());
        }
        Ok(data)
    }

    /// Accepts only the exact bytes `encode` writes for a valid profile.
    pub(crate) fn decode(data: &[u8]) -> Result<Self, String> {
        let fail = |reason: &str| format!("Invalid component expectations: {reason}");
        if data.len() > MAX_BYTES {
            return Err(fail("too large"));
        }
        let stored: Stored =
            serde_json::from_slice(data).map_err(|error| fail(&error.to_string()))?;
        if stored.schema != SCHEMA {
            return Err(fail("unsupported schema"));
        }
        let profile = Self(stored);
        for component in [Component::Core, Component::Base, Component::Desktop] {
            profile
                .entry(component)
                .check(component)
                .map_err(|error| fail(&error))?;
        }
        // Serde would also accept repeated set members, missing options and arrays.
        if profile.encode()? != data {
            return Err(fail("not in canonical form"));
        }
        Ok(profile)
    }

    fn entry(&self, component: Component) -> &Entry {
        match component {
            Component::Core => &self.0.core,
            Component::Base => &self.0.base,
            Component::Desktop => &self.0.desktop,
        }
    }

    /// Saves the change only if it succeeds and leaves a valid entry.
    fn update(
        &mut self,
        component: Component,
        change: impl FnOnce(&mut Entry) -> Result<(), String>,
    ) -> Result<(), String> {
        let mut entry = self.entry(component).clone();
        change(&mut entry)?;
        entry.check(component)?;
        match component {
            Component::Core => self.0.core = entry,
            Component::Base => self.0.base = entry,
            Component::Desktop => self.0.desktop = entry,
        }
        Ok(())
    }
}

impl Entry {
    fn check(&self, component: Component) -> Result<(), String> {
        self.current.check(component)?;
        let Some(pending) = &self.pending else {
            return Ok(());
        };
        check_transaction(&pending.transaction)?;
        pending.original.check(component)?;
        let keeps_original = pending.original.packages.iter().all(|(package, old)| {
            self.current
                .packages
                .get(package)
                .is_some_and(|new| new.is_superset(old))
        });
        if self.current.source != Source::Transaction || !keeps_original {
            return Err(format!(
                "{component:?} does not protect its unfinished transaction"
            ));
        }
        Ok(())
    }
}

impl Record {
    fn add(&mut self, package: &str, dependencies: &[&str]) {
        self.packages
            .entry(package.into())
            .or_default()
            .extend(dependencies.iter().map(|name| name.to_string()));
    }

    /// Adds the packages whose own state gives `mark`: `Expected` for those that are there,
    /// `Unconfirmed` for those that only left configuration behind.
    fn merge(&mut self, snapshot: &[(&str, &str, &[&str])], mark: Mark) {
        for (package, state, dependencies) in snapshot {
            if classify(&[*state], Mark::Never).1 == mark {
                self.add(package, dependencies);
            }
        }
    }

    fn check(&self, component: Component) -> Result<(), String> {
        let has_packages = match (self.mark, self.source) {
            (Mark::Never, Source::Nothing)
            | (Mark::Retired, Source::Administrator)
            | (Mark::Unconfirmed, Source::Rollback | Source::Lost) => false,
            (Mark::Expected, Source::Dpkg | Source::Transaction)
            | (Mark::Unconfirmed, Source::Dpkg) => true,
            _ => return Err(format!("{component:?} has a contradictory mark")),
        };
        if self.packages.is_empty() == has_packages {
            return Err(format!("{component:?} has contradictory package evidence"));
        }
        for (package, dependencies) in &self.packages {
            check_provider(component, package)?;
            check_dependencies(package, dependencies.iter().map(String::as_str))?;
            if dependencies.len() > MAX_DEPENDENCIES {
                return Err(format!("{package} has too many dependencies"));
            }
        }
        Ok(())
    }
}

/// Must match packaging/deb/stage-component.sh.
fn component_of(package: &str) -> Result<Component, String> {
    match package {
        "yuos-core" => Ok(Component::Core),
        "yuos-base" => Ok(Component::Base),
        "yuos-desktop" | "yuos-desktop-ubuntu" => Ok(Component::Desktop),
        _ => Err(format!("{package:?} is not a Yu OS system package")),
    }
}

fn check_provider(component: Component, package: &str) -> Result<(), String> {
    if component_of(package)? != component {
        return Err(format!("{package} does not provide {component:?}"));
    }
    Ok(())
}

fn check_dependencies<'a>(
    package: &str,
    dependencies: impl Iterator<Item = &'a str>,
) -> Result<(), String> {
    for name in dependencies {
        let valid = name.len() <= MAX_NAME
            && name.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
            && name.bytes().all(|b| {
                b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'+' | b'-' | b'.')
            });
        if !valid {
            return Err(format!("{package} has an invalid dependency name"));
        }
    }
    Ok(())
}

fn check_transaction(id: &str) -> Result<(), String> {
    let valid = id.len() == 32
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
    if !valid {
        return Err("Invalid package transaction identity".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    include!(
        "../../../../../test/unit/yuosd/package_transactions/backend/protection/expectations.rs"
    );
}
