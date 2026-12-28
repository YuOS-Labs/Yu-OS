//! Compiles the package helpers as an external consumer. Nothing is called.

use std::collections::HashMap;
use std::path::PathBuf;

#[test]
fn package_helper_signatures() {
    let _: fn(&[PathBuf]) -> HashMap<PathBuf, String> = yuos_sdk::packages::owners;
    let _: fn(&[String]) -> HashMap<String, yuos_sdk::packages::Removable> =
        yuos_sdk::packages::removable;
    let _: fn(&[String]) -> Result<(), String> = yuos_sdk::packages::remove;
}
