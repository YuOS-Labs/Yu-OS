//! Where the "can it be uninstalled" hint starts from, taken from one observation.
//!
//! The same facts the checks at commit use: which components belong to this machine, what a
//! damaged or missing one still keeps, and the built-in packages. It reads only. Nothing is
//! saved or repaired and no lock is taken, and the result permits nothing.

use super::expectations::component_of;
use super::manifest::Component;
use super::profile::Health;
use super::reconcile::Snapshot;
use super::{BUILT_IN, current, name};
use crate::yuosd::package_needs;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Roots {
    /// The components of this machine by their ID, then every other built-in package under
    /// its own name.
    pub(crate) components: Vec<package_needs::Component>,
    /// Providing packages that are only the configuration a retired component left behind.
    pub(crate) residual: Vec<&'static str>,
}

/// Whether the checks at commit keep `package`, with or without an architecture suffix.
pub(crate) fn built_in(package: &str) -> bool {
    BUILT_IN.contains(&name(package))
}

/// `None` while the state of a component is not known, or cannot be read.
pub(crate) async fn removal_roots() -> Option<Roots> {
    roots(&current().await.ok()?)
}

fn roots(snapshot: &Snapshot) -> Option<Roots> {
    let mut components = Vec::new();
    for (id, component) in [
        ("core", Component::Core),
        ("base", Component::Base),
        ("desktop", Component::Desktop),
    ] {
        // The rule of `Snapshot::check_removals`: only these two keep what is on record.
        let recorded = match snapshot.health(component) {
            Health::Unknown => return None,
            Health::Absent => continue,
            Health::Ok => Vec::new(),
            Health::Damaged | Health::Missing => snapshot.profile.recorded(component),
        };
        components.push(package_needs::Component {
            id: id.into(),
            packages: providers()
                .filter(|package| component_of(package) == Ok(component))
                .map(String::from)
                .collect(),
            recorded,
        });
    }
    let others = BUILT_IN
        .iter()
        .filter(|package| component_of(package).is_err());
    components.extend(others.map(|package| package_needs::Component {
        id: (*package).into(),
        packages: vec![(*package).into()],
        recorded: Vec::new(),
    }));
    Some(Roots {
        components,
        residual: providers()
            .filter(|package| snapshot.retired_residual(package, None))
            .collect(),
    })
}

fn providers() -> impl Iterator<Item = &'static str> {
    BUILT_IN
        .iter()
        .copied()
        .filter(|package| component_of(package).is_ok())
}

#[cfg(test)]
mod tests {
    include!("../../../../../test/unit/yuosd/package_transactions/backend/protection/roots.rs");
}
