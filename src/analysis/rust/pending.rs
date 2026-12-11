//! 候选池共享空闲容量；文件配额只决定满载后的公平回收，不阻断原子候选。
use super::{Pending, relation_priority};
use std::{
    cmp::Reverse,
    collections::{BTreeMap, BinaryHeap},
};

#[derive(Default)]
struct FileRows {
    rows: Vec<Pending>,
    bytes: usize,
    soft_bytes: usize,
    soft_count: usize,
    // 满池回收频繁读取这些汇总；随增删维护，避免每个新候选重新遍历并建立映射。
    owner_counts: BTreeMap<String, [usize; 4]>,
    category_bytes: [usize; 4],
}

impl FileRows {
    fn remove(&mut self, index: usize) -> Pending {
        let removed = self.rows.remove(index);
        let rank = relation_priority(removed.kind) as usize;
        self.bytes -= removed.estimated_bytes;
        self.category_bytes[rank] -= removed.estimated_bytes;
        let owner = self
            .owner_counts
            .get_mut(&removed.from)
            .expect("retained owner");
        owner[rank] -= 1;
        if owner.iter().all(|count| *count == 0) {
            self.owner_counts.remove(&removed.from);
        }
        removed
    }
}

pub(super) struct Pool {
    files: BTreeMap<String, FileRows>,
    bytes: usize,
    count: usize,
    category_counts: [usize; 4],
    byte_limit: usize,
    count_limit: usize,
}

fn load(bytes: usize, count: usize, soft_bytes: usize, soft_count: usize) -> u128 {
    (bytes as u128 * 1_000_000 / soft_bytes.max(1) as u128)
        .max(count as u128 * 1_000_000 / soft_count.max(1) as u128)
}

impl Pool {
    pub fn new(byte_limit: usize, count_limit: usize) -> Self {
        Self {
            files: BTreeMap::new(),
            bytes: 0,
            count: 0,
            category_counts: [0; 4],
            byte_limit,
            count_limit,
        }
    }
    pub fn len(&self) -> usize {
        self.count
    }
    pub fn clear(&mut self) {
        self.files.clear();
        self.bytes = 0;
        self.count = 0;
        self.category_counts = [0; 4];
    }
    pub fn take(&mut self) -> BTreeMap<String, Vec<Pending>> {
        self.bytes = 0;
        self.count = 0;
        self.category_counts = [0; 4];
        std::mem::take(&mut self.files)
            .into_iter()
            .map(|(file, rows)| (file, rows.rows))
            .collect()
    }
    fn fits(&self, released_bytes: usize, released_count: usize, incoming: usize) -> bool {
        self.bytes
            .saturating_sub(released_bytes)
            .saturating_add(incoming)
            <= self.byte_limit
            && self.count.saturating_sub(released_count) < self.count_limit
    }
    fn append(&mut self, row: Pending, soft_bytes: usize, soft_count: usize) {
        let file = self.files.entry(row.context.file.clone()).or_default();
        file.soft_bytes = soft_bytes;
        file.soft_count = soft_count;
        let rank = relation_priority(row.kind) as usize;
        file.owner_counts.entry(row.from.clone()).or_default()[rank] += 1;
        file.category_bytes[rank] += row.estimated_bytes;
        file.bytes += row.estimated_bytes;
        self.bytes += row.estimated_bytes;
        self.count += 1;
        self.category_counts[relation_priority(row.kind) as usize] += 1;
        file.rows.push(row);
        debug_assert!(self.bytes <= self.byte_limit && self.count <= self.count_limit);
    }

    /// 返回被舍弃的候选数；不够回收空间时保留原池，单独舍弃新候选。
    pub fn push(&mut self, incoming: Pending, soft_bytes: usize, soft_count: usize) -> usize {
        let size = incoming.estimated_bytes;
        if size > self.byte_limit || self.count_limit == 0 {
            return 1;
        }
        if self.fits(0, 0, size) {
            self.append(incoming, soft_bytes, soft_count);
            return 0;
        }
        let priority = relation_priority(incoming.kind);
        let missing_priority = self.category_counts[priority as usize] == 0;
        let own = self.files.get(&incoming.context.file);
        let incoming_load = load(
            own.map_or(0, |file| file.bytes).saturating_add(size),
            own.map_or(0, |file| file.rows.len()) + 1,
            soft_bytes,
            soft_count,
        );
        let mut candidates = Vec::new();
        for (path, file) in &self.files {
            let same_file = path == &incoming.context.file;
            let file_load = load(
                file.bytes,
                file.rows.len(),
                file.soft_bytes,
                file.soft_count,
            );
            if !same_file && file_load <= incoming_load && !missing_priority {
                continue;
            }
            let categories = &file.category_bytes;
            let share = |rank: u8| {
                file.bytes.max(file.soft_bytes) as u128 * [60, 10, 15, 15][rank as usize] / 100
            };
            let incoming_count = file
                .owner_counts
                .get(incoming.from.as_str())
                .map_or(0, |counts| counts[priority as usize]);
            let incoming_under_share = (categories[priority as usize] as u128) < share(priority)
                || categories[priority as usize] == 0;
            for (index, row) in file.rows.iter().enumerate() {
                let rank = relation_priority(row.kind);
                let owner_count = file.owner_counts[&row.from][rank as usize];
                let category_can_yield = categories[rank as usize].saturating_sub(row.estimated_bytes) as u128 >= share(rank)
                    // 百分比不能阻止尚无候选的高优先级类别；原子大小与行数均不保证比例可实现。
                    || (categories[priority as usize] == 0 && rank > priority);
                let category = rank != priority
                    && category_can_yield
                    && (rank > priority || incoming_under_share);
                let owner = rank == priority && owner_count > incoming_count + 1;
                let other_file = !same_file
                    && (file_load > incoming_load || (missing_priority && rank > priority));
                if other_file || (same_file && (category || owner)) {
                    candidates.push((
                        (
                            !same_file,
                            file_load,
                            category_can_yield,
                            rank,
                            owner_count,
                            row.estimated_bytes,
                        ),
                        Reverse(path.as_str()),
                        Reverse(index),
                    ));
                }
            }
        }
        // 线性建堆后只取足够的回收前缀；与旧排序完全同序：
        // score 降序、文件路径升序、原行索引升序，保留公平性与稳定的同分决策。
        let mut candidates = BinaryHeap::from(candidates);
        let mut removals = BTreeMap::<String, Vec<usize>>::new();
        let mut released_bytes = 0usize;
        let mut released_count = 0usize;
        let mut remaining_categories = self.category_counts;
        while let Some((_, Reverse(path), Reverse(index))) = candidates.pop() {
            let row = &self.files[path].rows[index];
            let rank = relation_priority(row.kind);
            // 文件公平不能让低优先级新项清空更高优先级类别；按整个回收计划累计判断。
            if rank < priority && remaining_categories[rank as usize] <= 1 {
                continue;
            }
            remaining_categories[rank as usize] -= 1;
            released_bytes += row.estimated_bytes;
            released_count += 1;
            removals.entry(path.to_owned()).or_default().push(index);
            if self.fits(released_bytes, released_count, size) {
                break;
            }
        }
        drop(candidates);
        if !self.fits(released_bytes, released_count, size) {
            return 1;
        }
        // 先证明回收计划足以容纳整个新候选，再一次性修改池与双账本。
        for (path, mut indices) in removals {
            indices.sort_unstable_by(|left, right| right.cmp(left));
            let file = self.files.get_mut(&path).expect("planned file");
            for index in indices {
                let removed = file.remove(index);
                self.bytes -= removed.estimated_bytes;
                self.count -= 1;
                self.category_counts[relation_priority(removed.kind) as usize] -= 1;
            }
        }
        self.append(incoming, soft_bytes, soft_count);
        released_count
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::rust::Context;
    use crate::model::SourceAnchor;
    fn row(file: &str, owner: &str, kind: &'static str, bytes: usize) -> Pending {
        Pending {
            from: owner.into(),
            kind,
            path: vec!["target".into()],
            context: Context {
                file: file.into(),
                ..Default::default()
            },
            local_scope: None,
            source: SourceAnchor::default(),
            conditions: vec![],
            evidence: String::new(),
            estimated_bytes: bytes,
        }
    }
    fn consistent(pool: &Pool) {
        assert_eq!(
            pool.count,
            pool.files
                .values()
                .map(|file| file.rows.len())
                .sum::<usize>()
        );
        assert_eq!(
            pool.bytes,
            pool.files
                .values()
                .flat_map(|file| &file.rows)
                .map(|row| row.estimated_bytes)
                .sum::<usize>()
        );
        let mut categories = [0usize; 4];
        for row in pool.files.values().flat_map(|file| &file.rows) {
            categories[relation_priority(row.kind) as usize] += 1;
        }
        assert_eq!(pool.category_counts, categories);
        for file in pool.files.values() {
            let mut owners = BTreeMap::<String, [usize; 4]>::new();
            let mut bytes = [0usize; 4];
            for row in &file.rows {
                let rank = relation_priority(row.kind) as usize;
                owners.entry(row.from.clone()).or_default()[rank] += 1;
                bytes[rank] += row.estimated_bytes;
            }
            assert_eq!(file.owner_counts, owners);
            assert_eq!(file.category_bytes, bytes);
            assert_eq!(file.bytes, bytes.iter().sum::<usize>());
        }
        assert!(pool.bytes <= pool.byte_limit && pool.count <= pool.count_limit);
    }

    // 保留优化前的“重建汇总 + 完整排序”作为差分参考，避免公平策略被性能修改悄悄改变。
    fn reference_push(
        pool: &mut Pool,
        incoming: Pending,
        soft_bytes: usize,
        soft_count: usize,
    ) -> usize {
        let size = incoming.estimated_bytes;
        if size > pool.byte_limit || pool.count_limit == 0 {
            return 1;
        }
        if pool.fits(0, 0, size) {
            pool.append(incoming, soft_bytes, soft_count);
            return 0;
        }
        let priority = relation_priority(incoming.kind);
        let missing_priority = pool.category_counts[priority as usize] == 0;
        let own = pool.files.get(&incoming.context.file);
        let incoming_load = load(
            own.map_or(0, |file| file.bytes).saturating_add(size),
            own.map_or(0, |file| file.rows.len()) + 1,
            soft_bytes,
            soft_count,
        );
        let mut candidates = Vec::new();
        for (path, file) in &pool.files {
            let same_file = path == &incoming.context.file;
            let file_load = load(
                file.bytes,
                file.rows.len(),
                file.soft_bytes,
                file.soft_count,
            );
            if !same_file && file_load <= incoming_load && !missing_priority {
                continue;
            }
            let mut owners = BTreeMap::<(&str, u8), usize>::new();
            let mut categories = [0usize; 4];
            for row in &file.rows {
                let rank = relation_priority(row.kind);
                *owners.entry((&row.from, rank)).or_default() += 1;
                categories[rank as usize] += row.estimated_bytes;
            }
            let share = |rank: u8| {
                file.bytes.max(file.soft_bytes) as u128 * [60, 10, 15, 15][rank as usize] / 100
            };
            let incoming_count = owners
                .get(&(incoming.from.as_str(), priority))
                .copied()
                .unwrap_or(0);
            let incoming_under_share = (categories[priority as usize] as u128) < share(priority)
                || categories[priority as usize] == 0;
            for (index, row) in file.rows.iter().enumerate() {
                let rank = relation_priority(row.kind);
                let owner_count = owners[&(row.from.as_str(), rank)];
                let category_can_yield = categories[rank as usize].saturating_sub(row.estimated_bytes) as u128 >= share(rank)
                    // 百分比不能阻止尚无候选的高优先级类别；原子大小与行数均不保证比例可实现。
                    || (categories[priority as usize] == 0 && rank > priority);
                let category = rank != priority
                    && category_can_yield
                    && (rank > priority || incoming_under_share);
                let owner = rank == priority && owner_count > incoming_count + 1;
                let other_file = !same_file
                    && (file_load > incoming_load || (missing_priority && rank > priority));
                if other_file || (same_file && (category || owner)) {
                    candidates.push((
                        (
                            !same_file,
                            file_load,
                            category_can_yield,
                            rank,
                            owner_count,
                            row.estimated_bytes,
                        ),
                        path.as_str(),
                        index,
                    ));
                }
            }
        }
        // 优先回收过度占用的其它文件，再收回同文件低优先级/重复调用者的候选。
        candidates.sort_by(|left, right| {
            right
                .0
                .cmp(&left.0)
                .then_with(|| left.1.cmp(right.1))
                .then_with(|| left.2.cmp(&right.2))
        });
        let mut removals = BTreeMap::<String, Vec<usize>>::new();
        let mut released_bytes = 0usize;
        let mut released_count = 0usize;
        let mut remaining_categories = pool.category_counts;
        for (_, path, index) in candidates {
            let row = &pool.files[path].rows[index];
            let rank = relation_priority(row.kind);
            // 文件公平不能让低优先级新项清空更高优先级类别；按整个回收计划累计判断。
            if rank < priority && remaining_categories[rank as usize] <= 1 {
                continue;
            }
            remaining_categories[rank as usize] -= 1;
            released_bytes += row.estimated_bytes;
            released_count += 1;
            removals.entry(path.to_owned()).or_default().push(index);
            if pool.fits(released_bytes, released_count, size) {
                break;
            }
        }
        if !pool.fits(released_bytes, released_count, size) {
            return 1;
        }
        // 先证明回收计划足以容纳整个新候选，再一次性修改池与双账本。
        for (path, mut indices) in removals {
            indices.sort_unstable_by(|left, right| right.cmp(left));
            let file = pool.files.get_mut(&path).expect("planned file");
            for index in indices {
                let removed = file.remove(index);
                pool.bytes -= removed.estimated_bytes;
                pool.count -= 1;
                pool.category_counts[relation_priority(removed.kind) as usize] -= 1;
            }
        }
        pool.append(incoming, soft_bytes, soft_count);
        released_count
    }
    fn equivalent(actual: &Pool, reference: &Pool) {
        consistent(actual);
        consistent(reference);
        assert_eq!(
            (actual.bytes, actual.count, actual.category_counts),
            (reference.bytes, reference.count, reference.category_counts)
        );
        assert_eq!(
            actual.files.keys().collect::<Vec<_>>(),
            reference.files.keys().collect::<Vec<_>>()
        );
        for (path, file) in &actual.files {
            let expected = &reference.files[path];
            assert_eq!(
                (file.bytes, file.soft_bytes, file.soft_count),
                (expected.bytes, expected.soft_bytes, expected.soft_count)
            );
            assert_eq!(
                file.rows
                    .iter()
                    .map(|row| (&row.from, row.kind, &row.path, row.estimated_bytes))
                    .collect::<Vec<_>>(),
                expected
                    .rows
                    .iter()
                    .map(|row| (&row.from, row.kind, &row.path, row.estimated_bytes))
                    .collect::<Vec<_>>()
            );
        }
    }

    #[test]
    fn budget_pool_heap_matches_reference_for_seeded_mixed_loads() {
        let kinds = ["calls", "implements", "uses-type", "references"];
        for (byte_limit, count_limit) in [
            (0, 8),
            (1000, 0),
            (200, 2),
            (1500, 40),
            (12_000, 7),
            (48_000, 160),
        ] {
            let mut actual = Pool::new(byte_limit, count_limit);
            let mut reference = Pool::new(byte_limit, count_limit);
            let mut seed = 0x89b6_78c2_71a5_3d09_u64;
            for step in 0..1200 {
                let mut random = || {
                    seed ^= seed << 13;
                    seed ^= seed >> 7;
                    seed ^= seed << 17;
                    seed
                };
                let file = format!(
                    "file-{:02}",
                    if step % 121 < 40 { 0 } else { random() % 11 }
                );
                let owner = format!("owner-{:02}", random() % 17);
                let kind = kinds[(random() % 4) as usize];
                let size = if step % 37 == 0 {
                    byte_limit + 1
                } else {
                    (random() % 2400) as usize
                };
                let soft_bytes = (random() % 8000) as usize;
                let soft_count = (random() % 23) as usize;
                let mut first = row(&file, &owner, kind, size);
                let mut second = row(&file, &owner, kind, size);
                first.path = vec![format!("unique-occurrence-{step}")];
                second.path = first.path.clone();
                let dropped = actual.push(first, soft_bytes, soft_count);
                let expected = reference_push(&mut reference, second, soft_bytes, soft_count);
                assert_eq!(
                    dropped, expected,
                    "budget={byte_limit}/{count_limit}, step={step}"
                );
                equivalent(&actual, &reference);
                if step == 399 {
                    actual.clear();
                    reference.clear();
                    equivalent(&actual, &reference);
                } else if step == 799 {
                    let first = actual.take();
                    let second = reference.take();
                    assert_eq!(
                        first.keys().collect::<Vec<_>>(),
                        second.keys().collect::<Vec<_>>()
                    );
                    for (path, rows) in &first {
                        assert_eq!(
                            rows.iter().map(|row| &row.path).collect::<Vec<_>>(),
                            second[path].iter().map(|row| &row.path).collect::<Vec<_>>()
                        );
                    }
                    equivalent(&actual, &reference);
                }
            }
        }
    }

    #[test]
    fn budget_pool_heap_preserves_file_and_row_tiebreaks() {
        let mut pool = Pool::new(400, 4);
        for (file, token) in [("b", "b0"), ("a", "a0"), ("b", "b1"), ("a", "a1")] {
            let mut item = row(file, "same-owner", "calls", 100);
            item.path = vec![token.into()];
            pool.push(item, 100, 1);
        }
        pool.push(row("c", "new-owner", "calls", 100), 100, 1);
        assert_eq!(pool.files["a"].rows[0].path, ["a1"]);
        assert_eq!(pool.files["b"].rows.len(), 2);
        consistent(&pool);

        let mut same = Pool::new(300, 3);
        for token in ["first", "second", "third"] {
            let mut item = row("a", "noisy-owner", "calls", 100);
            item.path = vec![token.into()];
            same.push(item, 100, 1);
        }
        same.push(row("a", "quiet-owner", "calls", 100), 100, 1);
        assert_eq!(same.files["a"].rows[0].path, ["second"]);
        assert_eq!(same.files["a"].rows[1].path, ["third"]);
        assert!(!same.files["a"].rows.iter().any(|row| row.path == ["first"]));
        consistent(&same);
    }

    #[test]
    fn budget_pool_borrows_unused_shares_and_rejects_oversized_atoms() {
        let mut pool = Pool::new(100, 4);
        assert_eq!(pool.push(row("a", "caller", "calls", 60), 1, 1), 0);
        assert_eq!(pool.push(row("b", "caller", "calls", 101), 1, 1), 1);
        assert_eq!(pool.count, 1);
        assert_eq!(pool.bytes, 60);
        consistent(&pool);
    }
    #[test]
    fn budget_pool_calls_replace_atomic_reference_floors_and_multiple_smaller_rows() {
        let mut pool = Pool::new(160, 2);
        pool.push(row("a", "use1", "references", 80), 1, 1);
        pool.push(row("a", "use2", "uses-type", 80), 1, 1);
        assert_eq!(pool.push(row("a", "caller", "calls", 120), 1, 1), 2);
        assert_eq!(pool.files["a"].rows[0].kind, "calls");
        assert_eq!(pool.count, 1);
        consistent(&pool);
        let mut one = Pool::new(100, 1);
        one.push(row("a", "use", "references", 100), 1, 1);
        assert_eq!(one.push(row("a", "caller", "calls", 100), 1, 1), 1);
        assert_eq!(one.files["a"].rows[0].kind, "calls");
        consistent(&one);
    }
    #[test]
    fn budget_pool_variable_atoms_cannot_lock_out_first_call() {
        let mut pool = Pool::new(15_000, 10);
        for size in [3000, 1000, 1000] {
            pool.push(row("a", "imports", "references", size), 15_000, 10);
        }
        pool.push(row("a", "type", "uses-type", 5000), 15_000, 10);
        pool.push(row("a", "implementation", "implements", 5000), 15_000, 10);
        pool.push(row("a", "caller", "calls", 5000), 15_000, 10);
        assert!(pool.files["a"].rows.iter().any(|row| row.kind == "calls"));
        consistent(&pool);
    }

    #[test]
    fn budget_pool_late_file_and_owner_reclaim_shared_capacity() {
        let mut pool = Pool::new(400, 4);
        for _ in 0..4 {
            pool.push(row("early", "noisy", "calls", 100), 100, 1);
        }
        pool.push(row("late", "quiet", "calls", 120), 100, 1);
        assert!(
            pool.files["late"]
                .rows
                .iter()
                .any(|row| row.from == "quiet")
        );
        pool.push(row("early", "late-owner", "calls", 100), 100, 1);
        assert!(
            pool.files["early"]
                .rows
                .iter()
                .any(|row| row.from == "late-owner")
        );
        consistent(&pool);
        let drained = pool.take();
        assert!(!drained.is_empty());
        assert_eq!((pool.count, pool.bytes), (0, 0));
        pool.push(row("new", "next-pass", "calls", 400), 1, 1);
        consistent(&pool);
        pool.clear();
        assert_eq!((pool.count, pool.bytes), (0, 0));
    }
    #[test]
    fn budget_pool_cross_file_reclaims_surplus_before_last_relation_categories() {
        let mut pool = Pool::new(1000, 10);
        for _ in 0..7 {
            pool.push(row("early", "noisy", "calls", 100), 100, 1);
        }
        for kind in ["references", "uses-type", "implements"] {
            pool.push(row("early", "typed", kind, 100), 100, 1);
        }
        pool.push(row("late", "quiet", "calls", 100), 100, 1);
        for kind in ["references", "uses-type", "implements"] {
            assert!(pool.files["early"].rows.iter().any(|row| row.kind == kind));
        }
        assert!(
            pool.files["late"]
                .rows
                .iter()
                .any(|row| row.kind == "calls")
        );
        consistent(&pool);
    }

    #[test]
    fn budget_pool_late_references_cannot_erase_global_last_call() {
        let mut pool = Pool::new(10_000, 10);
        pool.push(row("a", "caller", "calls", 5000), 1000, 10);
        for _ in 0..5 {
            pool.push(row("b", "imports", "references", 1000), 1000, 10);
        }
        pool.push(row("c", "imports", "references", 1000), 1000, 10);
        pool.push(row("d", "imports", "references", 1000), 1000, 10);
        assert_eq!(pool.category_counts[0], 1);
        consistent(&pool);
    }

    #[test]
    fn budget_pool_multi_victim_plan_cannot_erase_all_calls() {
        let mut pool = Pool::new(10_000, 10);
        for _ in 0..2 {
            pool.push(row("a", "caller", "calls", 3000), 1000, 10);
        }
        pool.push(row("b", "imports", "references", 4000), 1000, 10);
        assert_eq!(
            pool.push(row("c", "imports", "references", 5000), 1000, 10),
            1
        );
        assert_eq!(pool.category_counts[0], 2);
        assert_eq!(pool.bytes, 10_000);
        consistent(&pool);
    }

    #[test]
    fn budget_pool_first_call_can_replace_balanced_files_of_lower_priority() {
        let mut pool = Pool::new(400, 4);
        for file in ["a", "b", "c", "d"] {
            pool.push(row(file, "imports", "references", 100), 100, 1);
        }
        pool.push(row("e", "caller", "calls", 100), 100, 1);
        assert_eq!(pool.category_counts[0], 1);
        consistent(&pool);
    }

    #[test]
    fn budget_pool_failed_replacement_does_not_partially_remove_rows() {
        let mut pool = Pool::new(200, 2);
        pool.push(row("a", "owner", "calls", 100), 100, 1);
        pool.push(row("b", "owner", "calls", 100), 100, 1);
        assert_eq!(pool.push(row("a", "owner", "references", 150), 100, 1), 1);
        assert_eq!(pool.count, 2);
        assert!(pool.files.values().all(|file| file.rows[0].kind == "calls"));
        consistent(&pool);
    }
}
