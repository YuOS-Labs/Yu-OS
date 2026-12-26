//! Brings the saved component expectations up to date with one dpkg inventory.
//!
//! Everything is computed on a copy, in memory. Nothing here reads a file, runs a command,
//! saves the result or decides what may be removed. Any evidence that cannot be read or
//! does not agree is an error for the whole result, so the caller treats the protection
//! state as unknown instead of taking a failure for an absent component.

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
    core: Health,
    base: Health,
    desktop: Health,
    /// The dpkg state of every providing package this observation saw, by component, in
    /// the order `Core`, `Base`, `Desktop`. Kept from the same verified inventory so that
    /// `retire` never reads again or guesses the states back from a `Health`.
    states: [Vec<String>; 3],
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
    /// unfinished and for a component that was never installed. Every other record is
    /// returned as it was observed. Saving the result is the caller's decision.
    ///
    /// The error is fixed: it repeats neither the states nor the saved record.
    pub(super) fn retire(mut self, component: Component) -> Result<Profile, String> {
        let index = match component {
            Component::Core => 0,
            Component::Base => 1,
            Component::Desktop => 2,
        };
        let states: Vec<&str> = self.states[index].iter().map(String::as_str).collect();
        self.profile.retire(component, &states).map_err(|_| {
            String::from("Cannot retire a system component: it is not a finished removal")
        })?;
        Ok(self.profile)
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

    let mut profile = saved.clone();
    let mut observe = |component: Component| -> Result<(Health, Vec<String>), String> {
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
        Ok((health, states.into_iter().map(String::from).collect()))
    };
    let (core, core_states) = observe(Component::Core)?;
    let (base, base_states) = observe(Component::Base)?;
    let (desktop, desktop_states) = observe(Component::Desktop)?;
    Ok(Snapshot {
        profile,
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
