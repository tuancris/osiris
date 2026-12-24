//! Python names, strings and docstrings coloured as PyCharm does: what a name is follows from where
//! it stands, which a highlight query cannot tell.

use super::highlight::{NONE, SyntaxHighlightKind as K, fill};
use super::web::walk;
use std::collections::HashSet;
use tree_sitter::{Node, Tree};

/// Built-in functions, types and exceptions.
const BUILTINS: &str = " abs aiter all anext any ascii bin bool breakpoint bytearray bytes callable chr classmethod \
    compile complex delattr dict dir divmod enumerate eval exec filter float format frozenset getattr globals hasattr hash help \
    hex id input int isinstance issubclass iter len list locals map max memoryview min next object oct open ord pow print \
    property range repr reversed round set setattr slice sorted staticmethod str sum super tuple type vars zip \
    NotImplemented Ellipsis BaseException Exception ArithmeticError AssertionError AttributeError BlockingIOError BufferError \
    ConnectionError DeprecationWarning EOFError FileExistsError FileNotFoundError FloatingPointError GeneratorExit IOError \
    ImportError IndentationError IndexError InterruptedError IsADirectoryError KeyError KeyboardInterrupt LookupError \
    MemoryError ModuleNotFoundError NameError NotADirectoryError NotImplementedError OSError OverflowError PermissionError \
    ProcessLookupError RecursionError ReferenceError RuntimeError RuntimeWarning StopAsyncIteration StopIteration SyntaxError \
    SystemError SystemExit TimeoutError TypeError UnboundLocalError UnicodeDecodeError UnicodeEncodeError UnicodeError \
    UserWarning ValueError Warning ZeroDivisionError ";

fn builtin(name: &str) -> bool {
    BUILTINS.split_ascii_whitespace().any(|b| b == name)
}

fn dunder(name: &str) -> bool {
    name.len() > 4 && name.starts_with("__") && name.ends_with("__")
}

/// `MAX_SIZE`, `_CACHE`.
fn constant(name: &str) -> bool {
    let s = name.trim_start_matches('_');
    s.starts_with(|c: char| c.is_ascii_uppercase()) && s.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
}

/// The nearest function or class around `n`, or the module.
fn scope(n: Node<'_>) -> &'static str {
    let mut up = n.parent();
    while let Some(p) = up {
        match p.kind() {
            "function_definition" | "lambda" => return "function",
            "class_definition" => return "class",
            _ => up = p.parent(),
        }
    }
    "module"
}

/// Whether the string is the first statement of a module, class or function.
fn docstring(n: Node<'_>) -> bool {
    let Some(statement) = n.parent().filter(|p| p.kind() == "expression_statement" && p.named_child_count() == 1) else { return false };
    let Some(owner) = statement.parent() else { return false };
    let mut c = owner.walk();
    let first = owner.named_children(&mut c).find(|s| s.kind() != "comment");
    first == Some(statement)
        && match owner.kind() {
            "module" => true,
            "block" => owner.parent().is_some_and(|p| matches!(p.kind(), "function_definition" | "class_definition")),
            _ => false,
        }
}

/// The names an assignment target binds, attributes and subscripts left out.
fn targets<'t>(n: Node<'t>, out: &mut Vec<Node<'t>>) {
    match n.kind() {
        "identifier" => out.push(n),
        "pattern_list" | "tuple_pattern" | "list_pattern" | "list_splat_pattern" | "as_pattern_target" => {
            let mut c = n.walk();
            for k in n.named_children(&mut c) {
                targets(k, out);
            }
        }
        _ => {}
    }
}

pub(super) fn paint(tree: &Tree, text: &str, out: &mut [u8]) {
    let mut bound: Vec<Node<'_>> = Vec::new();
    // Names the file gives a meaning of its own (`id`, `type` as a parameter) are no built-ins.
    let mut shadowed: HashSet<&str> = HashSet::new();
    walk(tree.root_node(), &mut |n| {
        match n.kind() {
            "assignment" | "augmented_assignment" | "for_statement" | "for_in_clause" => {
                if let Some(left) = n.child_by_field_name("left") {
                    targets(left, &mut bound);
                }
            }
            "parameters" | "lambda_parameters" => {
                let mut c = n.walk();
                for p in n.named_children(&mut c) {
                    let name = p.child_by_field_name("name").or_else(|| if p.kind() == "identifier" { Some(p) } else { p.named_child(0) });
                    if let Some(name) = name.filter(|n| n.kind() == "identifier") {
                        shadowed.insert(&text[name.byte_range()]);
                    }
                }
            }
            _ => {}
        }
        true
    });
    let mut constants: HashSet<&str> = HashSet::new();
    let mut fields: HashSet<usize> = HashSet::new();
    for n in bound {
        let name = &text[n.byte_range()];
        shadowed.insert(name);
        match scope(n) {
            _ if constant(name) => {
                constants.insert(name);
            }
            "class" => {
                fields.insert(n.start_byte());
            }
            _ => {}
        }
    }

    walk(tree.root_node(), &mut |n| {
        match n.kind() {
            "string" => {
                let first = n.child(0).map(|c| &text[c.byte_range()]).unwrap_or("");
                let prefixed = first.contains(['f', 'F', 'b', 'B', 't', 'T']);
                fill(out, n.start_byte(), n.end_byte(), if docstring(n) { K::Docstring } else if prefixed { K::PrefixedString } else { K::String });
            }
            "escape_sequence" => fill(out, n.start_byte(), n.end_byte(), K::Escape),
            // Code in an f-string: the query's colours were painted over with the string's.
            "interpolation" => {
                out[n.byte_range()].fill(NONE);
                fill(out, n.start_byte(), n.start_byte() + 1, K::Escape);
                fill(out, n.end_byte() - 1, n.end_byte(), K::Escape);
            }
            "integer" | "float" => fill(out, n.start_byte(), n.end_byte(), K::Number),
            "and" | "or" | "not" | "in" | "is" | "is not" | "not in" | "none" | "true" | "false" | "if" | "else" | "for" | "lambda"
            | "await" | "async" => {
                fill(out, n.start_byte(), n.end_byte(), K::Keyword)
            }
            "decorator" => {
                // `@name` up to the arguments of a call.
                let end = n.named_child(0).map_or(n.end_byte(), |e| e.child_by_field_name("function").unwrap_or(e).end_byte());
                fill(out, n.start_byte(), end, K::Attribute);
                let mut c = n.walk();
                let args: Vec<_> = n.named_children(&mut c).filter_map(|e| e.child_by_field_name("arguments")).collect();
                for a in args {
                    walk(a, &mut |k| name(k, text, &shadowed, &constants, &fields, out));
                }
                return false;
            }
            _ => return name(n, text, &shadowed, &constants, &fields, out),
        }
        true
    });
}

/// Colours an identifier; whether to go on into the node.
fn name(n: Node<'_>, text: &str, shadowed: &HashSet<&str>, constants: &HashSet<&str>, fields: &HashSet<usize>, out: &mut [u8]) -> bool {
    if n.kind() != "identifier" {
        // A decorator's arguments are walked on their own: their strings keep the query's colour.
        return true;
    }
    let s = &text[n.byte_range()];
    let parent = n.parent();
    let field = |f: &str| parent.and_then(|p| p.child_by_field_name(f)) == Some(n);
    let kind = match parent.map_or("", |p| p.kind()) {
        "function_definition" if field("name") => if dunder(s) { K::Predefined } else { K::Function },
        "class_definition" if field("name") => K::Type,
        "keyword_argument" if field("name") => K::KeywordArgument,
        "attribute" if field("attribute") => if dunder(s) { K::Predefined } else { K::Variable },
        _ if s == "self" || s == "cls" => K::SelfVariable,
        _ if dunder(s) => K::Predefined,
        _ if constants.contains(s) => K::Constant,
        _ if fields.contains(&n.start_byte()) => K::Property,
        _ if builtin(s) && !shadowed.contains(s) => K::Builtin,
        "call" if field("function") => K::FunctionCall,
        _ => K::Variable,
    };
    fill(out, n.start_byte(), n.end_byte(), kind);
    true
}

#[cfg(test)]
mod tests {
    use super::K;
    use crate::Syntax;
    use ide_core::LanguageId;

    fn kinds(lang: &str, text: &str) -> Vec<(String, K)> {
        let h = Syntax::new().highlights(&LanguageId::new(lang), text).expect("colours");
        h.data.chunks_exact(3).map(|t| (text[t[0] as usize..t[1] as usize].to_owned(), h.kinds[t[2] as usize])).collect()
    }

    #[test]
    fn python_names_follow_their_role() {
        let text = concat!(
            "\"\"\"Module.\"\"\"\nLIMIT = 5\n@api.depends('a')\n@dataclass\nclass Order(models.Model):\n    \"\"\"Doc.\"\"\"\n",
            "    _name = 'sale'\n    def __init__(self, type, *args):\n        self.total = len(type)\n",
            "    def confirm(self) -> bool:\n        x = f'n={self.total!r}' if not LIMIT else None\n",
            "        print(x, sep='', flush=True)\n        return self.confirm()\n",
        );
        let k = kinds("python", text);
        let has = |s: &str, kind: K| k.iter().any(|(t, x)| t == s && *x == kind);
        for (s, kind) in [
            ("\"\"\"Module.\"\"\"", K::Docstring), ("\"\"\"Doc.\"\"\"", K::Docstring), ("LIMIT", K::Constant), ("@api.depends", K::Attribute),
            ("'a'", K::String), ("@dataclass", K::Attribute), ("Order", K::Type), ("_name", K::Property), ("'sale'", K::String),
            ("__init__", K::Predefined), ("self", K::SelfVariable), ("len", K::Builtin), ("confirm", K::Function), ("bool", K::Builtin),
            ("not", K::Keyword), ("None", K::Keyword), ("True", K::Keyword), ("print", K::Builtin), ("sep", K::KeywordArgument),
            ("f'n=", K::PrefixedString), ("5", K::Number),
        ] {
            assert!(has(s, kind), "{s} should be {kind:?}: {k:?}");
        }
        assert!(!has("type", K::Builtin), "a parameter is no built-in: {k:?}");
        assert!(has("confirm", K::Variable) || has("confirm", K::FunctionCall), "a call is plain");
    }

    #[test]
    fn declared_functions_have_their_colour() {
        for (lang, text, name) in [
            ("javascript", "function run(a) { return go(a) }", "run"),
            ("javascript", "class A { run() { this.b() } }", "run"),
            ("typescript", "export async function run(a: number): Promise<void> { go(a) }", "run"),
            ("java", "class A { @Override public void run() { go(); } }", "run"),
            ("rust", "impl A { pub fn run(&self) { go() } }", "run"),
            ("go", "package a\nfunc (s *S) run() { going() }", "run"),
            ("c", "static int *run(int a) { return go(a); }", "run"),
            ("cpp", "int &run() { return go(); }", "run"),
            ("cpp", "void A::run() { go(); }", "run"),
            ("csharp", "class A { void run() { go(); } }", "run"),
            ("php", "<?php function run() { go(); }", "run"),
            ("ruby", "def run\n  go(1)\nend", "run"),
        ] {
            let k = kinds(lang, text);
            assert!(k.iter().any(|(t, x)| t == name && *x == K::Function), "{lang}: {k:?}");
            assert!(!k.iter().any(|(t, x)| t.starts_with("go") && t != "going" && *x == K::Function), "{lang} calls: {k:?}");
        }
        let k = kinds("json", "{\"a\": [true, null, \"s\"]}");
        assert!(k.contains(&("\"a\"".into(), K::Property)) && k.contains(&("true".into(), K::Keyword)) && k.contains(&("\"s\"".into(), K::String)), "{k:?}");
    }
}
