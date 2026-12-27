//! There are no packages in a page, only the program itself.
use crate::diag::Span;
use crate::lexer::Token;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

pub struct Pack { pub label: Option<String>, pub root: PathBuf, pub deps: HashMap<String, usize> }
impl Pack {
    pub fn denied(&self, _: &[Token]) -> Option<(Span, String)> { None }
    pub fn locked(&self) -> Vec<&'static str> { vec![] }
    pub fn borrowed(&self, _: &Pack) -> Option<String> { None }
}
pub struct Graph { pub packs: Vec<Pack> }
impl Graph { pub fn alone(root: &Path) -> Graph { Graph { packs: vec![Pack { label: None, root: root.to_path_buf(), deps: HashMap::new() }] } } }
