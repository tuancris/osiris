//! Platform-independent workbench model shared by the Win32 and AppKit front ends.

pub mod adapters;
pub mod bp;
pub mod dap;
pub mod dftable;
pub mod editor;
pub mod lsp;
pub mod wire;
pub mod hidden;
pub mod highlight;
pub mod httplang;
pub mod outline;
pub mod run;
pub mod runconfig;
pub mod servers;
pub mod sqlinsert;
pub mod tests;
pub mod tree;

/// Subsequence match on a file name: prefix and consecutive hits score higher.
pub fn fuzzy_score(name: &str, q: &[char]) -> Option<i32> {
    let mut length = 0;
    let mut boundary = false;
    let mut score = 0;
    let mut qi = 0;
    let mut prev: Option<usize> = None;
    for (i, c) in name.chars().enumerate() {
        length += 1;
        if qi < q.len() && c == q[qi] {
            score += 1;
            if i == 0 {
                score += 8;
            }
            if prev == Some(i.wrapping_sub(1)) {
                score += 5;
            }
            if boundary {
                score += 3;
            }
            prev = Some(i);
            qi += 1;
        }
        boundary = matches!(c, '_' | '-' | '.' | ' ');
    }
    (qi == q.len()).then_some(score * 100 - length)
}

pub mod runtypes;

pub mod nav;
pub mod snippet;
pub mod templates;

#[cfg(any(windows, target_os = "macos"))]
pub mod plugins;
