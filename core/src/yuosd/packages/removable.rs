//! Whether each named package can be offered for uninstalling.
//!
//! A hint for the list, never a permission: the checks at commit decide. Everything here is
//! computed from its arguments. See `docs/app-lifecycle-architecture.md` 7.5 and 9.2.

use serde_json::{Value, json};

use crate::yuosd::dpkg_inventory::{self, Package};
use crate::yuosd::package_needs::{Need, Verdict};
use crate::yuosd::package_transactions::{Roots, built_in};

const NOBODY: &[String] = &[];

/// One complete dpkg snapshot.
pub(super) struct Inventory {
    pub(super) packages: Vec<Package>,
    /// For each row, whether dpkg marks it Essential or Protected.
    pub(super) essential: Vec<bool>,
    pub(super) native: String,
}

/// The columns of `dpkg_inventory::FORMAT`, then Essential and Protected.
pub(super) fn format() -> String {
    format!(
        "{}\\t${{Essential}}\\t${{Protected}}\\n",
        dpkg_inventory::FORMAT.trim_end_matches("\\n")
    )
}

/// Reads the complete output of one successful `dpkg-query` call with `format`. `None` for
/// anything else, so a failed read never looks like an absent package.
pub(super) fn parse(text: &str, native: String) -> Option<Inventory> {
    let flag = |value: &str| match value {
        "yes" => Some(true),
        "" | "no" => Some(false),
        _ => None,
    };
    let mut rows = String::with_capacity(text.len());
    let mut essential = Vec::new();
    for line in text.split_inclusive('\n') {
        let mut fields = line.strip_suffix('\n')?.rsplitn(3, '\t');
        let protected = flag(fields.next()?)?;
        let marked = flag(fields.next()?)?;
        rows.push_str(fields.next()?);
        rows.push('\n');
        essential.push(marked || protected);
    }
    let packages = dpkg_inventory::parse(rows.as_bytes()).ok()?;
    Some(Inventory {
        packages,
        essential,
        native,
    })
}

/// One answer for each of `names`, in their order.
///
/// `inventory` is `None` if dpkg could not be read, and `roots` is `None` while the state of
/// a component is not known. `verdicts` is the closure over the rows of `inventory` from
/// `roots`. `receipts` are the packages of the Apps installed as snapshots.
pub(super) fn answers(
    names: &[&str],
    inventory: Option<&Inventory>,
    roots: Option<&Roots>,
    verdicts: &[Verdict],
    receipts: &[String],
) -> Value {
    // A closure that does not cover every row says nothing about any of them.
    let roots = roots
        .filter(|_| inventory.is_some_and(|inventory| inventory.packages.len() == verdicts.len()));
    let packages: Vec<Value> = names
        .iter()
        .map(|name| {
            let (reason, required_by) = judge(name, inventory, roots, verdicts, receipts);
            json!({
                "package": name, "removable": reason.is_empty(),
                "reason": reason, "required_by": required_by,
            })
        })
        .collect();
    json!({"packages": packages})
}

/// The reason, empty if the package can be uninstalled, and who needs it.
fn judge<'a>(
    query: &str,
    inventory: Option<&Inventory>,
    roots: Option<&Roots>,
    verdicts: &'a [Verdict],
    receipts: &[String],
) -> (&'static str, &'a [String]) {
    let (name, architecture) = match query.split_once(':') {
        Some((name, architecture)) => (name, Some(architecture)),
        None => (query, None),
    };
    // What a retired component left behind is no longer part of the system.
    let residual = roots.is_some_and(|roots| roots.residual.contains(&name));
    if built_in(name) && !residual {
        return ("component", NOBODY);
    }
    let Some(inventory) = inventory else {
        return ("unknown", NOBODY);
    };
    let mut rows = inventory.packages.iter().enumerate().filter(|(_, row)| {
        row.name == name
            && row.state.present()
            && match architecture {
                Some(architecture) => row.architecture == architecture,
                None => row.architecture == inventory.native || row.architecture == "all",
            }
    });
    let Some((index, _)) = rows.next() else {
        // An App installed as a snapshot has a receipt and no dpkg row. It runs on this machine,
        // so it never answers for another architecture.
        let here = architecture.is_none_or(|arch| arch == inventory.native || arch == "all");
        return match (
            here && receipts.iter().any(|package| package == name),
            roots,
        ) {
            (false, _) => ("absent", NOBODY),
            (true, Some(_)) => ("", NOBODY),
            (true, None) => ("unknown", NOBODY),
        };
    };
    if roots.is_none() || rows.next().is_some() {
        return ("unknown", NOBODY);
    }
    if inventory.essential[index] {
        return ("essential", NOBODY);
    }
    let verdict = &verdicts[index];
    match verdict.need {
        Need::Component => ("component", NOBODY),
        Need::Required => ("required", verdict.required_by.as_slice()),
        // The closure calls a row that is on the machine absent only if the two disagree.
        Need::Unknown | Need::Absent => ("unknown", verdict.required_by.as_slice()),
        Need::Shared | Need::Free => ("", NOBODY),
    }
}

#[cfg(test)]
mod tests {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/test/unit/yuosd/packages/removable.rs"
    ));
}
