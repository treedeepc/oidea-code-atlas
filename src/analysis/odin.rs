//! Odin syntax analysis and supplied-source dependency discovery.
use super::{
    Engine, Focus,
    procedural::{self, Dialect},
    script::ScriptAnalysis,
};
use std::collections::BTreeSet;
pub(super) fn analyze_sources(
    engine: &mut Engine<'_>,
    focus: Option<Focus<'_>>,
) -> Result<ScriptAnalysis, String> {
    procedural::analyze(engine, focus, Dialect::Odin)
}
pub(crate) fn dependency_paths(path: &str, text: &str, known: &BTreeSet<String>) -> Vec<String> {
    procedural::dependency_paths(path, text, known, Dialect::Odin)
}
