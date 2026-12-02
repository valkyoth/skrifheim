use alloc::vec::Vec;
use skrifheim_core::{FactId, Result, SkrifheimError, WorldId};

use crate::{WORLD_CONFLICT_MAX_ITEMS, World};
use alloc::collections::BTreeSet;

mod debug;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WorldConflictKind {
    AddedAndHiddenSameFact,
    ReintroducesParentHiddenFact,
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub struct WorldConflict {
    pub kind: WorldConflictKind,
    pub fact_id: FactId,
}

#[derive(Clone, Eq, PartialEq)]
pub struct WorldDiff {
    pub from: WorldId,
    pub to: WorldId,
    pub added: Vec<FactId>,
    pub hidden: Vec<FactId>,
}

impl WorldDiff {
    pub fn between(from: &World, to: &World) -> Result<Self> {
        if !core::ptr::eq(from.budget, to.budget)
            || from.tenant_id() != to.tenant_id()
            || from.id() == to.id()
            || to.parent() != Some(from.id())
            || from.depth().checked_add(1) != Some(to.depth())
        {
            return Err(SkrifheimError::InvalidWorldDiff);
        }
        Ok(Self {
            from: from.id(),
            to: to.id(),
            added: set_difference(to.added_facts(), from.added_facts())?,
            hidden: set_difference(to.hidden_facts(), from.hidden_facts())?,
        })
    }
}

#[derive(Clone, Eq, PartialEq)]
pub struct PromotionPreflight {
    pub diff: WorldDiff,
    pub conflicts: Vec<WorldConflict>,
    storage_validated: bool,
}

impl PromotionPreflight {
    /// Builds a parent-vs-child promotion preflight.
    ///
    /// This scaffold does not inspect transitive ancestry. Future storage-backed
    /// promotion must validate the full ancestor chain before executing a merge.
    pub fn between(parent: &World, candidate: &World) -> Result<Self> {
        Ok(Self {
            diff: WorldDiff::between(parent, candidate)?,
            conflicts: collect_conflicts(parent, candidate)?,
            storage_validated: false,
        })
    }

    #[must_use]
    pub fn can_promote(&self) -> bool {
        self.conflicts.is_empty()
    }

    /// Returns whether this preflight's ancestry chain was validated against
    /// durable storage.
    ///
    /// In-memory scaffold preflights are useful for conflict discovery but must
    /// not authorize merge execution.
    #[must_use]
    pub const fn is_storage_validated(&self) -> bool {
        self.storage_validated
    }

    pub fn require_storage_validated(&self) -> Result<()> {
        if !self.storage_validated {
            return Err(SkrifheimError::InvalidWorldDiff);
        }
        Ok(())
    }
}

#[derive(Clone, Eq, PartialEq)]
pub struct RollbackPreflight {
    pub from: WorldId,
    pub to: WorldId,
    pub reverts_added: Vec<FactId>,
    pub restores_hidden: Vec<FactId>,
    pub conflicts: Vec<WorldConflict>,
    storage_validated: bool,
}

impl RollbackPreflight {
    /// Builds a parent-vs-child rollback preflight.
    ///
    /// This scaffold does not inspect transitive ancestry. Future storage-backed
    /// rollback must validate the full ancestor chain before executing a
    /// rollback.
    pub fn from_child(parent: &World, child: &World) -> Result<Self> {
        let diff = WorldDiff::between(parent, child)?;
        Ok(Self {
            from: child.id(),
            to: parent.id(),
            reverts_added: diff.added,
            restores_hidden: diff.hidden,
            conflicts: collect_conflicts(parent, child)?,
            storage_validated: false,
        })
    }

    #[must_use]
    pub fn can_rollback(&self) -> bool {
        self.conflicts.is_empty()
    }

    /// Returns whether this preflight's ancestry chain was validated against
    /// durable storage.
    ///
    /// In-memory scaffold preflights are useful for conflict discovery but must
    /// not authorize rollback execution.
    #[must_use]
    pub const fn is_storage_validated(&self) -> bool {
        self.storage_validated
    }

    pub fn require_storage_validated(&self) -> Result<()> {
        if !self.storage_validated {
            return Err(SkrifheimError::InvalidWorldDiff);
        }
        Ok(())
    }
}

fn collect_conflicts(parent: &World, candidate: &World) -> Result<Vec<WorldConflict>> {
    let mut conflicts = Vec::new();
    for (hidden, kind) in [
        (
            candidate.hidden_facts(),
            WorldConflictKind::AddedAndHiddenSameFact,
        ),
        (
            parent.hidden_facts(),
            WorldConflictKind::ReintroducesParentHiddenFact,
        ),
    ] {
        for &fact_id in candidate.added_facts().intersection(hidden) {
            if conflicts.len() == WORLD_CONFLICT_MAX_ITEMS {
                return Err(SkrifheimError::TooManyFactLinks);
            }
            conflicts
                .try_reserve(1)
                .map_err(|_| SkrifheimError::TooManyFactLinks)?;
            conflicts.push(WorldConflict { kind, fact_id });
        }
    }
    Ok(conflicts)
}

fn set_difference(values: &BTreeSet<FactId>, existing: &BTreeSet<FactId>) -> Result<Vec<FactId>> {
    let mut result = Vec::new();
    for &id in values.difference(existing) {
        result
            .try_reserve(1)
            .map_err(|_| SkrifheimError::TooManyFactLinks)?;
        result.push(id);
    }
    Ok(result)
}
