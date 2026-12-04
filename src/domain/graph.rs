use std::collections::{BTreeMap, HashMap};

use super::skill::{Skill, SkillId};

/// A root skill has depth 0, so this allows root → child → grandchild.
pub const MAX_DEPTH: usize = 2;

#[derive(Debug, thiserror::Error)]
pub enum GraphError {
    #[error("invalid skill graph JSON: {0}")]
    Json(#[from] serde_json::Error),
    #[error("duplicate skill id {0}")]
    DuplicateId(SkillId),
    #[error("skill id {0} is reserved for custom skills")]
    ReservedId(SkillId),
    #[error("skill name is empty")]
    EmptyName,
    #[error("a skill named {0:?} already exists")]
    DuplicateName(String),
    #[error("unknown parent skill {0}")]
    UnknownParent(SkillId),
    #[error("unknown skill {0}")]
    UnknownSkill(SkillId),
    #[error("skill {0} is nested deeper than {MAX_DEPTH} levels, or its parents form a cycle")]
    TooDeep(SkillId),
}

/// The skill taxonomy plus any custom skills. Names are unique, ignoring case
/// and surrounding whitespace.
#[derive(Debug, Default)]
pub struct SkillGraph {
    // Ordered so listings and custom ID allocation are deterministic.
    skills: BTreeMap<SkillId, Skill>,
    by_name: HashMap<String, SkillId>,
}

impl SkillGraph {
    /// Parses and validates the graph's JSON (an array of `id`, `name`, `parent_id`).
    pub fn from_json(json: &str) -> Result<Self, GraphError> {
        Self::new(serde_json::from_str(json)?)
    }

    /// Builds a graph from taxonomy skills, rejecting reserved IDs, duplicates,
    /// unknown parents, cycles and nesting deeper than [`MAX_DEPTH`].
    pub fn new(skills: Vec<Skill>) -> Result<Self, GraphError> {
        let mut graph = Self::default();
        for skill in skills {
            if skill.id.is_custom() {
                return Err(GraphError::ReservedId(skill.id));
            }
            graph.insert(skill)?;
        }
        // Parents may appear after their children in the input, so check once all are in.
        for &id in graph.skills.keys() {
            graph.depth(id)?;
        }
        Ok(graph)
    }

    #[must_use]
    pub fn get(&self, id: SkillId) -> Option<&Skill> {
        self.skills.get(&id)
    }

    #[must_use]
    pub fn find_by_name(&self, name: &str) -> Option<&Skill> {
        self.by_name
            .get(&name_key(name))
            .and_then(|id| self.skills.get(id))
    }

    pub fn children(&self, id: SkillId) -> impl Iterator<Item = &Skill> {
        self.skills
            .values()
            .filter(move |skill| skill.parent == Some(id))
    }

    /// Parent, grandparent, … of `id`, nearest first. Terminates because a
    /// constructed graph has no cycles.
    pub fn ancestors(&self, id: SkillId) -> impl Iterator<Item = SkillId> {
        let parent_of = |id: &SkillId| self.get(*id).and_then(|skill| skill.parent);
        std::iter::successors(parent_of(&id), parent_of)
    }

    /// Adds a skill that is not in the taxonomy and returns its new ID.
    pub fn add_custom(
        &mut self,
        name: &str,
        parent: Option<SkillId>,
    ) -> Result<SkillId, GraphError> {
        if let Some(parent) = parent
            && self.depth(parent)? >= MAX_DEPTH
        {
            return Err(GraphError::TooDeep(parent));
        }
        let id = self
            .skills
            .last_key_value()
            .map(|(&last, _)| last)
            .filter(|last| last.is_custom())
            .map_or(SkillId::FIRST_CUSTOM, SkillId::next);
        self.insert(Skill {
            id,
            name: name.trim().to_owned(),
            parent,
        })?;
        Ok(id)
    }

    /// The only way a skill enters the graph, so IDs and names stay unique.
    fn insert(&mut self, skill: Skill) -> Result<(), GraphError> {
        if self.skills.contains_key(&skill.id) {
            return Err(GraphError::DuplicateId(skill.id));
        }
        let key = name_key(&skill.name);
        if key.is_empty() {
            return Err(GraphError::EmptyName);
        }
        if self.by_name.contains_key(&key) {
            return Err(GraphError::DuplicateName(skill.name));
        }
        self.by_name.insert(key, skill.id);
        self.skills.insert(skill.id, skill);
        Ok(())
    }

    /// Steps from `id` up to its root. Stops as soon as the chain passes
    /// [`MAX_DEPTH`], which also ends the walk on a cycle.
    fn depth(&self, id: SkillId) -> Result<usize, GraphError> {
        let mut current = self.get(id).ok_or(GraphError::UnknownParent(id))?;
        let mut depth = 0;
        while let Some(parent) = current.parent {
            depth += 1;
            if depth > MAX_DEPTH {
                return Err(GraphError::TooDeep(id));
            }
            current = self.get(parent).ok_or(GraphError::UnknownParent(parent))?;
        }
        Ok(depth)
    }
}

/// Normalised form used for name uniqueness, lookup and sorting.
pub(super) fn name_key(name: &str) -> String {
    name.trim().to_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn skill(id: u32, name: &str, parent: Option<u32>) -> Skill {
        Skill {
            id: SkillId::new(id),
            name: name.to_owned(),
            parent: parent.map(SkillId::new),
        }
    }

    /// JavaScript → Node.js → Next.js is at maximum depth.
    fn small_graph() -> SkillGraph {
        SkillGraph::new(vec![
            skill(7, "JavaScript", None),
            skill(33, "Node.js", Some(7)),
            skill(113, "Next.js", Some(33)),
            skill(26, "TypeScript", Some(7)),
        ])
        .unwrap()
    }

    #[test]
    fn loads_the_real_skill_graph() {
        let graph = SkillGraph::from_json(include_str!("../../data/skills.json")).unwrap();
        assert_eq!(graph.get(SkillId::new(7)).unwrap().name, "JavaScript");
    }

    #[test]
    fn accepts_a_child_listed_before_its_parent() {
        let graph = SkillGraph::new(vec![
            skill(26, "TypeScript", Some(7)),
            skill(7, "JavaScript", None),
        ]);
        assert!(graph.is_ok());
    }

    #[test]
    fn rejects_malformed_json() {
        let err = SkillGraph::from_json(r#"[{"id": "seven"}]"#).unwrap_err();
        assert!(matches!(err, GraphError::Json(_)));
    }

    #[test]
    fn rejects_duplicate_ids() {
        let err = SkillGraph::new(vec![skill(7, "JavaScript", None), skill(7, "Java", None)])
            .unwrap_err();
        assert!(matches!(err, GraphError::DuplicateId(id) if id == SkillId::new(7)));
    }

    #[test]
    fn rejects_ids_in_the_custom_range() {
        let err = SkillGraph::new(vec![skill(100_000, "Rust", None)]).unwrap_err();
        assert!(matches!(err, GraphError::ReservedId(_)));
    }

    #[test]
    fn rejects_blank_names() {
        let err = SkillGraph::new(vec![skill(1, "  ", None)]).unwrap_err();
        assert!(matches!(err, GraphError::EmptyName));
    }

    #[test]
    fn rejects_names_that_differ_only_in_case_or_whitespace() {
        let err =
            SkillGraph::new(vec![skill(1, "PHP", None), skill(2, " php ", None)]).unwrap_err();
        assert!(matches!(err, GraphError::DuplicateName(_)));
    }

    #[test]
    fn rejects_unknown_parents() {
        let err = SkillGraph::new(vec![skill(26, "TypeScript", Some(7))]).unwrap_err();
        assert!(matches!(err, GraphError::UnknownParent(id) if id == SkillId::new(7)));
    }

    #[test]
    fn rejects_nesting_deeper_than_max_depth() {
        let err = SkillGraph::new(vec![
            skill(1, "A", None),
            skill(2, "B", Some(1)),
            skill(3, "C", Some(2)),
            skill(4, "D", Some(3)),
        ])
        .unwrap_err();
        assert!(matches!(err, GraphError::TooDeep(_)));
    }

    #[test]
    fn rejects_cycles() {
        let err =
            SkillGraph::new(vec![skill(1, "A", Some(2)), skill(2, "B", Some(1))]).unwrap_err();
        assert!(matches!(err, GraphError::TooDeep(_)));
    }

    #[test]
    fn rejects_a_skill_that_is_its_own_parent() {
        let err = SkillGraph::new(vec![skill(1, "A", Some(1))]).unwrap_err();
        assert!(matches!(err, GraphError::TooDeep(_)));
    }

    #[test]
    fn finds_skills_by_name_ignoring_case_and_whitespace() {
        let graph = small_graph();
        assert_eq!(
            graph.find_by_name("  node.JS ").unwrap().id,
            SkillId::new(33)
        );
        assert!(graph.find_by_name("Rust").is_none());
    }

    #[test]
    fn lists_direct_children_only() {
        let graph = small_graph();
        let mut children: Vec<_> = graph
            .children(SkillId::new(7))
            .map(|s| s.name.as_str())
            .collect();
        children.sort_unstable();
        assert_eq!(children, ["Node.js", "TypeScript"]);
    }

    #[test]
    fn ancestors_are_nearest_first() {
        let graph = small_graph();
        let chain: Vec<_> = graph.ancestors(SkillId::new(113)).collect();
        assert_eq!(chain, [SkillId::new(33), SkillId::new(7)]);
        assert_eq!(graph.ancestors(SkillId::new(7)).count(), 0);
    }

    #[test]
    fn custom_skills_get_sequential_ids_from_the_custom_range() {
        let mut graph = small_graph();
        let first = graph.add_custom("Rust", None).unwrap();
        let second = graph.add_custom("Axum", Some(first)).unwrap();
        assert_eq!(first, SkillId::FIRST_CUSTOM);
        assert_eq!(second, SkillId::FIRST_CUSTOM.next());
        assert!(second.is_custom());
        assert_eq!(graph.get(second).unwrap().parent, Some(first));
    }

    #[test]
    fn custom_skill_names_are_trimmed_and_unique() {
        let mut graph = small_graph();
        let id = graph.add_custom("  Rust ", None).unwrap();
        assert_eq!(graph.get(id).unwrap().name, "Rust");
        assert!(matches!(
            graph.add_custom("rust", None),
            Err(GraphError::DuplicateName(_))
        ));
        assert!(matches!(
            graph.add_custom("javascript", None),
            Err(GraphError::DuplicateName(_))
        ));
        assert!(matches!(
            graph.add_custom("", None),
            Err(GraphError::EmptyName)
        ));
    }

    #[test]
    fn custom_skill_rejects_unknown_parent() {
        let mut graph = small_graph();
        let err = graph
            .add_custom("Rust", Some(SkillId::new(999)))
            .unwrap_err();
        assert!(matches!(err, GraphError::UnknownParent(_)));
    }

    #[test]
    fn custom_skill_rejects_parent_at_max_depth() {
        let mut graph = small_graph();
        let err = graph
            .add_custom("App Router", Some(SkillId::new(113)))
            .unwrap_err();
        assert!(matches!(err, GraphError::TooDeep(_)));
    }

    #[test]
    fn failed_custom_insert_leaves_the_graph_unchanged() {
        let mut graph = small_graph();
        assert!(graph.add_custom("javascript", None).is_err());
        assert_eq!(
            graph.add_custom("Rust", None).unwrap(),
            SkillId::FIRST_CUSTOM
        );
    }
}
