//! Brings the saved component expectations up to date with one dpkg inventory.
//!
//! Everything is computed on a copy, in memory. Nothing here reads a file, runs a command
//! or saves the result. Any evidence that cannot be read or does not agree is an error for
//! the whole result, so the caller treats the protection state as unknown instead of
//! taking a failure for an absent component.
//!
//! `Snapshot::check_removals` adds one rule to the built-in root check, from
//! "Component expectations" in `package_transactions/MODULE.md`: a component that is missing or
//! damaged keeps its known direct dependencies, and an unknown component pauses every
//! removal. It solves nothing and is not the complete plan check.
//!
//! `Snapshot::retired_residual` answers one narrower question from the same observation:
//! whether a providing package is only the configuration left behind by a component that
//! was retired. The answer is evidence for a later decision about purging that
//! configuration. It permits nothing, and no purge reads it yet.

use super::expectations::Profile;
use super::inventory::{Provider, parse_inventory};
use super::manifest::Component;
use super::profile::{Health, Mark, classify};
use super::profile_store::Origin;

/// The expectations after the observation, and how each component is doing now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Snapshot {
    /// A changed copy of the saved profile. Saving it is the caller's decision.
    pub(crate) profile: Profile,
    /// The profile exactly as it was loaded, only if a valid record was on disk. `retire`
    /// keeps the other components from it.
    stored: Option<Profile>,
    core: Health,
    base: Health,
    desktop: Health,
    /// The dpkg state of every providing package this observation saw, by component, in
    /// the order `Core`, `Base`, `Desktop`. Kept from the same verified inventory so that
    /// `retire` never reads again or guesses the states back from a `Health`.
    states: [Vec<Seen>; 3],
}

/// What one inventory row said about a providing package. Only these three fields are
/// kept: the dependency fields stay in the inventory.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Seen {
    /// Without an architecture suffix.
    package: String,
    /// Empty only where dpkg has none for a package that is not installed.
    architecture: String,
    status: String,
}

fn index(component: Component) -> usize {
    match component {
        Component::Core => 0,
        Component::Base => 1,
        Component::Desktop => 2,
    }
}

impl Snapshot {
    pub(crate) fn health(&self, component: Component) -> Health {
        match component {
            Component::Core => self.core,
            Component::Base => self.base,
            Component::Desktop => self.desktop,
        }
    }

    /// The profile with `component` retired, judged by the provider states of this same
    /// observation. Refused while a provider is there or damaged, while a transaction is
    /// unfinished and for a component that was never installed. Saving the result is the
    /// caller's decision.
    ///
    /// If a valid record was loaded, the other components are returned exactly as they
    /// were stored there, not as they were observed: their sources, dependencies and
    /// unfinished transactions with the original records stay. Without one there is
    /// nothing to keep, so the complete observation is returned.
    ///
    /// The error is fixed: it repeats neither the states nor the saved record.
    pub(super) fn retire(mut self, component: Component) -> Result<Profile, String> {
        let states: Vec<&str> = self.states[index(component)]
            .iter()
            .map(|seen| seen.status.as_str())
            .collect();
        self.profile.retire(component, &states).map_err(|_| {
            String::from("Cannot retire a system component: it is not a finished removal")
        })?;
        Ok(match self.stored {
            Some(mut stored) => {
                stored.replace_entry(component, &self.profile);
                stored
            }
            None => self.profile,
        })
    }

    /// Whether `package` is only the configuration left by a retired component, as this
    /// observation saw it. This is evidence for a later decision about purging it: it
    /// permits nothing and is not the complete plan check.
    ///
    /// `package` is the bare name of a providing package, compared byte for byte: a name
    /// with an architecture suffix never matches. `Some` architecture must equal the one
    /// in the row. `None` accepts the row's own, which is safe only because the inventory
    /// refuses the same provider name twice.
    ///
    /// True only when that row is in `config-files`, the component's effective mark is
    /// `Retired` and its health is `Absent`. The health is judged over every provider of
    /// the component, so one desktop provider that is back or damaged makes this false
    /// for both, and neither stands in for the other. A row that is missing or
    /// `not-installed`, a component that was never seen, is missing, is unknown or has an
    /// unfinished install are all false.
    pub(crate) fn retired_residual(&self, package: &str, architecture: Option<&str>) -> bool {
        let Some((_, component)) = known(package) else {
            return false;
        };
        self.health(component) == Health::Absent
            && self.profile.mark(component) == Mark::Retired
            && self.states[index(component)].iter().any(|seen| {
                seen.package == package
                    && seen.status == "config-files"
                    && architecture.is_none_or(|wanted| wanted == seen.architecture)
            })
    }

    /// Checks every package a complete plan would really remove, named or not. The caller
    /// has validated the names. This only adds to the built-in root check: it does not
    /// solve the plan, and the leftovers of a retired component are not judged here.
    ///
    /// A plan that removes nothing passes. Otherwise any component in an unknown state
    /// refuses the plan with a fixed error that repeats no package, state or input. A
    /// missing or damaged component refuses a plan that removes one of its known direct
    /// dependencies, even one asked for by name, and names the first of them in byte
    /// order without its architecture. A healthy, retired or never installed component
    /// adds nothing: those are left to the root check and the resolver.
    pub(crate) fn check_removals(&self, removed: &[&str]) -> Result<(), String> {
        if removed.is_empty() {
            return Ok(());
        }
        let components = [Component::Core, Component::Base, Component::Desktop];
        if components
            .iter()
            .any(|component| self.health(*component) == Health::Unknown)
        {
            return Err(String::from(
                "PROTECTION_UNKNOWN: the state of a Yu OS system component is not known, so nothing can be removed",
            ));
        }
        let blocked = removed
            .iter()
            .filter(|package| {
                components.iter().any(|component| {
                    matches!(self.health(*component), Health::Missing | Health::Damaged)
                        && self.profile.requires(*component, package)
                })
            })
            // The same split as `Profile::requires`, so the error never repeats `:arch`.
            .map(|package| package.split_once(':').map_or(*package, |(name, _)| name))
            .min();
        match blocked {
            None => Ok(()),
            Some(package) => Err(format!(
                "PROTECTED_DEPENDENCY: {package} is needed by a Yu OS system component that is missing or damaged"
            )),
        }
    }
}

/// `saved` and `origin` come from one `Store::load`, and `data` is the standard output of
/// a successful `dpkg-query --show` with the eight columns `parse_inventory` reads.
///
/// `history` reads the updater's rollback record. It is called once, and only for a
/// profile that was never saved. `manifest` verifies the ownership and the content of the
/// component manifest one providing package ships. It is called once for every provider
/// that is there, damaged or not, and never for one that is gone. Only the internal
/// caller binds the two readers: neither may be fed anything a client supplied.
///
/// The errors name only a Yu OS system package or a component, never the evidence.
pub(crate) fn reconcile(
    saved: &Profile,
    origin: Origin,
    data: &[u8],
    history: impl FnOnce() -> Result<Vec<Component>, String>,
    mut manifest: impl FnMut(&str) -> Result<Option<Component>, String>,
) -> Result<Snapshot, String> {
    let fail = |reason: &str| format!("Cannot reconcile system components: {reason}");

    // A record that exists, or once existed, already says more than the rollback hint.
    let rolled_back = match origin {
        Origin::New => {
            history().map_err(|_| fail("the updater rollback record could not be read"))?
        }
        Origin::Ready | Origin::Interrupted | Origin::Damaged => Vec::new(),
    };
    let providers = parse_inventory(data)?;

    for provider in &providers {
        let Some((package, component)) = known(&provider.package) else {
            return Err(fail("the inventory names an unknown provider"));
        };
        // Judged without a saved mark, only a package that is there is expected.
        if classify(&[provider.status.as_str()], Mark::Never).1 != Mark::Expected {
            continue;
        }
        match manifest(package) {
            Ok(Some(found)) if found == component => {}
            Ok(Some(_)) => {
                return Err(fail(&format!(
                    "the manifest of {package} names another component"
                )));
            }
            Ok(None) => return Err(fail(&format!("{package} has no component manifest"))),
            Err(_) => {
                return Err(fail(&format!(
                    "the manifest of {package} could not be verified"
                )));
            }
        }
    }

    let stored = match origin {
        Origin::Ready | Origin::Interrupted => Some(saved.clone()),
        Origin::New | Origin::Damaged => None,
    };
    let mut profile = saved.clone();
    let mut observe = |component: Component| -> Result<(Health, Vec<Seen>), String> {
        let own: Vec<(&Provider, Vec<&str>)> = providers
            .iter()
            .filter(|provider| {
                known(&provider.package).is_some_and(|(_, provided)| provided == component)
            })
            .map(|provider| {
                let names = provider.dependencies.iter().map(String::as_str).collect();
                (provider, names)
            })
            .collect();
        let snapshot: Vec<(&str, &str, &[&str])> = own
            .iter()
            .map(|(provider, names)| {
                (
                    provider.package.as_str(),
                    provider.status.as_str(),
                    names.as_slice(),
                )
            })
            .collect();
        profile
            .observe(component, &snapshot, rolled_back.contains(&component))
            .map_err(|_| fail(&format!("{component:?} cannot record what was observed")))?;
        let states: Vec<&str> = snapshot.iter().map(|(_, state, _)| *state).collect();
        let health = classify(&states, profile.mark(component)).0;
        let seen = own
            .iter()
            .map(|(provider, _)| Seen {
                package: provider.package.clone(),
                architecture: provider.architecture.clone(),
                status: provider.status.clone(),
            })
            .collect();
        Ok((health, seen))
    };
    let (core, core_states) = observe(Component::Core)?;
    let (base, base_states) = observe(Component::Base)?;
    let (desktop, desktop_states) = observe(Component::Desktop)?;
    Ok(Snapshot {
        profile,
        stored,
        core,
        base,
        desktop,
        states: [core_states, base_states, desktop_states],
    })
}

/// The name as a constant, so an error never repeats the inventory. Must match
/// packaging/deb/stage-component.sh.
fn known(package: &str) -> Option<(&'static str, Component)> {
    match package {
        "yuos-core" => Some(("yuos-core", Component::Core)),
        "yuos-base" => Some(("yuos-base", Component::Base)),
        "yuos-desktop" => Some(("yuos-desktop", Component::Desktop)),
        "yuos-desktop-ubuntu" => Some(("yuos-desktop-ubuntu", Component::Desktop)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    include!("../../../../../test/unit/yuosd/package_transactions/backend/protection/reconcile.rs");
}

#[cfg(test)]
mod residual_tests {
    include!("../../../../../test/unit/yuosd/package_transactions/backend/protection/residual.rs");
}

#[cfg(test)]
mod removal_tests {
    include!("../../../../../test/unit/yuosd/package_transactions/backend/protection/missing.rs");
}
