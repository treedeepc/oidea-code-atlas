//! Advisory batch sizing from the graph that was actually committed.
//! Hard input/output admission checks remain authoritative; estimates never enlarge them.
use crate::{analysis::json_bytes, model::Graph};

pub(super) const MAX_TARGETS: usize = 32;
pub(super) const INITIAL_TARGETS: usize = 8;
const GROW_AFTER: usize = 4;
const SCALE: usize = 1000;
// A successful batch is useful evidence: retain it across a wide occupancy band.
// Growth at 55% leaves room for a 1.5x step; only >95% pressure requests a shrink.
// The separate 85% destination prevents a near-boundary batch from ratcheting down.
const GROW_BELOW: usize = 550;
const SHRINK_ABOVE: usize = 950;
const TARGET_PRESSURE: usize = 850;

/// The tightest measured output budget, in thousandths of its configured limit.
/// Counts and serialized bytes are both needed: equally sized files can emit very different graphs.
#[derive(Clone, Copy, Debug)]
pub(super) struct BatchPressure {
    permille: usize,
}

impl BatchPressure {
    pub(super) fn from_graph(graph: &Graph) -> Self {
        let measured = [
            Some(graph.nodes.len()),
            Some(graph.edges.len()),
            json_bytes(&graph.nodes).ok(),
            json_bytes(&graph.edges).ok(),
            json_bytes(graph).ok(),
        ];
        let limits = [
            graph.config.max_nodes,
            graph.config.max_edges,
            graph.config.max_node_bytes,
            graph.config.max_edge_bytes,
            graph.config.max_graph_bytes,
        ];
        Self {
            permille: measured
                .into_iter()
                .zip(limits)
                .map(|(used, limit)| pressure(used, limit))
                .max()
                .unwrap_or(usize::MAX),
        }
    }
}

fn pressure(used: Option<usize>, limit: usize) -> usize {
    let Some(used) = used.filter(|_| limit != 0) else {
        // Missing measurements or an invalid limit cannot justify larger batches.
        return usize::MAX;
    };
    ((used as u128 * SCALE as u128).div_ceil(limit as u128)).min(usize::MAX as u128) as usize
}

/// Choose the next requested target count after a committed batch.
/// Input planning can admit a shorter prefix; learn that size without permanently disabling growth.
/// Hysteresis preserves successful dense batches. Growth requires consecutive light
/// batches, while a near-full batch shrinks toward 15% estimated headroom.
pub(super) fn next_limit(
    current: usize,
    successes: &mut usize,
    processed: usize,
    remaining: usize,
    usage: BatchPressure,
) -> usize {
    let current = current.clamp(1, MAX_TARGETS);
    if remaining == 0 || processed == 0 || processed > current {
        *successes = 0;
        return current;
    }
    let admitted = processed.min(current);
    if admitted < current {
        *successes = 0;
    }
    let estimated = if usage.permille == 0 {
        MAX_TARGETS
    } else {
        ((admitted as u128 * TARGET_PRESSURE as u128) / usage.permille as u128)
            .clamp(1, MAX_TARGETS as u128) as usize
    };
    if usage.permille > SHRINK_ABOVE {
        *successes = 0;
        return estimated;
    }
    let grown = admitted
        .saturating_add(admitted.div_ceil(2))
        .min(estimated)
        .min(MAX_TARGETS);
    if usage.permille > GROW_BELOW || grown <= admitted {
        *successes = 0;
        return admitted;
    }
    *successes = successes.saturating_add(1).min(GROW_AFTER);
    if *successes < GROW_AFTER {
        return admitted;
    }
    *successes = 0;
    grown
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{GraphEdge, GraphNode};

    fn usage(permille: usize) -> BatchPressure {
        BatchPressure { permille }
    }

    #[test]
    fn sparse_work_recovers_a_reduced_limit_gradually() {
        let mut limit = 2;
        let mut successes = 0;
        for expected in [2, 2, 2, 3, 3, 3, 3, 5] {
            limit = next_limit(limit, &mut successes, limit, 1000, usage(200));
            assert_eq!(limit, expected);
        }
        for _ in 0..30 {
            limit = next_limit(limit, &mut successes, limit, 1000, usage(200));
        }
        assert_eq!(limit, MAX_TARGETS);
    }

    #[test]
    fn successful_dense_batches_do_not_ratchet_down() {
        let mut successes = GROW_AFTER - 1;
        for pressure in [551, 750, 820, 940, 651, 901, 781, 950, 751, 850] {
            assert_eq!(next_limit(8, &mut successes, 8, 100, usage(pressure)), 8);
            assert_eq!(successes, 0);
        }
    }

    #[test]
    fn near_full_output_shrinks_once_then_holds_with_headroom() {
        let mut successes = GROW_AFTER - 1;
        assert_eq!(next_limit(16, &mut successes, 16, 100, usage(951)), 14);
        assert_eq!(successes, 0);
        for _ in 0..12 {
            assert_eq!(next_limit(14, &mut successes, 14, 100, usage(850)), 14);
        }
        assert_eq!(successes, 0);
    }

    #[test]
    fn growth_needs_an_uninterrupted_light_streak() {
        let mut successes = 0;
        for pressure in [200, 550, 200, 551, 200, 200, 200] {
            assert_eq!(next_limit(8, &mut successes, 8, 100, usage(pressure)), 8);
        }
        assert_eq!(successes, GROW_AFTER - 1);
        assert_eq!(next_limit(8, &mut successes, 8, 100, usage(550)), 12);
        assert_eq!(successes, 0);
        // The larger successful batch remains below the shrink boundary, but is
        // no longer light enough to justify another immediate increase.
        for _ in 0..12 {
            assert_eq!(next_limit(12, &mut successes, 12, 100, usage(825)), 12);
        }
        assert_eq!(successes, 0);
    }

    #[test]
    fn rounding_a_small_growth_step_must_still_leave_headroom() {
        let mut successes = GROW_AFTER - 1;
        assert_eq!(next_limit(1, &mut successes, 1, 100, usage(550)), 1);
        assert_eq!(successes, 0);
        for _ in 1..GROW_AFTER {
            assert_eq!(next_limit(1, &mut successes, 1, 100, usage(425)), 1);
        }
        assert_eq!(next_limit(1, &mut successes, 1, 100, usage(425)), 2);
    }

    #[test]
    fn a_context_limited_prefix_can_grow_again_when_later_inputs_are_sparse() {
        let mut successes = GROW_AFTER - 1;
        let mut limit = next_limit(16, &mut successes, 4, 200, usage(100));
        assert_eq!(limit, 4);
        assert_eq!(successes, 1);
        limit = next_limit(limit, &mut successes, 4, 196, usage(100));
        assert_eq!(limit, 4);
        limit = next_limit(limit, &mut successes, 4, 192, usage(100));
        assert_eq!(limit, 4);
        limit = next_limit(limit, &mut successes, 4, 188, usage(100));
        assert_eq!(limit, 6);
    }

    #[test]
    fn a_short_final_page_does_not_change_the_learned_limit() {
        let mut successes = GROW_AFTER - 1;
        assert_eq!(next_limit(16, &mut successes, 2, 0, usage(950)), 16);
        assert_eq!(successes, 0);
    }

    #[test]
    fn missing_or_invalid_measurements_never_cause_unbounded_growth() {
        let mut successes = usize::MAX;
        for _ in 0..10 {
            assert_eq!(
                next_limit(
                    MAX_TARGETS,
                    &mut successes,
                    MAX_TARGETS,
                    100,
                    usage(usize::MAX)
                ),
                1
            );
        }
        assert_eq!(pressure(None, 100), usize::MAX);
        assert_eq!(pressure(Some(0), 0), usize::MAX);
        assert_eq!(pressure(Some(usize::MAX), 1), usize::MAX);
        assert_eq!(next_limit(0, &mut successes, 0, 100, usage(0)), 1);
        assert_eq!(
            next_limit(usize::MAX, &mut successes, 0, 100, usage(0)),
            MAX_TARGETS
        );
        assert_eq!(next_limit(4, &mut successes, 5, 100, usage(0)), 4);
    }

    #[test]
    fn byte_pressure_limits_growth_even_when_record_counts_are_small() {
        let mut graph = Graph::default();
        graph.nodes.push(GraphNode::default());
        graph.edges.push(GraphEdge {
            evidence: "x".repeat(4096),
            ..Default::default()
        });
        graph.config.max_edge_bytes = json_bytes(&graph.edges).unwrap();
        let measured = BatchPressure::from_graph(&graph);
        assert!(measured.permille >= SCALE);
        let mut successes = GROW_AFTER - 1;
        assert_eq!(next_limit(16, &mut successes, 16, 100, measured), 13);
        assert_eq!(successes, 0);
    }

    #[test]
    fn any_single_tight_output_budget_can_prevent_growth() {
        let mut graph = Graph::default();
        graph.nodes.push(GraphNode::default());
        graph.edges.push(GraphEdge::default());
        let node_bytes = json_bytes(&graph.nodes).unwrap();
        let edge_bytes = json_bytes(&graph.edges).unwrap();
        for dimension in 0..5 {
            let mut bounded = graph.clone();
            match dimension {
                0 => bounded.config.max_nodes = 1,
                1 => bounded.config.max_edges = 1,
                2 => bounded.config.max_node_bytes = node_bytes,
                3 => bounded.config.max_edge_bytes = edge_bytes,
                _ => bounded.config.max_graph_bytes = 1,
            }
            let mut successes = GROW_AFTER - 1;
            assert!(
                next_limit(
                    8,
                    &mut successes,
                    8,
                    100,
                    BatchPressure::from_graph(&bounded)
                ) < 8,
                "dimension {dimension} must constrain the scheduler"
            );
        }
    }
}
