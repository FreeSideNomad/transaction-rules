use transaction_rules::*;

#[test]
fn release_032_product_config_needs_rewritten_adjustment_variants() {
    let legacy = include_str!("review_mortgage_032.json");
    let err = serde_json::from_str::<AccountType>(legacy).unwrap_err();
    assert!(err.to_string().contains("NoAdjustment"));
    let migrated: AccountType =
        serde_json::from_str(&legacy.replace("NoAdjustment", "AnyDay")).unwrap();
    let rt = AccountTypeRuntime::new(migrated).unwrap();
    assert!(!rt.product().schedule_types.is_empty());
    println!(
        "legacy decode error: {err}; compiled migrated mortgage product {}",
        rt.product().name
    );
}
