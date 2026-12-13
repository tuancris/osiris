//! Platform-independent workbench model shared by the Win32 and AppKit front ends.

pub mod adapters;
pub mod dap;
pub mod editor;
pub mod lsp;
pub mod wire;
pub mod highlight;
pub mod run;
pub mod runconfig;
pub mod tree;

/// Subsequence match on a file name: prefix and consecutive hits score higher.
pub fn fuzzy_score(name: &str, q: &[char]) -> Option<i32> {
    let chars: Vec<char> = name.chars().collect();
    let mut score = 0;
    let mut qi = 0;
    let mut prev: Option<usize> = None;
    for (i, &c) in chars.iter().enumerate() {
        if qi < q.len() && c == q[qi] {
            score += 1;
            if i == 0 {
                score += 8;
            }
            if prev == Some(i.wrapping_sub(1)) {
                score += 5;
            }
            if i > 0 && matches!(chars[i - 1], '_' | '-' | '.' | ' ') {
                score += 3;
            }
            prev = Some(i);
            qi += 1;
        }
    }
    (qi == q.len()).then_some(score * 100 - chars.len() as i32)
}

pub mod runtypes;

pub mod nav;
