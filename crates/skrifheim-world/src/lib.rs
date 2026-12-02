#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

use alloc::{collections::BTreeSet, string::String, vec::Vec};
use core::fmt;
use skrifheim_core::{FactId, Result, SkrifheimError, TenantId, WorldId};

mod budget;
mod diff;
pub use budget::{TENANT_WORLD_MAX_HANDLES, TENANT_WORLD_MAX_REFS, TenantWorldBudget};

pub use diff::{
    PromotionPreflight, RollbackPreflight, WorldConflict, WorldConflictKind, WorldDiff,
};

#[cfg(test)]
mod tests;

pub const WORLD_CONFLICT_MAX_ITEMS: usize = 4096;
pub const WORLD_NAME_MAX_BYTES: usize = 256;
pub const WORLD_FACT_LIST_MAX_ITEMS: usize = 8192;

const WORLD_ID_DERIVE_CONTEXT: &str = "skrifheim/world/v1";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WorldKind {
    Production,
    Staging,
    UserLocal,
    AgentScratchpad,
    Simulation,
    LegalAudit,
    MissionCapsule,
}

impl WorldKind {
    const fn identity_tag(self) -> u8 {
        match self {
            Self::Production => 1,
            Self::Staging => 2,
            Self::UserLocal => 3,
            Self::AgentScratchpad => 4,
            Self::Simulation => 5,
            Self::LegalAudit => 6,
            Self::MissionCapsule => 7,
        }
    }
}

#[derive(Clone, Eq, PartialEq)]
pub struct WorldMetadata {
    id: WorldId,
    tenant_id: TenantId,
    name: String,
    kind: WorldKind,
    parent: Option<WorldId>,
    depth: u32,
}

impl fmt::Debug for WorldMetadata {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WorldMetadata")
            .field("id", &"<redacted>")
            .field("tenant_id", &"<redacted>")
            .field("name", &"<redacted>")
            .field("kind", &"<redacted>")
            .field("parent", &"<redacted>")
            .field("depth", &self.depth)
            .finish()
    }
}

impl WorldMetadata {
    pub fn root(tenant_id: TenantId, name: impl Into<String>, kind: WorldKind) -> Result<Self> {
        let name = validate_world_name(name.into())?;
        let id = derive_world_id(tenant_id, None, 0, &name, kind)?;
        Ok(Self {
            id,
            tenant_id,
            name,
            kind,
            parent: None,
            depth: 0,
        })
    }

    pub fn child(parent: &Self, name: impl Into<String>, kind: WorldKind) -> Result<Self> {
        let name = validate_world_name(name.into())?;
        let depth = parent
            .depth
            .checked_add(1)
            .ok_or(SkrifheimError::InvalidWorldIdentity)?;
        let id = derive_world_id(parent.tenant_id, Some(parent.id), depth, &name, kind)?;
        if id == parent.id {
            return Err(SkrifheimError::InvalidWorldIdentity);
        }
        Ok(Self {
            id,
            tenant_id: parent.tenant_id,
            name,
            kind,
            parent: Some(parent.id),
            depth,
        })
    }

    #[must_use]
    pub const fn id(&self) -> WorldId {
        self.id
    }

    #[must_use]
    pub const fn tenant_id(&self) -> TenantId {
        self.tenant_id
    }

    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    #[must_use]
    pub const fn kind(&self) -> WorldKind {
        self.kind
    }

    #[must_use]
    pub const fn parent(&self) -> Option<WorldId> {
        self.parent
    }

    #[must_use]
    pub const fn depth(&self) -> u32 {
        self.depth
    }
}

/// World overlays cannot be duplicated outside their tenant budget.
/// ```compile_fail
/// fn duplicate(w: skrifheim_world::World<'_>) { let _ = w.clone(); }
/// ```
pub struct World<'a> {
    budget: &'a TenantWorldBudget,
    metadata: WorldMetadata,
    added_facts: BTreeSet<FactId>,
    hidden_facts: BTreeSet<FactId>,
}

impl fmt::Debug for World<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("World")
            .field("metadata", &"<redacted>")
            .field("added_facts", &"<redacted>")
            .field("hidden_facts", &"<redacted>")
            .finish()
    }
}

impl Drop for World<'_> {
    fn drop(&mut self) {
        self.budget
            .release_world(self.added_facts.len() + self.hidden_facts.len());
    }
}

impl<'a> World<'a> {
    /// Creates a deterministic root world identity for the
    /// `(tenant_id, kind, depth, parent, name)` tuple.
    ///
    /// Repeating this call with the same arguments returns the same `WorldId`
    /// by design; storage must treat that tuple as the uniqueness key.
    pub fn root(
        budget: &'a TenantWorldBudget,
        name: impl Into<String>,
        kind: WorldKind,
    ) -> Result<Self> {
        Self::empty(budget, WorldMetadata::root(budget.tenant, name, kind)?)
    }

    fn empty(budget: &'a TenantWorldBudget, metadata: WorldMetadata) -> Result<Self> {
        budget.acquire_world()?;
        Ok(Self {
            budget,
            metadata,
            added_facts: BTreeSet::new(),
            hidden_facts: BTreeSet::new(),
        })
    }

    /// Creates a deterministic child world identity under this parent.
    ///
    /// Repeating this call with the same parent, name, and kind returns the same
    /// `WorldId` by design; it does not mint a fresh scratch branch.
    pub fn fork(&self, name: impl Into<String>, kind: WorldKind) -> Result<Self> {
        Self::empty(
            self.budget,
            WorldMetadata::child(&self.metadata, name, kind)?,
        )
    }

    #[must_use]
    pub const fn metadata(&self) -> &WorldMetadata {
        &self.metadata
    }

    #[must_use]
    pub const fn id(&self) -> WorldId {
        self.metadata.id()
    }

    #[must_use]
    pub const fn tenant_id(&self) -> TenantId {
        self.metadata.tenant_id()
    }

    #[must_use]
    pub fn name(&self) -> &str {
        self.metadata.name()
    }

    #[must_use]
    pub const fn kind(&self) -> WorldKind {
        self.metadata.kind()
    }

    #[must_use]
    pub const fn parent(&self) -> Option<WorldId> {
        self.metadata.parent()
    }

    #[must_use]
    pub const fn depth(&self) -> u32 {
        self.metadata.depth()
    }

    #[must_use]
    pub fn added_facts(&self) -> &BTreeSet<FactId> {
        &self.added_facts
    }

    #[must_use]
    pub fn hidden_facts(&self) -> &BTreeSet<FactId> {
        &self.hidden_facts
    }

    pub fn add_fact(&mut self, fact_id: FactId) -> Result<()> {
        insert_fact_id_with_limit(
            self.budget,
            &mut self.added_facts,
            fact_id,
            WORLD_FACT_LIST_MAX_ITEMS,
        )
    }

    pub fn add_facts(&mut self, fact_ids: Vec<FactId>) -> Result<()> {
        merge_fact_ids(
            self.budget,
            &mut self.added_facts,
            fact_ids,
            WORLD_FACT_LIST_MAX_ITEMS,
        )
    }

    pub fn hide_fact(&mut self, fact_id: FactId) -> Result<()> {
        insert_fact_id_with_limit(
            self.budget,
            &mut self.hidden_facts,
            fact_id,
            WORLD_FACT_LIST_MAX_ITEMS,
        )
    }

    pub fn hide_facts(&mut self, fact_ids: Vec<FactId>) -> Result<()> {
        merge_fact_ids(
            self.budget,
            &mut self.hidden_facts,
            fact_ids,
            WORLD_FACT_LIST_MAX_ITEMS,
        )
    }

    pub fn diff_to_child(&self, child: &Self) -> Result<WorldDiff> {
        WorldDiff::between(self, child)
    }

    pub fn promotion_preflight(&self, candidate: &Self) -> Result<PromotionPreflight> {
        PromotionPreflight::between(self, candidate)
    }

    pub fn rollback_preflight(&self, child: &Self) -> Result<RollbackPreflight> {
        RollbackPreflight::from_child(self, child)
    }
}

fn insert_fact_id_with_limit(
    budget: &TenantWorldBudget,
    values: &mut BTreeSet<FactId>,
    fact_id: FactId,
    max_items: usize,
) -> Result<()> {
    if values.contains(&fact_id) {
        return Ok(());
    }
    if values.len() >= max_items {
        return Err(SkrifheimError::TooManyFactLinks);
    }
    budget.acquire_refs(1)?;
    values.insert(fact_id);
    Ok(())
}

fn merge_fact_ids(
    budget: &TenantWorldBudget,
    values: &mut BTreeSet<FactId>,
    mut incoming: Vec<FactId>,
    max_items: usize,
) -> Result<()> {
    if incoming.len() > max_items {
        return Err(SkrifheimError::TooManyFactLinks);
    }
    incoming.sort_unstable();
    incoming.dedup();
    incoming.retain(|id| !values.contains(id));
    if incoming.len() > max_items.saturating_sub(values.len()) {
        return Err(SkrifheimError::TooManyFactLinks);
    }
    // All recoverable rejection paths precede the charge and first mutation.
    budget.acquire_refs(incoming.len())?;
    for id in incoming {
        values.insert(id);
    }
    Ok(())
}

fn validate_world_name(name: String) -> Result<String> {
    if name.is_empty() || name.capacity() > WORLD_NAME_MAX_BYTES {
        return Err(SkrifheimError::InvalidWorldName);
    }
    if !name
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b':'))
    {
        return Err(SkrifheimError::InvalidWorldName);
    }
    Ok(name)
}

fn derive_world_id(
    tenant_id: TenantId,
    parent: Option<WorldId>,
    depth: u32,
    name: &str,
    kind: WorldKind,
) -> Result<WorldId> {
    let mut hasher = blake3::Hasher::new_derive_key(WORLD_ID_DERIVE_CONTEXT);
    hash_field(&mut hasher, b"tenant", &tenant_id.get().to_le_bytes());
    hash_field(&mut hasher, b"kind", &[kind.identity_tag()]);
    hash_field(&mut hasher, b"depth", &depth.to_le_bytes());
    match parent {
        Some(parent) => {
            hash_field(&mut hasher, b"parent-kind", b"child");
            hash_field(&mut hasher, b"parent-id", &parent.get().to_le_bytes());
        }
        None => {
            hash_field(&mut hasher, b"parent-kind", b"root");
        }
    }
    hash_field(&mut hasher, b"name", name.as_bytes());
    let mut bytes = [0_u8; 16];
    // WorldId is a u128, so the deterministic identity uses 16 bytes of the
    // BLAKE3 output. The low bit is forced on only to satisfy the non-zero ID
    // type; it is not a secrecy boundary or bearer capability.
    bytes.copy_from_slice(&hasher.finalize().as_bytes()[..16]);
    let id = u128::from_le_bytes(bytes) | 1;
    // INVARIANT: `id | 1` is always odd and therefore non-zero.
    WorldId::from_u128(id).ok_or(SkrifheimError::InvalidWorldIdentity)
}

fn hash_field(hasher: &mut blake3::Hasher, tag: &[u8], bytes: &[u8]) {
    hasher.update(&(tag.len() as u64).to_le_bytes());
    hasher.update(tag);
    hasher.update(&(bytes.len() as u64).to_le_bytes());
    hasher.update(bytes);
}
