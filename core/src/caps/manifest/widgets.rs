use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::{is_valid_id, ManifestError};
use crate::i18n::LocalizedText;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Widget {
    pub label: LocalizedText,
    pub sizes: Vec<WidgetSize>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum WidgetSize {
    Small,
    Medium,
    Large,
}

pub(super) fn validate(widgets: &BTreeMap<String, Widget>) -> Result<(), ManifestError> {
    let invalid = |widget: &str, detail| ManifestError::WidgetInvalid {
        widget: widget.into(),
        detail,
    };
    if widgets.len() > 16 {
        return Err(invalid("widgets", "at most 16 declarations are allowed"));
    }
    for (id, widget) in widgets {
        if id.len() > 64 || !is_valid_id(id) {
            return Err(invalid(
                id,
                "ID must match [a-z][a-z0-9_-]* and fit 64 bytes",
            ));
        }
        if !widget.label.has_english()
            || widget.label.iter().count() > 32
            || widget.label.iter().any(|(_, text)| {
                text.len() > 240 || text.trim().is_empty() || text.chars().any(char::is_control)
            })
        {
            return Err(invalid(
                id,
                "label requires English and at most 32 nonblank translations of up to 240 bytes without controls",
            ));
        }
        if widget.sizes.is_empty()
            || widget.sizes.len() > 3
            || widget.sizes.iter().collect::<BTreeSet<_>>().len() != widget.sizes.len()
        {
            return Err(invalid(id, "sizes must contain 1 to 3 distinct sizes"));
        }
    }
    Ok(())
}
