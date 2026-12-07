//! Pure domain logic: no I/O, so everything here is unit- and property-testable.

pub mod gap;
pub mod graph;
pub mod level;
pub mod path;
pub mod preset;
pub mod profile;
pub mod progress;
pub mod skill;

pub use gap::{Gap, Reason, Requirement, analyse, with_shared};
pub use graph::{GraphError, SkillGraph};
pub use level::Level;
pub use preset::{Preset, PresetError, Presets};
pub use profile::{
    Goal, GoalId, GoalKind, Profile, ProfileDetails, ProfileError, ProfileId, SavedGoal,
};
pub use progress::{Change, Step, StepStatus};
pub use skill::{Skill, SkillId};

/// Text that doesn't name any variant of an enum, e.g. level "expert".
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
#[error("unknown {what}: {value:?}")]
pub struct UnknownVariant {
    what: &'static str,
    value: String,
}

impl UnknownVariant {
    fn new(what: &'static str, value: &str) -> Self {
        Self {
            what,
            value: value.to_owned(),
        }
    }
}
