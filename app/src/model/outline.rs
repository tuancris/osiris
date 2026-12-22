//! Tree-sitter outline of a source file: Structure and File Structure work without a language server.

use super::highlight::languages;
use super::lsp::Symbol;
use ide_core::{OutlineItem, SymbolKind};
use std::path::Path;

/// LSP SymbolKind numbers, shared with the symbols a language server sends.
fn kind(k: SymbolKind) -> u8 {
    use SymbolKind::*;
    match k {
        File => 1,
        Module => 2,
        Namespace => 3,
        Package => 4,
        Class => 5,
        Method => 6,
        Property => 7,
        Field => 8,
        Constructor => 9,
        Enum => 10,
        Interface | Trait => 11,
        Function | Macro => 12,
        Variable => 13,
        Constant => 14,
        Key => 20,
        EnumMember => 22,
        Struct => 23,
        Event => 24,
        Operator => 25,
        TypeParameter | TypeAlias => 26,
        Widget | Unknown => 13,
    }
}

fn convert(items: Vec<OutlineItem>) -> Vec<Symbol> {
    items
        .into_iter()
        .map(|i| Symbol {
            name: i.name,
            detail: i.detail.unwrap_or_default(),
            kind: kind(i.kind),
            line: i.selection_range.start.line,
            col: i.selection_range.start.col,
            end_line: i.range.end.line,
            children: convert(i.children),
        })
        .collect()
}

pub fn symbols(path: &Path, text: &str) -> Vec<Symbol> {
    let l = languages();
    convert(l.syntax.outline(&l.detect(path, text.lines().next()), text))
}

#[test]
fn python_outline_nests_methods() {
    let s = symbols(Path::new("hr.py"), "class Employee(models.Model):\n    _name = 'hr.employee'\n    def write(self, vals):\n        pass\n\ndef helper():\n    pass\n");
    let names: Vec<_> = s.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["Employee", "helper"]);
    let w = s[0].children.iter().find(|c| c.name == "write").expect("method");
    assert_eq!((w.line, w.end_line), (2, 3));
}
