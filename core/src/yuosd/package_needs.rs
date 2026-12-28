//! Which installed packages the system components cannot do without, from the dpkg snapshot alone.
use super::dpkg_inventory::{MultiArch, Package};
use std::collections::{BTreeMap, HashMap, HashSet};

/// One system component that belongs to this machine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Component {
    pub(crate) id: String,
    /// The names of the packages that provide it, on the machine or not.
    pub(crate) packages: Vec<String>,
    /// The names of direct dependencies on record, for a component that is damaged or missing.
    pub(crate) recorded: Vec<String>,
}

/// What the hard dependencies say about one row, from the strictest to the loosest.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Need {
    /// It provides a component itself.
    Component,
    /// A component cannot do without it.
    Required,
    /// A component may need it, but another package may do as well. A preview has to tell.
    Unknown,
    /// Only other packages use it.
    Shared,
    /// Nothing uses it.
    Free,
    /// No files of it are on the machine.
    Absent,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Verdict {
    pub(crate) need: Need,
    /// The other components that need it or may need it, sorted, each once.
    pub(crate) required_by: Vec<String>,
}

/// One verdict for each row, in the order of the rows. A hint for the list, never a permission.
pub(crate) fn needs(packages: &[Package], components: &[Component], native: &str) -> Vec<Verdict> {
    let mut verdicts: Vec<_> = packages
        .iter()
        .map(|p| Verdict {
            need: if p.state.present() {
                Need::Free
            } else {
                Need::Absent
            },
            required_by: Vec::new(),
        })
        .collect();
    let Graph {
        mut edges,
        groups,
        roots,
    } = graph(packages, components, native);

    // Self-satisfaction discards the entire relation, only for this requester.
    let mut used = vec![false; groups.len()];
    for (row, outgoing) in edges.iter_mut().enumerate() {
        outgoing.retain(|&group| {
            let rows = &groups[group];
            if rows.is_empty() || rows.binary_search(&row).is_ok() {
                return false;
            }
            if !used[group] {
                used[group] = true;
                for &target in rows {
                    verdicts[target].need = Need::Shared;
                }
            }
            true
        });
    }

    for (id, root) in roots {
        let mut pending = Vec::new();
        for (row, p) in packages.iter().enumerate() {
            if p.state.present() && root.names.contains(p.name.as_str()) {
                verdicts[row].need = Need::Component;
                pending.push((row, true));
            }
        }
        let mut expanded = vec![false; groups.len()];
        for group in root.recorded {
            let rows = &groups[group];
            expanded[group] = true;
            pending.extend(rows.iter().map(|&row| (row, rows.len() == 1)));
        }

        // Revisit a possible path only when a definite one improves it. A multi-provider
        // group always yields possible paths, so expand it only once per component.
        let mut reached = vec![None; packages.len()];
        while let Some((row, certain)) = pending.pop() {
            if reached[row] == Some(true) || reached[row] == Some(certain) {
                continue;
            }
            reached[row] = Some(certain);
            for &group in &edges[row] {
                let rows = &groups[group];
                if let [target] = rows.as_slice() {
                    pending.push((*target, certain));
                } else if !expanded[group] {
                    expanded[group] = true;
                    pending.extend(rows.iter().map(|&target| (target, false)));
                }
            }
        }
        for (row, path) in reached.into_iter().enumerate() {
            let Some(certain) = path else { continue };
            if root.names.contains(packages[row].name.as_str()) {
                continue;
            }
            let verdict = &mut verdicts[row];
            verdict.required_by.push(id.to_owned());
            if !matches!(verdict.need, Need::Component | Need::Required) {
                verdict.need = if certain {
                    Need::Required
                } else {
                    Need::Unknown
                };
            }
        }
    }
    verdicts
}

struct Graph<'a> {
    edges: Vec<Vec<usize>>,
    groups: Vec<Vec<usize>>,
    roots: BTreeMap<&'a str, Roots<'a>>,
}

fn graph<'a>(packages: &'a [Package], components: &'a [Component], native: &'a str) -> Graph<'a> {
    let mut providers: HashMap<&str, Vec<(usize, bool)>> = HashMap::new();
    for (row, p) in packages
        .iter()
        .enumerate()
        .filter(|(_, p)| p.state.present())
    {
        // A real name always qualifies for a versioned target. No version ordering here.
        providers.entry(&p.name).or_default().push((row, true));
        for alias in &p.provides {
            providers
                .entry(&alias.name)
                .or_default()
                .push((row, alias.version.is_some()));
        }
    }

    // Keep a single list for a repeated relation, even with thousands of consumers.
    let mut groups = Vec::new();
    let mut cache = HashMap::new();
    let mut resolve = |mut alternatives: Vec<Choice<'a>>| {
        alternatives.sort_unstable();
        alternatives.dedup();
        *cache.entry(alternatives).or_insert_with_key(|choices| {
            let mut rows = Vec::new();
            for choice in choices {
                for &(row, versioned) in providers.get(choice.name).into_iter().flatten() {
                    if (!choice.versioned || versioned) && choice.arch.matches(&packages[row]) {
                        rows.push(row);
                    }
                }
            }
            rows.sort_unstable();
            rows.dedup();
            groups.push(rows);
            groups.len() - 1
        })
    };

    let mut edges = vec![Vec::new(); packages.len()];
    for (row, p) in packages
        .iter()
        .enumerate()
        .filter(|(_, p)| p.state.present())
    {
        let preferred = if p.architecture == "all" {
            native
        } else {
            &p.architecture
        };
        for relation in p.depends.iter().chain(&p.pre_depends) {
            let choices = relation
                .alternatives
                .iter()
                .map(|t| Choice {
                    name: &t.name,
                    versioned: t.version.is_some(),
                    arch: match t.architecture.as_deref() {
                        None => Arch::Preferred(preferred),
                        Some("any") => Arch::Any,
                        Some("native") => Arch::Exact(native),
                        Some(arch) => Arch::Exact(arch),
                    },
                })
                .collect();
            edges[row].push(resolve(choices));
        }
    }

    let mut roots = BTreeMap::<&str, Roots>::new();
    for component in components {
        let root = roots.entry(&component.id).or_default();
        root.names
            .extend(component.packages.iter().map(String::as_str));
        for name in &component.recorded {
            root.recorded.insert(resolve(vec![Choice {
                name,
                arch: Arch::Any,
                versioned: false,
            }]));
        }
    }

    Graph {
        edges,
        groups,
        roots,
    }
}

#[derive(Default)]
struct Roots<'a> {
    names: HashSet<&'a str>,
    recorded: HashSet<usize>,
}

#[derive(Eq, PartialEq, Ord, PartialOrd, Hash)]
struct Choice<'a> {
    name: &'a str,
    arch: Arch<'a>,
    versioned: bool,
}

#[derive(Eq, PartialEq, Ord, PartialOrd, Hash)]
enum Arch<'a> {
    Any,
    Exact(&'a str),
    Preferred(&'a str),
}

impl Arch<'_> {
    fn matches(&self, p: &Package) -> bool {
        p.architecture == "all"
            || match self {
                Self::Any => true,
                Self::Exact(arch) => p.architecture == *arch,
                Self::Preferred(arch) => {
                    p.architecture == *arch || p.multi_arch == MultiArch::Foreign
                }
            }
    }
}

#[cfg(test)]
mod tests {
    include!("../../test/unit/yuosd/package_needs.rs");
}
