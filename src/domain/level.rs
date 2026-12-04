use std::str::FromStr;

use super::UnknownVariant;

/// How well someone knows a skill. Variants are declared in ascending order,
/// so comparisons (`Level::Beginner < Level::Advanced`) mean "less skilled than".
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Level {
    None,
    Beginner,
    Intermediate,
    Advanced,
}

impl Level {
    /// Stable text form, used in storage and forms.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Beginner => "beginner",
            Self::Intermediate => "intermediate",
            Self::Advanced => "advanced",
        }
    }
}

impl FromStr for Level {
    type Err = UnknownVariant;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "none" => Ok(Self::None),
            "beginner" => Ok(Self::Beginner),
            "intermediate" => Ok(Self::Intermediate),
            "advanced" => Ok(Self::Advanced),
            _ => Err(UnknownVariant::new("level", s)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [Level; 4] = [
        Level::None,
        Level::Beginner,
        Level::Intermediate,
        Level::Advanced,
    ];

    #[test]
    fn text_round_trips() {
        for level in ALL {
            assert_eq!(level.as_str().parse::<Level>(), Ok(level));
        }
    }

    #[test]
    fn rejects_unknown_text() {
        assert!("expert".parse::<Level>().is_err());
        assert!("Beginner".parse::<Level>().is_err());
    }

    #[test]
    fn orders_from_none_to_advanced() {
        assert!(ALL.is_sorted());
    }
}
