//! `osiris_grammars.dll`: the tree-sitter grammars whose parse tables are too large to keep
//! in `osiris.exe` (tens of MB together). `ide-language` with the `split-grammars` feature
//! resolves these exports lazily; the names must match the `split!` entries in
//! `crates/ide-language/src/syntax/grammars.rs`.

macro_rules! export {
    ($($name:ident = $lang:path;)*) => {$(
        #[unsafe(no_mangle)]
        pub extern "C" fn $name() -> *const () {
            // SAFETY: the grammar crate's own `tree_sitter_*` function.
            unsafe { ($lang.into_raw())() }
        }
    )*};
}

export! {
    osiris_ts_rust = tree_sitter_rust::LANGUAGE;
    osiris_ts_typescript = tree_sitter_typescript::LANGUAGE_TYPESCRIPT;
    osiris_ts_tsx = tree_sitter_typescript::LANGUAGE_TSX;
    osiris_ts_kotlin = tree_sitter_kotlin_ng::LANGUAGE;
    osiris_ts_scala = tree_sitter_scala::LANGUAGE;
    osiris_ts_cpp = tree_sitter_cpp::LANGUAGE;
    osiris_ts_objc = tree_sitter_objc::LANGUAGE;
    osiris_ts_c_sharp = tree_sitter_c_sharp::LANGUAGE;
    osiris_ts_swift = tree_sitter_swift::LANGUAGE;
    osiris_ts_ruby = tree_sitter_ruby::LANGUAGE;
    osiris_ts_php = tree_sitter_php::LANGUAGE_PHP;
    osiris_ts_dart = tree_sitter_dart::LANGUAGE;
    osiris_ts_zig = tree_sitter_zig::LANGUAGE;
    osiris_ts_odin = tree_sitter_odin::LANGUAGE;
    osiris_ts_elixir = tree_sitter_elixir::LANGUAGE;
    osiris_ts_haskell = tree_sitter_haskell::LANGUAGE;
    osiris_ts_ocaml = tree_sitter_ocaml::LANGUAGE_OCAML;
    osiris_ts_ocaml_interface = tree_sitter_ocaml::LANGUAGE_OCAML_INTERFACE;
    osiris_ts_fsharp = tree_sitter_fsharp::LANGUAGE_FSHARP;
    osiris_ts_fsharp_signature = tree_sitter_fsharp::LANGUAGE_SIGNATURE;
    osiris_ts_bash = tree_sitter_bash::LANGUAGE;
}
