use std::fmt;
use std::str::FromStr;

use super::UnknownVariant;

pub const MAX_EXPERIENCE_YEARS: u8 = 70;
/// Same limits as the forms' `maxlength`, enforced here for any other client.
pub const MAX_NAME_CHARS: usize = 100;
pub const MAX_GOAL_CHARS: usize = 500;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ProfileId(i64);

impl ProfileId {
    #[must_use]
    pub const fn new(id: i64) -> Self {
        Self(id)
    }

    #[must_use]
    pub const fn get(self) -> i64 {
        self.0
    }
}

impl fmt::Display for ProfileId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct GoalId(i64);

impl GoalId {
    #[must_use]
    pub const fn new(id: i64) -> Self {
        Self(id)
    }

    #[must_use]
    pub const fn get(self) -> i64 {
        self.0
    }
}

impl fmt::Display for GoalId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

/// What the user is aiming for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GoalKind {
    Role,
    Project,
    Stack,
}

impl GoalKind {
    /// Stable text form, used in storage and forms.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Role => "role",
            Self::Project => "project",
            Self::Stack => "stack",
        }
    }
}

impl FromStr for GoalKind {
    type Err = UnknownVariant;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "role" => Ok(Self::Role),
            "project" => Ok(Self::Project),
            "stack" => Ok(Self::Stack),
            _ => Err(UnknownVariant::new("goal kind", s)),
        }
    }
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum ProfileError {
    #[error("name is empty")]
    EmptyName,
    #[error("name is longer than {MAX_NAME_CHARS} characters")]
    NameTooLong,
    #[error("goal is empty")]
    EmptyGoal,
    #[error("goal is longer than {MAX_GOAL_CHARS} characters")]
    GoalTooLong,
    #[error("experience is more than {MAX_EXPERIENCE_YEARS} years")]
    TooMuchExperience,
}

/// What the user is aiming for, e.g. a stack: "backend developer in Rust".
/// Only constructed through [`Goal::new`], so it is never empty.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Goal {
    kind: GoalKind,
    text: String,
}

impl Goal {
    /// Trims the text and rejects it if empty.
    pub fn new(kind: GoalKind, text: &str) -> Result<Self, ProfileError> {
        let text = text.trim();
        if text.is_empty() {
            return Err(ProfileError::EmptyGoal);
        }
        if text.chars().count() > MAX_GOAL_CHARS {
            return Err(ProfileError::GoalTooLong);
        }
        Ok(Self {
            kind,
            text: text.to_owned(),
        })
    }

    #[must_use]
    pub const fn kind(&self) -> GoalKind {
        self.kind
    }

    /// The goal in the user's own words.
    #[must_use]
    pub fn text(&self) -> &str {
        &self.text
    }
}

/// One of a profile's goals, as stored. Each goal has its own skills and path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedGoal {
    pub id: GoalId,
    pub goal: Goal,
}

/// A profile's editable details. Only constructed through [`ProfileDetails::new`],
/// so a value of this type is always valid.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileDetails {
    name: String,
    experience_years: u8,
}

impl ProfileDetails {
    /// Trims the name and rejects it if empty.
    pub fn new(name: &str, experience_years: u8) -> Result<Self, ProfileError> {
        let name = name.trim();
        if name.is_empty() {
            return Err(ProfileError::EmptyName);
        }
        if name.chars().count() > MAX_NAME_CHARS {
            return Err(ProfileError::NameTooLong);
        }
        if experience_years > MAX_EXPERIENCE_YEARS {
            return Err(ProfileError::TooMuchExperience);
        }
        Ok(Self {
            name: name.to_owned(),
            experience_years,
        })
    }

    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    #[must_use]
    pub const fn experience_years(&self) -> u8 {
        self.experience_years
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Profile {
    pub id: ProfileId,
    pub details: ProfileDetails,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn goal_kind_text_round_trips() {
        for kind in [GoalKind::Role, GoalKind::Project, GoalKind::Stack] {
            assert_eq!(kind.as_str().parse::<GoalKind>(), Ok(kind));
        }
        assert!("job".parse::<GoalKind>().is_err());
    }

    #[test]
    fn goal_is_trimmed_and_never_empty() {
        let goal = Goal::new(GoalKind::Stack, "  Rust backend ").unwrap();
        assert_eq!(
            (goal.kind(), goal.text()),
            (GoalKind::Stack, "Rust backend")
        );
        assert_eq!(
            Goal::new(GoalKind::Role, " \n"),
            Err(ProfileError::EmptyGoal)
        );
    }

    #[test]
    fn details_trim_the_name() {
        let details = ProfileDetails::new(" Ada ", 0).unwrap();
        assert_eq!(details.name(), "Ada");
        assert_eq!(details.experience_years(), 0);
    }

    #[test]
    fn details_reject_empty_name() {
        assert_eq!(ProfileDetails::new("  ", 3), Err(ProfileError::EmptyName));
    }

    #[test]
    fn names_and_goals_are_limited_in_characters_not_bytes() {
        assert!(ProfileDetails::new(&"é".repeat(MAX_NAME_CHARS), 3).is_ok());
        assert_eq!(
            ProfileDetails::new(&"a".repeat(MAX_NAME_CHARS + 1), 3),
            Err(ProfileError::NameTooLong)
        );
        assert!(Goal::new(GoalKind::Role, &"é".repeat(MAX_GOAL_CHARS)).is_ok());
        assert_eq!(
            Goal::new(GoalKind::Role, &"a".repeat(MAX_GOAL_CHARS + 1)),
            Err(ProfileError::GoalTooLong)
        );
    }

    #[test]
    fn details_reject_too_much_experience() {
        assert!(ProfileDetails::new("Ada", MAX_EXPERIENCE_YEARS).is_ok());
        assert_eq!(
            ProfileDetails::new("Ada", MAX_EXPERIENCE_YEARS + 1),
            Err(ProfileError::TooMuchExperience)
        );
    }
}
