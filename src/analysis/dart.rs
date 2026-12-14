//! Dart CST declarations and conservative supplied-source relationship candidates.
use super::{
    Engine, Focus,
    php::common::{Flavor, analyze},
    script::ScriptAnalysis,
};
use std::collections::BTreeSet;
pub(in crate::analysis) mod family;

pub(super) fn analyze_sources(
    engine: &mut Engine<'_>,
    focus: Option<Focus<'_>>,
) -> Result<ScriptAnalysis, String> {
    analyze(engine, focus, Flavor::Dart, family::extract)
}
pub(crate) fn dependency_paths(path: &str, text: &str, known: &BTreeSet<String>) -> Vec<String> {
    family::dependencies(path, text, known, Flavor::Dart)
}
