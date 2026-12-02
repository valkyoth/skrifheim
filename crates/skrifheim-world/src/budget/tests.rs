use crate::{TENANT_WORLD_MAX_HANDLES, TENANT_WORLD_MAX_REFS, TenantWorldBudget, World, WorldKind};
use alloc::{string::String, vec};
use skrifheim_core::{FactId, Result, SkrifheimError, TenantId};

fn tenant() -> Result<TenantId> {
    TenantId::from_u128(1).ok_or(SkrifheimError::InvalidIdentifier)
}

fn fact(n: u128) -> Result<FactId> {
    FactId::from_u128(n).ok_or(SkrifheimError::InvalidIdentifier)
}

#[test]
fn roots_and_forks_share_charges_without_partial_mutation() -> Result<()> {
    let budget = TenantWorldBudget::with_limits(tenant()?, 3, 3)?;
    let mut root = World::root(&budget, "a", WorldKind::Production)?;
    let mut other = World::root(&budget, "b", WorldKind::Production)?;
    let mut child = root.fork("c", WorldKind::Simulation)?;
    let (a, b, c) = (fact(1)?, fact(2)?, fact(3)?);
    root.add_fact(a)?;
    child.hide_facts(vec![a, a])?;
    assert_eq!(
        other.add_facts(vec![b, b, c]),
        Err(SkrifheimError::WorldBudgetExceeded)
    );
    assert!(other.added_facts().is_empty());
    other.add_fact(b)?;
    other.add_facts(vec![b, b])?;
    root.add_fact(a)?;
    assert_eq!(root.hide_fact(a), Err(SkrifheimError::WorldBudgetExceeded));
    assert!(root.hidden_facts().is_empty());
    drop(root);
    child.add_fact(c)?;
    assert_eq!(other.hide_fact(c), Err(SkrifheimError::WorldBudgetExceeded));
    drop(child);
    other.hide_facts(vec![a, b])?;
    Ok(())
}

#[test]
fn failed_opens_do_not_consume_slots_and_empty_forks_are_bounded() -> Result<()> {
    let budget = TenantWorldBudget::with_limits(tenant()?, 0, 2)?;
    let mut excessive = String::with_capacity(crate::WORLD_NAME_MAX_BYTES + 1);
    excessive.push('a');
    assert!(matches!(
        World::root(&budget, excessive, WorldKind::Staging),
        Err(SkrifheimError::InvalidWorldName)
    ));
    let mut root = World::root(&budget, "root", WorldKind::Production)?;
    assert!(root.fork("", WorldKind::Staging).is_err());
    let child = root.fork("child", WorldKind::Staging)?;
    assert!(matches!(
        child.fork("nested", WorldKind::Staging),
        Err(SkrifheimError::WorldBudgetExceeded)
    ));
    assert!(matches!(
        World::root(&budget, "other", WorldKind::Staging),
        Err(SkrifheimError::WorldBudgetExceeded)
    ));
    assert_eq!(
        root.add_fact(fact(1)?),
        Err(SkrifheimError::WorldBudgetExceeded)
    );
    drop(child);
    root.fork("next", WorldKind::Staging)?;
    Ok(())
}

#[test]
fn independent_accounting_scopes_cannot_be_substituted_in_a_preflight() -> Result<()> {
    let a = TenantWorldBudget::new(tenant()?);
    let b = TenantWorldBudget::new(tenant()?);
    let root = World::root(&a, "root", WorldKind::Production)?;
    let twin = World::root(&b, "root", WorldKind::Production)?;
    assert_eq!(root.id(), twin.id());
    let child = twin.fork("child", WorldKind::Staging)?;
    assert_eq!(
        root.diff_to_child(&child),
        Err(SkrifheimError::InvalidWorldDiff)
    );
    assert!(twin.diff_to_child(&child).is_ok());
    assert!(TenantWorldBudget::with_limits(tenant()?, TENANT_WORLD_MAX_REFS + 1, 1).is_err());
    assert!(TenantWorldBudget::with_limits(tenant()?, 1, TENANT_WORLD_MAX_HANDLES + 1).is_err());
    Ok(())
}
