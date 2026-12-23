use crate::{
    appearance::metrics,
    domain::{ProxySnapshot, RunMode},
    pages::filters::contains_ignore_case,
};

pub const NODE_ROW_HEIGHT: f32 = metrics::PROXY_ITEM;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NodeRow {
    pub group: usize,
    pub members: Vec<usize>,
}

impl NodeRow {
    pub fn height(&self) -> f32 {
        NODE_ROW_HEIGHT
    }
}

pub fn columns_for_matrix_width(width: f32) -> usize {
    if width >= 800.0 {
        3
    } else if width >= 480.0 {
        2
    } else {
        1
    }
}

pub fn visible_rule_groups(snapshot: &ProxySnapshot) -> Vec<usize> {
    snapshot
        .groups
        .iter()
        .enumerate()
        .filter_map(|(index, group)| {
            (group.name != "GLOBAL"
                && !snapshot
                    .proxies
                    .get(&group.name)
                    .is_some_and(|detail| detail.hidden))
            .then_some(index)
        })
        .collect()
}

pub fn matching_rule_groups(snapshot: &ProxySnapshot, query: &str) -> Vec<(usize, usize)> {
    let trimmed = query.trim();
    visible_rule_groups(snapshot)
        .into_iter()
        .filter_map(|index| {
            let group = &snapshot.groups[index];
            if trimmed.is_empty() {
                return Some((index, group.members.len()));
            }
            if contains_ignore_case(&group.name, trimmed) {
                return Some((index, group.members.len()));
            }
            let matches = group
                .members
                .iter()
                .filter(|name| {
                    contains_ignore_case(name, trimmed)
                        || snapshot
                            .proxies
                            .get(name.as_str())
                            .is_some_and(|detail| contains_ignore_case(&detail.kind, trimmed))
                })
                .count();
            (matches > 0).then_some((index, matches))
        })
        .collect()
}

pub fn group_members_for_global_query(
    snapshot: &ProxySnapshot,
    group_index: usize,
    mode: Option<RunMode>,
    query: &str,
) -> Vec<usize> {
    let Some(group) = snapshot.groups.get(group_index) else {
        return Vec::new();
    };
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return (0..group.members.len()).collect();
    }
    let global = mode == Some(RunMode::Global);
    if !global && contains_ignore_case(&group.name, trimmed) {
        return (0..group.members.len()).collect();
    }
    group
        .members
        .iter()
        .enumerate()
        .filter_map(|(ix, name)| {
            let matches = contains_ignore_case(name, trimmed)
                || snapshot
                    .proxies
                    .get(name)
                    .is_some_and(|detail| contains_ignore_case(&detail.kind, trimmed));
            matches.then_some(ix)
        })
        .collect()
}

pub fn chunk_members(group: usize, members: &[usize], columns: usize) -> Vec<NodeRow> {
    let cols = columns.max(1);
    members
        .chunks(cols)
        .map(|chunk| NodeRow {
            group,
            members: chunk.to_vec(),
        })
        .collect()
}

pub fn selected_row(snapshot: &ProxySnapshot, rows: &[NodeRow], group: usize) -> Option<usize> {
    let selected = snapshot.groups.get(group)?.selected.as_ref()?;
    rows.iter().position(|row| {
        row.group == group
            && row
                .members
                .iter()
                .any(|&member| &snapshot.groups[group].members[member] == selected)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{ProxyDetails, ProxyGroup};

    fn sample_snapshot() -> ProxySnapshot {
        ProxySnapshot {
            groups: vec![
                ProxyGroup {
                    name: "Route".into(),
                    kind: "Selector".into(),
                    selected: Some("Japan".into()),
                    members: vec!["Hong Kong".into(), "Japan".into()],
                },
                ProxyGroup {
                    name: "Media".into(),
                    kind: "Selector".into(),
                    selected: Some("US".into()),
                    members: vec!["US".into(), "Singapore".into()],
                },
                ProxyGroup {
                    name: "GLOBAL".into(),
                    kind: "Selector".into(),
                    selected: Some("Japan".into()),
                    members: vec![
                        "DIRECT".into(),
                        "Route".into(),
                        "Hong Kong".into(),
                        "Japan".into(),
                    ],
                },
            ],
            proxies: [
                (
                    "Japan".into(),
                    ProxyDetails {
                        kind: "VLESS".into(),
                        ..Default::default()
                    },
                ),
                (
                    "Singapore".into(),
                    ProxyDetails {
                        kind: "Trojan".into(),
                        ..Default::default()
                    },
                ),
            ]
            .into_iter()
            .collect(),
        }
    }

    #[test]
    fn matching_groups_and_chunking_follow_p1_breakpoints() {
        let snap = sample_snapshot();
        assert_eq!(visible_rule_groups(&snap), vec![0, 1]);
        assert_eq!(matching_rule_groups(&snap, ""), vec![(0, 2), (1, 2)]);
        assert_eq!(matching_rule_groups(&snap, "JAPAN"), vec![(0, 1)]);
        assert_eq!(matching_rule_groups(&snap, "trojan"), vec![(1, 1)]);
        assert_eq!(matching_rule_groups(&snap, "media"), vec![(1, 2)]);
        assert!(matching_rule_groups(&snap, "missing").is_empty());

        assert_eq!(columns_for_matrix_width(479.0), 1);
        assert_eq!(columns_for_matrix_width(480.0), 2);
        assert_eq!(columns_for_matrix_width(799.0), 2);
        assert_eq!(columns_for_matrix_width(800.0), 3);

        let members = group_members_for_global_query(&snap, 0, Some(RunMode::Rule), "japan");
        let rows = chunk_members(0, &members, 2);
        assert_eq!(
            rows,
            vec![NodeRow {
                group: 0,
                members: vec![1]
            }]
        );
        assert_eq!(selected_row(&snap, &rows, 0), Some(0));
    }
}
