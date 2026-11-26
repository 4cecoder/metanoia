#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use metanoia_control::find_nodes;
use metanoia_protocol::control::TreeNode;

fn n(id: u64, role: &str, label: Option<&str>, children: Vec<TreeNode>) -> TreeNode {
    TreeNode {
        id,
        role: role.into(),
        label: label.map(Into::into),
        value: None,
        bounds: [0.0; 4],
        enabled: true,
        focused: false,
        children,
    }
}

#[test]
fn label_match_is_case_insensitive_substring_and_flattens() {
    let tree = vec![n(
        1,
        "window",
        None,
        vec![n(
            2,
            "button",
            Some("Next Chapter"),
            vec![n(3, "label", Some("next"), vec![])],
        )],
    )];
    let found = find_nodes(&tree, Some("NEXT"), None);
    assert_eq!(found.len(), 2);
    assert!(found.iter().all(|f| f.children.is_empty()));
}

#[test]
fn role_filter_and_combined_filter() {
    let tree = vec![
        n(1, "Button", Some("OK"), vec![]),
        n(2, "text", Some("OK"), vec![]),
    ];
    assert_eq!(find_nodes(&tree, None, Some("button")).len(), 1);
    assert_eq!(find_nodes(&tree, Some("ok"), Some("text")).len(), 1);
    assert!(find_nodes(&tree, None, None).is_empty());
}
