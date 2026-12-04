//! Pure domain logic: no I/O, so everything here is unit- and property-testable.

pub mod graph;
pub mod level;
pub mod skill;

pub use graph::{GraphError, SkillGraph};
pub use level::Level;
pub use skill::{Skill, SkillId};
