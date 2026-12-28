//! Whether a protected component is healthy, and whether this machine should have it.
//!
//! Implements the component states under "Component expectations" in
//! `package_transactions/MODULE.md`. The result is
//! computed in memory only: saving the mark is the caller's decision.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Health {
    Ok,
    Damaged,
    /// Expected here, but no provider is installed.
    Missing,
    /// Not listed: never installed, or retired by an administrator.
    Absent,
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mark {
    /// Confirmed never installed. An unreadable record is `Unconfirmed`, not this.
    Never,
    Expected,
    Retired,
    /// Once installed with an unclear fate, or the initialized record is unusable.
    Unconfirmed,
}

/// `states` holds the last field of dpkg's `${Status}` for each package that provides
/// the component, in any order; a package dpkg does not know is left out.
/// Returns the health and the effective mark.
pub(crate) fn classify(states: &[&str], saved: Mark) -> (Health, Mark) {
    let mut damaged = false;
    let mut residual = false;
    let mut unrecognized = false;
    for state in states {
        match *state {
            "installed" => return (Health::Ok, Mark::Expected),
            "half-installed" | "unpacked" | "half-configured" | "triggers-awaited"
            | "triggers-pending" => damaged = true,
            "config-files" => residual = true,
            "not-installed" => {}
            _ => unrecognized = true,
        }
    }
    if damaged {
        return (Health::Damaged, Mark::Expected);
    }
    // An unreadable state proves neither presence nor absence, whatever was saved.
    if unrecognized {
        return (Health::Unknown, Mark::Unconfirmed);
    }
    match saved {
        Mark::Expected => (Health::Missing, Mark::Expected),
        Mark::Retired => (Health::Absent, Mark::Retired),
        Mark::Never if !residual => (Health::Absent, Mark::Never),
        Mark::Never | Mark::Unconfirmed => (Health::Unknown, Mark::Unconfirmed),
    }
}

#[cfg(test)]
mod tests {
    include!("../../../../../test/unit/yuosd/package_transactions/backend/protection/profile.rs");
}
