//! Which protected components this machine should have, and the packages each one needs.
//!
//! Implements the expectation records under "Component expectations" in
//! `package_transactions/MODULE.md`, in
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
const COMPONENTS: [Component; 3] = [Component::Core, Component::Base, Component::Desktop];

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
    /// The record to restore if the transaction changed nothing. Its dependencies stay
    /// protected until then, also where `current` leaves them out.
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
        let entry = self.entry(component);
        // Never seen and retired components hold no packages.
        std::iter::once(&entry.current)
            .chain(entry.pending.as_ref().map(|pending| &pending.original))
            .flat_map(|record| record.packages.values())
            .any(|dependencies| dependencies.contains(name))
    }

    /// Every direct dependency `requires` answers for, sorted, each once.
    pub(super) fn recorded(&self, component: Component) -> Vec<String> {
        let entry = self.entry(component);
        let names: BTreeSet<&String> = std::iter::once(&entry.current)
            .chain(entry.pending.as_ref().map(|pending| &pending.original))
            .flat_map(|record| record.packages.values().flatten())
            .collect();
        names.into_iter().cloned().collect()
    }

    /// Applies a complete, verified snapshot of every package that provides `component`:
    /// its name, the last field of its dpkg status and its direct dependencies. An empty
    /// snapshot means dpkg knows none of them, so a failed read must not be passed as one.
    /// A status dpkg does not define is an error and changes nothing.
    ///
    /// `rollback` says the system updater's rollback record names the component. It only
    /// matters while nothing else is known about it.
    ///
    /// While the component is damaged, a damaged provider keeps the dependencies verified
    /// for it before and gains the ones it lists now, until a healthy snapshot replaces
    /// them or the component is retired.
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
            let (health, mark) = classify(&states, record.mark);
            if entry.pending.is_some() {
                if present {
                    record.merge(snapshot, Mark::Expected);
                }
            } else if present {
                // Dependencies saved under any other mark came from leftover configuration,
                // which was never verified for a provider that was there.
                let keep = health == Health::Damaged && record.mark == Mark::Expected;
                record.mark = Mark::Expected;
                record.source = Source::Dpkg;
                // A damaged provider may list only some of its dependencies, so what was
                // verified for it before stays until a healthy observation replaces it.
                // A provider that is gone or left only configuration keeps nothing.
                record.packages.retain(|package, _| {
                    keep && snapshot.iter().any(|(name, state, _)| {
                        name == package && classify(&[*state], Mark::Never).1 == Mark::Expected
                    })
                });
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
            entry.open(transaction);
            entry.current.add(package, dependencies);
            Ok(())
        })
    }

    /// Ends `transaction`. `verified_unchanged` must be true only if it is proven that the
    /// transaction changed nothing. Otherwise the component stays expected, with all
    /// verified dependencies, until the next observation.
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

    /// Records, before dispatch, that one request is about to install every listed
    /// package: its normalized name and its direct dependencies, both verified by the
    /// caller. Packages that provide the same component share one original record. Until
    /// `finish_batch`, the old and all the new dependencies are protected. Either every
    /// component is recorded or nothing changes.
    pub(crate) fn begin_batch(
        &mut self,
        transaction: &str,
        providers: &[(&str, &[&str])],
    ) -> Result<(), String> {
        check_transaction(transaction)?;
        if providers.is_empty() {
            return Err("A package transaction batch names no package".into());
        }
        let mut seen = BTreeSet::new();
        for (package, dependencies) in providers {
            component_of(package)?;
            check_dependencies(package, dependencies.iter().copied())?;
            if !seen.insert(*package) {
                return Err(format!("{package} is listed twice in one batch"));
            }
        }
        if !self.pending_for(transaction).is_empty() {
            return Err(format!("Transaction {transaction} is already unfinished"));
        }

        let mut next = self.clone();
        for (package, dependencies) in providers {
            let component = component_of(package)?;
            let entry = next.entry_mut(component);
            match &entry.pending {
                // No entry held this transaction before, so an earlier package of this
                // batch opened it and the original record is already kept.
                Some(pending) if pending.transaction == transaction => {}
                Some(pending) => {
                    return Err(format!(
                        "{component:?} already has unfinished transaction {}",
                        pending.transaction
                    ));
                }
                None => entry.open(transaction),
            }
            entry.current.add(package, dependencies);
        }
        next.check()?;
        *self = next;
        Ok(())
    }

    /// Ends `transaction` in every component it is unfinished in, and in no other.
    /// `verified_unchanged` must be true only if it is proven that the whole batch changed
    /// nothing. Otherwise those components stay expected, with all verified dependencies,
    /// until the next observation.
    pub(crate) fn finish_batch(
        &mut self,
        transaction: &str,
        verified_unchanged: bool,
    ) -> Result<(), String> {
        check_transaction(transaction)?;
        let components = self.pending_for(transaction);
        if components.is_empty() {
            return Err(format!(
                "No component has unfinished transaction {transaction}"
            ));
        }
        let mut next = self.clone();
        for component in components {
            let entry = next.entry_mut(component);
            match entry.pending.take() {
                Some(pending) if verified_unchanged => entry.current = pending.original,
                _ => {}
            }
        }
        next.check()?;
        *self = next;
        Ok(())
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

    /// Replaces the whole entry of `component` with the one in `other`. Both profiles are
    /// valid and entries are checked one by one, so the result is valid too.
    pub(super) fn replace_entry(&mut self, component: Component, other: &Self) {
        *self.entry_mut(component) = other.entry(component).clone();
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
        profile.check().map_err(|error| fail(&error))?;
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

    fn entry_mut(&mut self, component: Component) -> &mut Entry {
        match component {
            Component::Core => &mut self.0.core,
            Component::Base => &mut self.0.base,
            Component::Desktop => &mut self.0.desktop,
        }
    }

    fn check(&self) -> Result<(), String> {
        COMPONENTS
            .into_iter()
            .try_for_each(|component| self.entry(component).check(component))
    }

    /// The components in which `transaction` is unfinished.
    pub(super) fn pending_for(&self, transaction: &str) -> Vec<Component> {
        COMPONENTS
            .into_iter()
            .filter(|component| {
                self.entry(*component)
                    .pending
                    .as_ref()
                    .is_some_and(|pending| pending.transaction == transaction)
            })
            .collect()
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
        *self.entry_mut(component) = entry;
        Ok(())
    }
}

impl Entry {
    /// Keeps the original record and starts the one for `transaction`, to which the caller
    /// adds the packages. Dependencies read from leftover configuration were never
    /// verified, so they stay only in the original: `finish` must not turn them into
    /// evidence for an expected component.
    fn open(&mut self, transaction: &str) {
        let original = self.current.clone();
        if original.mark == Mark::Unconfirmed {
            self.current.packages.clear();
        }
        self.current.mark = Mark::Expected;
        self.current.source = Source::Transaction;
        self.pending = Some(Pending {
            transaction: transaction.into(),
            original,
        });
    }

    fn check(&self, component: Component) -> Result<(), String> {
        self.current.check(component)?;
        let Some(pending) = &self.pending else {
            return Ok(());
        };
        check_transaction(&pending.transaction)?;
        pending.original.check(component)?;
        // Unconfirmed dependencies are protected through the original record alone. A
        // record saved before that rule also lists them in `current` and stays valid.
        let keeps_original = pending.original.mark == Mark::Unconfirmed
            || pending.original.packages.iter().all(|(package, old)| {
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
pub(super) fn component_of(package: &str) -> Result<Component, String> {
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

pub(super) fn check_transaction(id: &str) -> Result<(), String> {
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
