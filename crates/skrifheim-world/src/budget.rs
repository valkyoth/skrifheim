use core::cell::Cell;
use skrifheim_core::{Result, SkrifheimError, TenantId};

#[cfg(test)]
mod tests;

pub const TENANT_WORLD_MAX_REFS: usize = 32_768;
pub const TENANT_WORLD_MAX_HANDLES: usize = 256;

/// One accounting scope per tenant, owned by a trusted, single-threaded host.
/// Roots borrow it and forks inherit it. Never create a scope per request.
pub struct TenantWorldBudget {
    pub(crate) tenant: TenantId,
    max_refs: usize,
    max_handles: usize,
    refs: Cell<usize>,
    handles: Cell<usize>,
}

impl TenantWorldBudget {
    pub const fn new(tenant: TenantId) -> Self {
        Self {
            tenant,
            max_refs: TENANT_WORLD_MAX_REFS,
            max_handles: TENANT_WORLD_MAX_HANDLES,
            refs: Cell::new(0),
            handles: Cell::new(0),
        }
    }

    pub fn with_limits(tenant: TenantId, max_refs: usize, max_handles: usize) -> Result<Self> {
        if max_refs > TENANT_WORLD_MAX_REFS || max_handles > TENANT_WORLD_MAX_HANDLES {
            return Err(SkrifheimError::WorldBudgetExceeded);
        }
        Ok(Self {
            max_refs,
            max_handles,
            ..Self::new(tenant)
        })
    }

    pub(super) fn acquire_world(&self) -> Result<()> {
        charge(&self.handles, 1, self.max_handles)
    }

    pub(super) fn acquire_refs(&self, n: usize) -> Result<()> {
        charge(&self.refs, n, self.max_refs)
    }

    pub(super) fn release_world(&self, refs: usize) {
        self.refs.set(self.refs.get() - refs);
        self.handles.set(self.handles.get() - 1);
    }
}

fn charge(counter: &Cell<usize>, n: usize, limit: usize) -> Result<()> {
    let total = counter
        .get()
        .checked_add(n)
        .filter(|v| *v <= limit)
        .ok_or(SkrifheimError::WorldBudgetExceeded)?;
    counter.set(total);
    Ok(())
}
