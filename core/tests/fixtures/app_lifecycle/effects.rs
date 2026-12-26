use super::{Call, Effect, Fault, Outcome, Part, Service, State};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Change {
    Repair,
    Download,
    Stage,
    Overlay,
}

impl Change {
    fn label(self) -> &'static str {
        match self {
            Self::Repair => "repair",
            Self::Download => "download",
            Self::Stage => "stage",
            Self::Overlay => "overlay",
        }
    }

    fn effect(self) -> (Part, Effect) {
        match self {
            Self::Repair => (Part::Dpkg, Effect::Dispatch),
            Self::Download => (Part::Apt, Effect::Dispatch),
            Self::Stage => (Part::Apt, Effect::Write),
            Self::Overlay => (Part::Snapshot, Effect::Write),
        }
    }
}

pub struct EffectsMark {
    state: State,
    prefix: Vec<Call>,
}

impl Service {
    pub fn change(&mut self, kind: Change, target: &str) -> Outcome<()> {
        let label = kind.label();
        self.checkpoint(Fault::Before(label))?;
        let (part, effect) = kind.effect();
        self.record(part, effect, format!("{label} {target}"));
        self.checkpoint(Fault::After(label))
    }

    pub fn mark_effects(&self) -> EffectsMark {
        EffectsMark {
            state: self.state.clone(),
            prefix: self.log.clone(),
        }
    }

    pub fn unchanged_since(&self, mark: &EffectsMark) -> bool {
        self.state == mark.state
            && self.log.get(..mark.prefix.len()) == Some(mark.prefix.as_slice())
            && self.log[mark.prefix.len()..]
                .iter()
                .all(|call| call.effect == Effect::Query)
    }
}
