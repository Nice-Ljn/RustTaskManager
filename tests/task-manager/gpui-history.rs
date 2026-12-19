use super::*;
#[test]
fn numeric_order_and_collapsed_totals() {
    let mut groups = Groups::default();
    for n in [2, 10] {
        groups.items[1].push(Record {
            name: n.to_string(),
            key: format!("{n}.exe"),
            values: [Some(n * 10_000_000), None, None, None, None, None, None],
        });
    }
    assert_eq!(groups.rows(None)[1][0], "10");
    let rows = groups.rows(Some((1, ColumnSort::Ascending)));
    assert_eq!(rows[1][0], "2");
    assert_eq!(rows[0][1], "0:00:12");
    assert_eq!(rows[0][2], "—");
    groups.closed[1] = true;
    let rows = groups.rows(None);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0][1], "0:00:12");
}
#[test]
fn identity_categories() {
    assert_eq!(category(true, "package!app"), 0);
    assert_eq!(category(false, r"c:\windows\system32\task.exe"), 2);
    assert_eq!(category(false, "tool.exe"), 1);
    assert_eq!(category(false, "unknown"), 3);
}
