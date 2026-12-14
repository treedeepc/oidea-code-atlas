//! Shared JVM source resolution after every language has emitted declarations.
//! Retains only bounded name/range facts; no AST or classpath execution is retained.
use super::{Engine, Focus, script::ScriptAnalysis};
use crate::model::*;
use std::collections::BTreeMap;
use std::ops::Range;

#[derive(Clone, Copy)]
pub(super) enum MemberKind {
    Callable,
    Field,
    Any,
}

#[derive(Clone)]
pub(super) struct MemberTarget {
    pub name: String,
    pub arity: Option<usize>,
    pub kind: MemberKind,
    /// A class-name receiver requires an explicitly static declaration.
    pub static_only: bool,
}

pub(super) struct PendingRelation {
    pub from: String,
    pub path: String,
    pub package_id: String,
    /// Ordered resolution tiers. Names within one tier must resolve unambiguously.
    /// For a top-level function this is its declared package namespace.
    pub type_candidates: Vec<Vec<String>>,
    pub member: Option<MemberTarget>,
    pub kind: &'static str,
    pub span: Range<usize>,
}

pub(super) struct MemberDeclaration {
    id: String,
    min_arity: usize,
    arity: usize,
    varargs: bool,
}

pub(super) fn register_member(engine: &mut Engine<'_>, id: &str, arity: usize, varargs: bool) {
    register_callable(
        engine,
        id,
        arity.saturating_sub(usize::from(varargs)),
        arity,
        varargs,
    );
}

pub(super) fn register_callable(
    engine: &mut Engine<'_>,
    id: &str,
    min_arity: usize,
    arity: usize,
    varargs: bool,
) {
    if engine.node_ids.contains(id) && engine.jvm_members.len() < engine.input.config.max_nodes {
        engine.jvm_members.push(MemberDeclaration {
            id: id.into(),
            min_arity: min_arity.min(arity),
            arity,
            varargs,
        });
    }
}

pub(super) fn enqueue(engine: &mut Engine<'_>, mut pending: PendingRelation) {
    if engine.is_batch_context(&pending.path) || !engine.node_ids.contains(&pending.from) {
        return;
    }
    let Some(file) = engine.files.get(&pending.path) else {
        return;
    };
    if file.text.get(pending.span.clone()).is_none() {
        return;
    }
    let range = file.range(pending.span.clone());
    if !engine.accepts_relation_at(
            &pending.from,
            pending.kind,
            &pending.path,
            &range,
        )
        // Kotlin's colon syntax is normalized once the target kind is known.
        // Admit either possible origin partition so final-kind filtering cannot
        // lose a relation from every page.
        && !(pending.kind == "implements"
            && crate::language::language_id(&pending.path) == Some("kotlin")
            && engine.accepts_relation_at(&pending.from, "extends", &pending.path, &range))
    {
        return;
    }
    let mut count = 0usize;
    let mut names_bytes = 0usize;
    let mut valid = true;
    pending.type_candidates.retain_mut(|tier| {
        tier.sort();
        tier.dedup();
        for name in tier.iter() {
            count += 1;
            names_bytes += name.len();
            valid &= count <= 64 && name.len() <= 1024;
        }
        !tier.is_empty()
    });
    if pending.type_candidates.is_empty() {
        return;
    }
    if !valid || pending.type_candidates.len() > 8 {
        engine.graph.coverage.truncated = true;
        engine.limitation("jvm-pending-limit: a relation exceeded 8 resolution tiers / 64 qualified names; omitted names remain unknown");
        return;
    }
    let bytes = pending.from.len()
        + pending.path.len()
        + pending.package_id.len()
        + names_bytes
        + pending
            .member
            .as_ref()
            .map_or(0, |member| member.name.len())
        + 256;
    if engine
        .jvm_pending
        .len()
        .saturating_add(engine.graph.edges.len())
        >= engine.input.config.max_edges
        || engine.jvm_pending_bytes.saturating_add(bytes) > engine.input.config.max_edge_bytes
    {
        engine.graph.coverage.truncated = true;
        engine.limitation(
            "jvm-pending-limit: shared JVM relation names exceeded the bounded count/byte window",
        );
        return;
    }
    engine.jvm_pending_bytes += bytes;
    engine.jvm_pending.push(pending);
}

#[derive(Clone)]
struct TypeIdentity {
    id: String,
    kind: String,
    package: String,
}
struct MemberIdentity {
    id: String,
    parent: Option<String>,
    package: String,
    arity: Option<(usize, usize, bool)>,
    kotlin: bool,
    is_static: bool,
}

fn unique_types<'a>(types: &'a [TypeIdentity], package: &str) -> Vec<&'a TypeIdentity> {
    let local: Vec<_> = types.iter().filter(|ty| ty.package == package).collect();
    if local.is_empty() {
        types.iter().collect()
    } else {
        local
    }
}

/// Resolve all known JVM candidates once. Java submits only unresolved relationships;
/// Kotlin and Groovy may also submit their own typed syntax candidates here.
pub(super) fn resolve(engine: &mut Engine<'_>, focus: Option<Focus<'_>>) -> ScriptAnalysis {
    let pending = std::mem::take(&mut engine.jvm_pending);
    engine.jvm_pending_bytes = 0;
    let declarations = std::mem::take(&mut engine.jvm_members);
    let arities: BTreeMap<_, _> = declarations
        .into_iter()
        .map(|member| (member.id, (member.min_arity, member.arity, member.varargs)))
        .collect();
    let mut types: BTreeMap<String, Vec<TypeIdentity>> = BTreeMap::new();
    let mut type_names = BTreeMap::new();
    let mut type_kinds = BTreeMap::new();
    let mut source_packages = BTreeMap::new();
    for node in &engine.graph.nodes {
        if !node
            .source
            .as_ref()
            .is_some_and(|source| crate::language::is_jvm_path(&source.path))
        {
            continue;
        }
        if let Some(source) = &node.source {
            source_packages
                .entry(source.path.clone())
                .or_insert_with(|| source.package.clone());
        }
        if matches!(
            node.kind.as_str(),
            "class" | "interface" | "trait" | "enum" | "record" | "annotation" | "object"
        ) {
            types
                .entry(node.qualified_name.clone())
                .or_default()
                .push(TypeIdentity {
                    id: node.id.clone(),
                    kind: node.kind.clone(),
                    package: node.package_id.clone(),
                });
            type_names.insert(node.id.clone(), node.qualified_name.clone());
            type_kinds.insert(node.id.clone(), node.kind.clone());
        }
    }
    let mut members: BTreeMap<(String, String), Vec<MemberIdentity>> = BTreeMap::new();
    for node in &engine.graph.nodes {
        if !node
            .source
            .as_ref()
            .is_some_and(|source| crate::language::is_jvm_path(&source.path))
        {
            continue;
        }
        let callable = matches!(node.kind.as_str(), "method" | "function" | "constructor");
        let field = matches!(node.kind.as_str(), "field" | "property" | "constant");
        if !callable && !field {
            continue;
        }
        let owner = node
            .parent_id
            .as_ref()
            .and_then(|id| type_names.get(id))
            .cloned()
            .or_else(|| {
                (node.kind == "function")
                    .then(|| {
                        node.qualified_name
                            .split_once("::")
                            .map(|(namespace, _)| namespace.to_owned())
                    })
                    .flatten()
            });
        let Some(owner) = owner else {
            continue;
        };
        let arity = arities.get(&node.id).copied();
        // Without parser-supplied parameter facts a callable cannot be bound by argument count.
        if callable && arity.is_none() {
            continue;
        }
        let name = if node.kind == "constructor" {
            "<init>".into()
        } else {
            node.name.clone()
        };
        members
            .entry((owner, name))
            .or_default()
            .push(MemberIdentity {
                id: node.id.clone(),
                parent: node.parent_id.clone(),
                package: node.package_id.clone(),
                arity,
                kotlin: node.source.as_ref().is_some_and(|source| {
                    matches!(crate::language::language_id(&source.path), Some("kotlin"))
                }),
                is_static: node
                    .conditions
                    .iter()
                    .any(|condition| condition == "static"),
            });
    }
    let mut result = ScriptAnalysis::default();
    let mut unresolved = 0usize;
    for pending in pending {
        let caller_kotlin = crate::language::language_id(&pending.path) == Some("kotlin");
        let mut resolved: Option<(String, Option<String>)> = None;
        for tier in &pending.type_candidates {
            let mut candidates: BTreeMap<String, Option<String>> = BTreeMap::new();
            let mut tier_has_owner = false;
            let mut ambiguous_type = false;
            for name in tier {
                let available = types
                    .get(name)
                    .map(|found| unique_types(found, &pending.package_id))
                    .unwrap_or_default();
                if !available.is_empty() {
                    tier_has_owner = true;
                }
                if available.len() > 1 {
                    ambiguous_type = true;
                    continue;
                }
                if let Some(member) = &pending.member {
                    let possible = members.get(&(name.clone(), member.name.clone()));
                    if let Some(possible) = possible {
                        let preferred: Vec<_> = possible
                            .iter()
                            .filter(|candidate| candidate.package == pending.package_id)
                            .collect();
                        let pool: Vec<_> = if preferred.is_empty() {
                            possible.iter().collect()
                        } else {
                            preferred
                        };
                        for candidate in pool {
                            if match member.kind {
                                MemberKind::Callable => candidate.arity.is_none(),
                                MemberKind::Field => candidate.arity.is_some(),
                                MemberKind::Any => false,
                            } {
                                continue;
                            }
                            if let Some(ty) = available.first()
                                && candidate.parent.as_deref() != Some(ty.id.as_str())
                            {
                                continue;
                            }
                            // No declared type means only package-owned top-level functions are admissible.
                            if available.is_empty()
                                && candidate
                                    .parent
                                    .as_ref()
                                    .is_some_and(|parent| type_names.contains_key(parent))
                            {
                                continue;
                            }
                            // Kotlin source-level package functions are not evidence of a
                            // particular generated JVM facade callable from Java or Groovy.
                            if available.is_empty() && !caller_kotlin {
                                continue;
                            }
                            if member.static_only
                                && !available.is_empty()
                                && !candidate.is_static
                                && !(caller_kotlin
                                    && available.first().is_some_and(|ty| ty.kind == "object"))
                            {
                                continue;
                            }
                            tier_has_owner = true;
                            let matches = match (member.arity, candidate.arity) {
                                (Some(argc), Some((min, max, varargs))) => {
                                    // Kotlin default arguments are a language feature, not proof
                                    // of generated Java-callable overloads.
                                    let min = if candidate.kotlin && !caller_kotlin {
                                        max.saturating_sub(usize::from(varargs))
                                    } else {
                                        min
                                    };
                                    argc >= min && (varargs || argc <= max)
                                }
                                (None, _) => true,
                                _ => false,
                            };
                            if matches {
                                candidates.insert(candidate.id.clone(), None);
                            }
                        }
                    }
                } else {
                    for ty in available {
                        candidates.insert(ty.id.clone(), Some(ty.kind.clone()));
                    }
                }
            }
            if ambiguous_type {
                break;
            }
            if candidates.len() == 1 {
                resolved = candidates.into_iter().next();
                break;
            }
            if candidates.len() > 1 || tier_has_owner {
                break;
            }
        }
        let Some((to, target_kind)) = resolved else {
            unresolved += 1;
            continue;
        };
        let Some(file) = engine.files.get(&pending.path) else {
            continue;
        };
        let Some(package) = source_packages.get(&pending.path) else {
            continue;
        };
        let kind = if caller_kotlin
            && pending.kind == "implements"
            && target_kind.as_deref().is_some_and(|kind| {
                !matches!(kind, "interface" | "trait")
                    || type_kinds
                        .get(&pending.from)
                        .is_some_and(|from| from == "interface")
            }) {
            "extends"
        } else {
            pending.kind
        };
        if pending.from == to && kind != "calls" {
            continue;
        }
        let source = engine.relation_anchor(file, package, &pending.from, kind, pending.span);
        let edge = GraphEdge {
            from: pending.from.clone(), to: to.clone(), kind: kind.into(), confidence: "candidate".into(),
            evidence: "JVM source candidate: explicit package/import/receiver type and unique declared member/arity; no compiler classpath or dynamic dispatch".into(),
            source: Some(source), ..Default::default()
        };
        // add_edge applies the same identity, partition, context and graph budgets as every language.
        let before = engine.graph.edges.len();
        if engine.add_edge(edge) && focus.is_some_and(|focus| focus.contains(&pending.path)) {
            result.protected_nodes.insert(pending.from);
            result.protected_nodes.insert(to);
            result.protected_edges.extend(
                engine.graph.edges[before..]
                    .iter()
                    .map(|edge| edge.id.clone()),
            );
        }
    }
    if unresolved > 0 {
        engine.limitation(format!("jvm-reference-unresolved: {unresolved} typed source candidates remain external or ambiguous; no leaf-name/global matching was used"));
    }
    loop {
        let before = result.protected_nodes.len();
        for node in &engine.graph.nodes {
            if result.protected_nodes.contains(&node.id)
                && let Some(parent) = &node.parent_id
            {
                result.protected_nodes.insert(parent.clone());
            }
        }
        if before == result.protected_nodes.len() {
            break;
        }
    }
    result
}
