/// How well someone knows a skill. Variants are declared in ascending order,
/// so comparisons (`Level::Beginner < Level::Advanced`) mean "less skilled than".
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Level {
    None,
    Beginner,
    Intermediate,
    Advanced,
}
