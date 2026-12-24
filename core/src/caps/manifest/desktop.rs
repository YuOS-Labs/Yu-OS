use serde::{Deserialize, Serialize};

use super::{Manifest, ManifestError};
use crate::i18n::LocalizedText;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesktopEntry {
    pub entry: String,
    pub exec: String,
    pub name: LocalizedText,
    #[serde(default)]
    pub panel_applet: bool,
}

/// A manifest-selected GUI surface, not execution or capability authority.
#[derive(Clone, Debug)]
pub struct GuiEntry<'a> {
    pub name: Option<&'a str>,
    pub entry: &'a str,
    pub exec: &'a str,
    pub label: &'a LocalizedText,
    pub panel_applet: bool,
}

impl<'a> GuiEntry<'a> {
    pub fn cli_selector(&self) -> String {
        match self.name {
            Some(name) => format!("--gui:{name}"),
            None => self.exec.to_string(),
        }
    }
}

pub fn is_valid_gui_entry_name(name: &str) -> bool {
    name.len() <= 64 && super::is_valid_id(name)
}

impl Manifest {
    /// Resolve only authenticated manifest data. A name is never a path,
    /// executable or selector supplied by the caller.
    pub fn gui_entry(&self, name: Option<&str>) -> Result<GuiEntry<'_>, String> {
        let Some(desktop) = self.desktop.as_ref() else {
            // `desktop` is optional: `--gui` starts the App's own entry, and the
            // SDK answers for an App that has no desktop function.
            if name.is_none() && !self.operations.is_empty() {
                return Ok(GuiEntry {
                    name: None,
                    entry: self
                        .entry
                        .as_deref()
                        .unwrap_or_else(|| self.runtime.default_entry()),
                    exec: "--gui",
                    label: &self.name,
                    panel_applet: false,
                });
            }
            return Err(format!("App `{}` declares no desktop surface", self.id));
        };
        if let Some(name) = name {
            if !is_valid_gui_entry_name(name) {
                return Err("GUI entry name must match [a-z][a-z0-9_-]* and fit 64 bytes".into());
            }
            let (name, entry) = desktop
                .entries
                .get_key_value(name)
                .ok_or_else(|| format!("App `{}` has no GUI entry `{name}`", self.id))?;
            return Ok(GuiEntry {
                name: Some(name.as_str()),
                entry: &entry.entry,
                exec: &entry.exec,
                label: &entry.name,
                panel_applet: entry.panel_applet,
            });
        }
        Ok(GuiEntry {
            name: None,
            entry: desktop
                .entry
                .as_deref()
                .or(self.entry.as_deref())
                .unwrap_or_else(|| self.runtime.default_entry()),
            exec: &desktop.exec,
            label: desktop.name.as_ref().unwrap_or(&self.name),
            panel_applet: desktop.panel_applet,
        })
    }

    /// Match the public GUI CLI namespace without interpreting user argv.
    pub fn gui_entry_for_cli(&self, selector: &str) -> Result<Option<GuiEntry<'_>>, String> {
        if self
            .desktop
            .as_ref()
            .is_some_and(|desktop| selector == desktop.exec || selector == "--gui")
            || (self.desktop.is_none() && !self.operations.is_empty() && selector == "--gui")
        {
            return self.gui_entry(None).map(Some);
        }
        if let Some(name) = selector.strip_prefix("--gui:") {
            return self.gui_entry(Some(name)).map(Some);
        }
        Ok(None)
    }

    /// GUI targets to include in a package's signed entrypoint inventory,
    /// in addition to its independently selected operation and MCP entries.
    pub fn gui_entrypoints(&self) -> Result<Vec<&str>, String> {
        let Some(desktop) = &self.desktop else {
            return Ok(Vec::new());
        };
        let mut entries = vec![self.gui_entry(None)?.entry];
        for entry in desktop.entries.values() {
            if !entries.contains(&entry.entry.as_str()) {
                entries.push(&entry.entry);
            }
        }
        Ok(entries)
    }
}

pub(super) fn deserialize_present<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    T::deserialize(deserializer).map(Some)
}

pub(super) fn validate(manifest: &Manifest) -> Result<(), ManifestError> {
    let Some(desktop) = &manifest.desktop else {
        return Ok(());
    };
    if desktop.exec.len() > 1024 {
        return Err(invalid("exec", "must fit 1024 UTF-8 bytes"));
    }
    if let Some(entry) = &desktop.entry {
        validate_entry(entry).map_err(|detail| invalid("entry", &detail))?;
    }
    if desktop.entries.len() > 64 {
        return Err(invalid("entries", "at most 64 additional GUI entries are allowed"));
    }
    for (name, entry) in &desktop.entries {
        if !is_valid_gui_entry_name(name) {
            return Err(invalid(
                "entries",
                "names must match [a-z][a-z0-9_-]* and fit 64 bytes",
            ));
        }
        validate_entry(&entry.entry)
            .map_err(|detail| invalid("entries", &format!("{name}.entry: {detail}")))?;
        if entry.exec.trim().is_empty()
            || entry.exec.len() > 1024
            || entry.exec.chars().any(char::is_control)
        {
            return Err(invalid(
                "entries",
                &format!("{name}.exec must be nonempty, fit 1024 bytes and contain no controls"),
            ));
        }
        entry
            .name
            .validate()
            .map_err(|detail| invalid("entries", &format!("{name}.name: {detail}")))?;
    }
    Ok(())
}

fn validate_entry(entry: &str) -> Result<(), String> {
    let parts: Vec<_> = entry.split('/').collect();
    if entry.is_empty()
        || entry.len() > 512
        || !entry.is_ascii()
        || entry.contains('\\')
        || entry.chars().any(char::is_control)
        || parts.len() > 16
        || parts.iter().any(|part| {
            part.is_empty()
                || part.len() > 128
                || matches!(*part, "." | "..")
                || part.ends_with([' ', '.'])
        })
    {
        return Err("must be a canonical package-relative signed-tree path".into());
    }
    Ok(())
}

fn invalid(field: &'static str, detail: &str) -> ManifestError {
    ManifestError::DesktopInvalid {
        field,
        detail: detail.to_string(),
    }
}
