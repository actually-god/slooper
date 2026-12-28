use super::rack_dir_tree;

#[test]
fn v1186_rack_groups_keep_parent_order_and_sorted_unique_children() {
    let dirs = ["β/room/z", "solo", "β/a", "other/one", "β", "β/a", "β/room"]
        .map(str::to_owned);
    let groups = rack_dir_tree(&dirs);
    let want: &[(&str, &[&str])] = &[
        ("β", &["β/a", "β/room", "β/room/z"]),
        ("solo", &[]),
        ("other", &["other/one"]),
    ];
    assert_eq!(groups.len(), want.len());
    for ((top, kids), (want_top, want_kids)) in groups.iter().zip(want) {
        assert_eq!(top, want_top);
        assert!(kids.iter().map(String::as_str).eq(want_kids.iter().copied()));
    }
}

#[test]
fn v1186_rack_grouping_does_not_allocate_a_parent_per_child() {
    let dirs: Vec<_> = (0..64).map(|i| format!("kit/child-{i:02}")).collect();
    let mut groups = Vec::new();
    let allocs = crate::testing_alloc::allocs_during(|| groups = rack_dir_tree(&dirs));
    eprintln!("64 rack children under one parent: {allocs} allocations/reallocations");
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].0, "kit");
    assert_eq!(groups[0].1, dirs);
    // Allow owned children, the one parent String, and Vec growth.
    assert!(allocs < 80, "parent lookups should borrow; got {allocs} allocations/reallocations");
}
