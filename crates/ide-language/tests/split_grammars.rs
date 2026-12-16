//! The `split-grammars` path exactly as release builds use it: every grammar moved to
//! `osiris_grammars.dll` loads from beside the executable, parses, and has a working
//! highlights query. Build the DLL first (`cargo build -p osiris-grammars`, same profile);
//! the test copies it next to itself.
#![cfg(all(feature = "split-grammars", windows))]

use ide_core::LanguageId;
use ide_language::Syntax;

const SPLIT: &[(&str, &str)] = &[
    ("rust", "fn main() { let x = 1; }"),
    ("typescript", "const x: number = 1;"),
    ("tsx", "const a = <div>{x}</div>;"),
    ("kotlin", "fun main() { val x = 1 }"),
    ("scala", "object A { def f = 1 }"),
    ("cpp", "int main() { return 0; }"),
    ("objc", "@interface A : NSObject\n@end"),
    ("csharp", "class A { void F() {} }"),
    ("swift", "func f() -> Int { return 1 }"),
    ("ruby", "def f\n  1\nend"),
    ("php", "<?php function f() { return 1; }"),
    ("dart", "void main() { var x = 1; }"),
    ("zig", "pub fn main() void {}"),
    ("odin", "package main\nmain :: proc() {}"),
    ("elixir", "defmodule A do\n  def f, do: 1\nend"),
    ("haskell", "main = putStrLn \"x\""),
    ("ocaml", "let f x = x + 1"),
    ("ocaml_interface", "val f : int -> int"),
    ("fsharp", "let f x = x + 1"),
    ("fsharp_signature", "namespace A\nval f : int -> int"),
    ("bash", "echo \"$HOME\""),
];

#[test]
fn split_grammars_load_from_the_dll() {
    let exe = std::env::current_exe().unwrap();
    let dir = exe.parent().unwrap();
    // The profile directory (`target/debug`, `target/release`) holds the built DLL.
    let built = dir
        .ancestors()
        .map(|d| d.join("osiris_grammars.dll"))
        .find(|p| p.exists())
        .expect("build osiris-grammars first (same profile)");
    if built.parent() != Some(dir) {
        std::fs::copy(&built, dir.join("osiris_grammars.dll")).unwrap();
    }

    let syntax = Syntax::new();
    let mut parser = tree_sitter::Parser::new();
    for &(name, src) in SPLIT {
        let lang = LanguageId::new(name);
        let (_, language) = syntax.ts_language(&lang).unwrap_or_else(|| panic!("{name}: not loaded from the DLL"));
        parser.set_language(&language).unwrap_or_else(|e| panic!("{name}: {e}"));
        let tree = parser.parse(src, None).unwrap();
        assert!(!tree.root_node().has_error(), "{name}: {}", tree.root_node().to_sexp());
        assert!(syntax.highlights(&lang, src).is_some(), "{name}: no highlights");
    }
}
