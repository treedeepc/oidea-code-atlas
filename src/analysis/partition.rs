//! Deterministic relation partitions. Declarations stay available in every page;
//! candidates are filtered before their bounded queues allocate resolution context.
use crate::model::SourceRange;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RelationPartition {
    pub prefix: u32,
    pub bits: u8,
}

impl RelationPartition {
    pub fn valid(self) -> bool {
        self.bits <= 16 && (self.prefix as u64) < (1u64 << self.bits)
    }

    /// A bounded binary tree covers every relation exactly once. A pathological
    /// indivisible origin is reported instead of retrying the same page forever.
    pub fn split(self) -> Option<[Self; 2]> {
        (self.valid() && self.bits < 16).then(|| {
            [
                Self {
                    prefix: self.prefix,
                    bits: self.bits + 1,
                },
                Self {
                    prefix: self.prefix | (1 << self.bits),
                    bits: self.bits + 1,
                },
            ]
        })
    }

    pub(super) fn accepts_candidate(
        self,
        from: &str,
        kind: &str,
        path: &str,
        range: &SourceRange,
    ) -> bool {
        let candidate = Self {
            prefix: self.prefix & 255,
            bits: self.bits.min(8),
        };
        candidate.accepts(from, kind, Some((path, range)), "")
    }

    pub(super) fn accepts(
        self,
        from: &str,
        kind: &str,
        origin: Option<(&str, &SourceRange)>,
        to: &str,
    ) -> bool {
        if kind == "contains" || self.bits == 0 {
            return true;
        }
        // This is a stable scheduling key, not an identity or integrity hash.
        // Never hash snapshot/config ids: fragments keep the original source ids.
        let mut hash = 0xcbf29ce484222325u64;
        let mut feed = |bytes: &[u8]| {
            for byte in bytes {
                hash ^= u64::from(*byte);
                hash = hash.wrapping_mul(0x100000001b3);
            }
            hash ^= 0xff;
            hash = hash.wrapping_mul(0x100000001b3);
        };
        feed(from.as_bytes());
        feed(kind.as_bytes());
        if let Some((path, range)) = origin {
            feed(path.as_bytes());
            feed(&range.start.line.to_le_bytes());
            feed(&range.start.character.to_le_bytes());
            feed(&range.end.line.to_le_bytes());
            feed(&range.end.character.to_le_bytes());
            // Manifest edges have no pending candidate; fan-out shares one range.
            if matches!(
                kind,
                "exports" | "declares-dependency" | "resolves-dependency" | "locks-dependency"
            ) {
                feed(to.as_bytes());
            }
        } else {
            feed(to.as_bytes());
        }
        // Mix high bits into the low prefix so adjacent source positions spread.
        hash ^= hash >> 32;
        hash = hash.wrapping_mul(0xd6e8feb86659fd93);
        hash ^= hash >> 32;
        if self.bits > 8 {
            // Large overload/cfg fan-out at one origin can be partitioned by its
            // resolved target. The pending queue checks only the origin prefix.
            let mut target = 0xcbf29ce484222325u64;
            for byte in to.bytes() {
                target ^= u64::from(byte);
                target = target.wrapping_mul(0x100000001b3);
            }
            target ^= target >> 32;
            hash = (hash & 255) | ((target & 255) << 8);
        }
        (hash & ((1u64 << self.bits) - 1)) == u64::from(self.prefix)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Position;
    use std::collections::BTreeSet;

    fn origin(seed: u32) -> SourceRange {
        SourceRange {
            start: Position {
                line: seed,
                character: seed % 13,
            },
            end: Position {
                line: seed + 1,
                character: seed % 17,
            },
        }
    }

    #[test]
    fn one_origin_fanout_is_complete_and_early_filter_never_rejects_its_final_leaf() {
        let range = origin(37);
        let targets: Vec<_> = (0..2000)
            .map(|index| format!("resolved-target-{index}"))
            .collect();
        let mut hits = vec![0u8; targets.len()];
        let mut occupied = BTreeSet::new();
        for prefix in 0..4096 {
            let leaf = RelationPartition { prefix, bits: 12 };
            let admitted = leaf.accepts_candidate("caller", "calls", "src/lib.rs", &range);
            for (index, to) in targets.iter().enumerate() {
                if leaf.accepts("caller", "calls", Some(("src/lib.rs", &range)), to) {
                    assert!(
                        admitted,
                        "final relation was rejected by its candidate filter: {prefix}, {to}"
                    );
                    hits[index] += 1;
                    occupied.insert(prefix);
                }
            }
        }
        assert!(
            hits.iter().all(|count| *count == 1),
            "each resolved relation must occur in exactly one leaf"
        );
        assert!(
            occupied.len() > 1,
            "one origin must split its resolved targets across pages"
        );
    }

    #[test]
    fn uneven_split_leaves_cover_varied_origins_once_without_early_filter_loss() {
        let mut leaves = vec![RelationPartition::default()];
        // Retain siblings at every depth so the cover crosses the origin/target boundary.
        for _ in 0..16 {
            let [left, right] = leaves.remove(0).split().unwrap();
            leaves.insert(0, right);
            leaves.insert(0, left);
        }
        // Split more branches without requiring a uniform depth or prefix order.
        for step in 0usize..48 {
            let choices: Vec<_> = leaves
                .iter()
                .enumerate()
                .filter(|(_, leaf)| leaf.bits < 16)
                .map(|(index, _)| index)
                .collect();
            let index = choices[(step * 17 + 7) % choices.len()];
            let [left, right] = leaves.remove(index).split().unwrap();
            leaves.push(right);
            leaves.push(left);
        }
        assert!(leaves.iter().any(|leaf| leaf.bits > 8));
        assert!(leaves.iter().any(|leaf| leaf.bits < 8));
        for index in 0u32..768 {
            let from = format!("owner-{}", index % 31);
            let to = format!("target-{index}");
            let kind = [
                "calls",
                "references",
                "uses-type",
                "implements",
                "imports",
                "extends",
                "renders",
            ][index as usize % 7];
            let path = format!("src/目录{}/file{}.rs", index % 9, index % 23);
            let range = origin(index);
            let accepted: Vec<_> = leaves
                .iter()
                .filter(|leaf| leaf.accepts(&from, kind, Some((&path, &range)), &to))
                .collect();
            assert_eq!(
                accepted.len(),
                1,
                "split tree lost or duplicated relation {index}"
            );
            assert!(
                accepted[0].accepts_candidate(&from, kind, &path, &range),
                "candidate filter discarded the only final leaf for relation {index}"
            );
        }
        let range = origin(0);
        assert!(
            leaves.iter().all(|leaf| leaf.accepts(
                "parent",
                "contains",
                Some(("src/lib.rs", &range)),
                "child"
            )),
            "structural containment must remain available in every bounded page"
        );
    }

    #[test]
    fn final_only_exports_and_dependency_edges_distribute_even_with_one_source_range() {
        let range = SourceRange::default();
        for kind in [
            "exports",
            "declares-dependency",
            "resolves-dependency",
            "locks-dependency",
        ] {
            let mut occupied = BTreeSet::new();
            for index in 0..256 {
                let to = format!("destination-{index}");
                let accepted: Vec<_> = (0..16)
                    .filter(|prefix| {
                        RelationPartition {
                            prefix: *prefix,
                            bits: 4,
                        }
                        .accepts(
                            "module",
                            kind,
                            Some(("package.json", &range)),
                            &to,
                        )
                    })
                    .collect();
                assert_eq!(
                    accepted.len(),
                    1,
                    "final-only relation {kind}/{index} must have one leaf"
                );
                occupied.insert(accepted[0]);
            }
            assert!(
                occupied.len() > 1,
                "{kind} must not put every destination in one indivisible page"
            );
        }
    }
}
