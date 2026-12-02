//! Fresh verification of one registration's exact package, not App discovery.

use crate::provenance::runtime::PackageRef;
use crate::provenance::trust::TrustStore;
use crate::provenance::verify::{verify_package, VerifyOptions};
use crate::provenance::{PackageKind, VerifiedPackage};

#[cfg(test)]
use crate::provenance::verify::test_profile::{Span, Step};

pub(super) fn reverify(
    retained: &VerifiedPackage,
    trust: &TrustStore,
) -> Result<VerifiedPackage, String> {
    if retained.kind() != PackageKind::App {
        return Err("selected file authority requires its retained App package".into());
    }
    if retained.source().is_system_desktop()
        || crate::yuosd::authority::is_official_app_id(retained.id())
    {
        return retained.try_clone();
    }
    #[cfg(test)]
    let _retained_before = Span::new(Step::RetainedBefore);
    retained.assert_current(trust).map_err(|error| {
        crate::provenance::quarantine_reason(PackageKind::App, retained.id(), &error)
    })?;
    #[cfg(test)]
    drop(_retained_before);
    // A pinned descriptor is not immutable. Keep the complete signature/tree
    // verification, including content, modes and unsigned additions, on every use.
    #[cfg(test)]
    let _verify_package = Span::new(Step::VerifyPackage);
    let current = if retained.source().is_system_desktop() {
        VerifiedPackage::load_system_desktop()?
    } else {
        verify_package(
            retained.dir(),
            &VerifyOptions::new(PackageKind::App).expect_id(retained.id()),
            trust,
        )
        .map_err(|error| {
            crate::provenance::quarantine_reason(PackageKind::App, retained.id(), &error)
        })?
    };
    #[cfg(test)]
    drop(_verify_package);
    #[cfg(test)]
    let _retained_binding = Span::new(Step::RetainedBinding);
    if current.identity() != retained.identity()
        || PackageRef::of(&current) != PackageRef::of(retained)
        || current.envelope_sha256() != retained.envelope_sha256()
        || current.manifest_path() != retained.manifest_path()
        || current.entrypoints() != retained.entrypoints()
        || current.resources() != retained.resources()
    {
        return Err("selected file package differs from the Root-held registration".into());
    }
    #[cfg(test)]
    drop(_retained_binding);
    #[cfg(test)]
    let _retained_after = Span::new(Step::RetainedAfter);
    retained
        .assert_current(trust)
        .map_err(|error| error.to_string())?;
    Ok(current)
}

#[cfg(test)]
mod tests {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/test/unit/yuosd/gui/selected_source.rs"
    ));
}
