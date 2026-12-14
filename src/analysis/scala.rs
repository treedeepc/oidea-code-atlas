//! Scala CST declarations and conservative supplied-source relationship candidates.
use super::dart::family;
use super::{
    Engine, Focus,
    php::common::{Flavor, analyze},
    script::ScriptAnalysis,
};
use std::collections::BTreeSet;

pub(super) fn analyze_sources(
    engine: &mut Engine<'_>,
    focus: Option<Focus<'_>>,
) -> Result<ScriptAnalysis, String> {
    analyze(engine, focus, Flavor::Scala, family::extract)
}
pub(crate) fn dependency_paths(path: &str, text: &str, known: &BTreeSet<String>) -> Vec<String> {
    family::dependencies(path, text, known, Flavor::Scala)
}
