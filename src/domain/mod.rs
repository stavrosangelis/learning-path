//! Pure domain logic: no I/O, so everything here is unit- and property-testable.

pub mod gap;
pub mod graph;
pub mod level;
pub mod path;
pub mod skill;

pub use gap::{Gap, Reason, Requirement, analyse};
pub use graph::{GraphError, SkillGraph};
pub use level::Level;
pub use skill::{Skill, SkillId};
