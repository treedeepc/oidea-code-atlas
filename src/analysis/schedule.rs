//! 确定性的分支轮转准入；同层目录各取一项后才继续该分支的下一项。
use std::collections::{BTreeMap, VecDeque};

pub(crate) fn is_entry(path: &str) -> bool {
    matches!(
        path.rsplit('/').next(),
        Some("mod.rs" | "lib.rs" | "main.rs")
    )
}

pub(crate) fn ordered_paths(
    paths: impl IntoIterator<Item = String>,
    priority: impl Fn(&str) -> u8,
) -> Vec<String> {
    let mut tiers = BTreeMap::<u8, Vec<String>>::new();
    for path in paths {
        tiers.entry(priority(&path)).or_default().push(path);
    }
    tiers
        .into_values()
        .flat_map(|paths| round_robin(paths, 0))
        .collect()
}

fn round_robin(mut paths: Vec<String>, depth: usize) -> Vec<String> {
    if depth >= 128 {
        paths.sort();
        return paths;
    }
    let mut files = Vec::new();
    let mut branches = BTreeMap::<String, Vec<String>>::new();
    for path in paths {
        let parts: Vec<_> = path.split('/').collect();
        if parts.len() <= depth + 1 {
            files.push(path);
        } else {
            branches
                .entry(parts[depth].to_owned())
                .or_default()
                .push(path);
        }
    }
    files.sort();
    let mut queues: Vec<VecDeque<String>> = branches
        .into_values()
        .map(|paths| VecDeque::from(round_robin(paths, depth + 1)))
        .collect();
    while queues.iter().any(|queue| !queue.is_empty()) {
        for queue in &mut queues {
            if let Some(path) = queue.pop_front() {
                files.push(path);
            }
        }
    }
    files
}
