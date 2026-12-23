//! Highlighted ranges of every file in a directory, or the time one file takes.
//! `cargo run -p ide-language --example highlight_dump -- <dir> <out.json>` writes
//! `{file: [[from, to, kind], …]}` (UTF-16 offsets); `… -- --time <file>` prints milliseconds.

use ide_language::{LanguageRegistry, Syntax};
use std::path::Path;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [a, b] = &args[..] else {
        eprintln!("usage: highlight_dump <dir> <out.json> | --time <file>");
        std::process::exit(2);
    };
    let registry = LanguageRegistry::load(None).expect("languages");
    let syntax = Syntax::new();
    let read = |p: &Path| std::fs::read_to_string(p).expect("read file").replace('\r', "");
    if a == "--time" {
        let text = read(Path::new(b));
        let lang = registry.detect(Path::new(b), text.lines().next());
        syntax.highlights(&lang, &text);
        let mut times: Vec<f64> = (0..15)
            .map(|_| {
                let t = std::time::Instant::now();
                std::hint::black_box(syntax.highlights(&lang, &text));
                t.elapsed().as_secs_f64() * 1000.0
            })
            .collect();
        times.sort_by(f64::total_cmp);
        println!("{b}: {} lines, min {:.1} ms, median {:.1} ms", text.lines().count(), times[0], times[7]);
        return;
    }
    let mut out = serde_json::Map::new();
    for entry in std::fs::read_dir(a).expect("read dir").flatten() {
        let text = read(&entry.path());
        let lang = registry.detect(&entry.path(), text.lines().next());
        let rows: Vec<serde_json::Value> = syntax
            .highlights(&lang, &text)
            .map(|h| h.data.chunks(3).map(|t| serde_json::json!([t[0], t[1], format!("{:?}", h.kinds[t[2] as usize])])).collect())
            .unwrap_or_default();
        out.insert(entry.file_name().to_string_lossy().into_owned(), rows.into());
    }
    std::fs::write(b, serde_json::Value::Object(out).to_string()).expect("write");
}
