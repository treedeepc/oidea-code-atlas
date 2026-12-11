//! 候选池共享空闲容量；文件配额只决定满载后的公平回收，不阻断原子候选。
use super::{Pending, relation_priority};
use std::collections::BTreeMap;

#[derive(Default)]
struct FileRows {
    rows: Vec<Pending>,
    bytes: usize,
    soft_bytes: usize,
    soft_count: usize,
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
        let mut remaining_categories = self.category_counts;
        for (_, path, index) in candidates {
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
        if !self.fits(released_bytes, released_count, size) {
            return 1;
        }
        // 先证明回收计划足以容纳整个新候选，再一次性修改池与双账本。
        for (path, mut indices) in removals {
            indices.sort_unstable_by(|left, right| right.cmp(left));
            let file = self.files.get_mut(&path).expect("planned file");
            for index in indices {
                let removed = file.rows.remove(index);
                file.bytes -= removed.estimated_bytes;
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
        assert!(pool.bytes <= pool.byte_limit && pool.count <= pool.count_limit);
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
