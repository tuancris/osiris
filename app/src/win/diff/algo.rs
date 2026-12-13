//! Pure diff logic: line diff (Myers O(ND) with linear space, unique-line
//! anchoring as a fallback for expensive inputs), whitespace policies, word
//! level highlighting inside modified chunks and the two-pane scroll mapping.

use std::collections::HashMap;

/// A changed block: lines `l0..l1` on the left replaced by `r0..r1` on the right.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Chunk {
    pub l0: usize,
    pub l1: usize,
    pub r0: usize,
    pub r1: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Inserted,
    Deleted,
    Modified,
}

impl Chunk {
    pub fn kind(&self) -> Kind {
        if self.l0 == self.l1 {
            Kind::Inserted
        } else if self.r0 == self.r1 {
            Kind::Deleted
        } else {
            Kind::Modified
        }
    }
}

/// IDEA's "Ignore whitespace" policies.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Ignore {
    #[default]
    None,
    Trim,
    All,
    AllAndEmpty,
}

impl Ignore {
    pub const ALL: [Ignore; 4] = [Ignore::None, Ignore::Trim, Ignore::All, Ignore::AllAndEmpty];
    pub fn label(self) -> &'static str {
        match self {
            Ignore::None => "Do not ignore",
            Ignore::Trim => "Trim whitespaces",
            Ignore::All => "Ignore whitespaces",
            Ignore::AllAndEmpty => "Ignore whitespaces and empty lines",
        }
    }
    fn key(self, line: &str) -> String {
        match self {
            Ignore::None => line.to_owned(),
            Ignore::Trim => line.trim().to_owned(),
            Ignore::All | Ignore::AllAndEmpty => line.chars().filter(|c| !c.is_whitespace()).collect(),
        }
    }
}

/// Splits text into lines without terminators (CRLF tolerant). An empty text has one empty line,
/// like an editor buffer; a trailing newline yields a final empty line.
pub fn lines(text: &str) -> Vec<&str> {
    text.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l)).collect()
}

// --------------------------------------------------------------------- core

/// Marks changed elements of `a` and `b` (Myers' algorithm, linear space).
fn compare(a: &[u32], b: &[u32], ca: &mut [bool], cb: &mut [bool]) {
    let mut budget: u64 = 60_000_000;
    rec(a, b, 0, a.len(), 0, b.len(), ca, cb, &mut budget);
}

#[allow(clippy::too_many_arguments)]
fn rec(a: &[u32], b: &[u32], mut a0: usize, mut a1: usize, mut b0: usize, mut b1: usize, ca: &mut [bool], cb: &mut [bool], budget: &mut u64) {
    while a0 < a1 && b0 < b1 && a[a0] == b[b0] {
        a0 += 1;
        b0 += 1;
    }
    while a0 < a1 && b0 < b1 && a[a1 - 1] == b[b1 - 1] {
        a1 -= 1;
        b1 -= 1;
    }
    if a0 == a1 {
        cb[b0..b1].iter_mut().for_each(|c| *c = true);
        return;
    }
    if b0 == b1 {
        ca[a0..a1].iter_mut().for_each(|c| *c = true);
        return;
    }
    match bisect(&a[a0..a1], &b[b0..b1], budget) {
        Split::At(x, y) => {
            rec(a, b, a0, a0 + x, b0, b0 + y, ca, cb, budget);
            rec(a, b, a0 + x, a1, b0 + y, b1, ca, cb, budget);
        }
        Split::None => {
            ca[a0..a1].iter_mut().for_each(|c| *c = true);
            cb[b0..b1].iter_mut().for_each(|c| *c = true);
        }
        Split::TooExpensive => {
            // Anchor on lines unique to both sides (patience), diff between anchors.
            let anchors = unique_anchors(&a[a0..a1], &b[b0..b1]);
            if anchors.is_empty() {
                ca[a0..a1].iter_mut().for_each(|c| *c = true);
                cb[b0..b1].iter_mut().for_each(|c| *c = true);
                return;
            }
            let (mut pa, mut pb) = (a0, b0);
            for (x, y) in anchors {
                rec(a, b, pa, a0 + x, pb, b0 + y, ca, cb, budget);
                pa = a0 + x + 1;
                pb = b0 + y + 1;
            }
            rec(a, b, pa, a1, pb, b1, ca, cb, budget);
        }
    }
}

enum Split {
    At(usize, usize),
    None,
    TooExpensive,
}

/// The middle snake of `a` vs `b` (both non-empty, no common prefix/suffix).
fn bisect(a: &[u32], b: &[u32], budget: &mut u64) -> Split {
    let n = a.len() as isize;
    let m = b.len() as isize;
    let max_d = (n + m + 1) / 2;
    let off = max_d;
    let len = (2 * max_d + 2) as usize;
    let mut v1 = vec![-1isize; len];
    let mut v2 = vec![-1isize; len];
    v1[(off + 1) as usize] = 0;
    v2[(off + 1) as usize] = 0;
    let delta = n - m;
    let front = delta % 2 != 0;
    let (mut k1s, mut k1e, mut k2s, mut k2e) = (0isize, 0isize, 0isize, 0isize);
    for d in 0..max_d {
        let cost = (2 * d + 2) as u64 * 2;
        if *budget < cost {
            return Split::TooExpensive;
        }
        *budget -= cost;
        let mut k1 = -d + k1s;
        while k1 <= d - k1e {
            let ko = (off + k1) as usize;
            let mut x1 = if k1 == -d || (k1 != d && v1[ko - 1] < v1[ko + 1]) { v1[ko + 1] } else { v1[ko - 1] + 1 };
            let mut y1 = x1 - k1;
            while x1 < n && y1 < m && a[x1 as usize] == b[y1 as usize] {
                x1 += 1;
                y1 += 1;
            }
            v1[ko] = x1;
            if x1 > n {
                k1e += 2;
            } else if y1 > m {
                k1s += 2;
            } else if front {
                let k2o = off + delta - k1;
                if k2o >= 0 && (k2o as usize) < len && v2[k2o as usize] != -1 {
                    let x2 = n - v2[k2o as usize];
                    if x1 >= x2 {
                        return Split::At(x1 as usize, y1 as usize);
                    }
                }
            }
            k1 += 2;
        }
        let mut k2 = -d + k2s;
        while k2 <= d - k2e {
            let ko = (off + k2) as usize;
            let mut x2 = if k2 == -d || (k2 != d && v2[ko - 1] < v2[ko + 1]) { v2[ko + 1] } else { v2[ko - 1] + 1 };
            let mut y2 = x2 - k2;
            while x2 < n && y2 < m && a[(n - x2 - 1) as usize] == b[(m - y2 - 1) as usize] {
                x2 += 1;
                y2 += 1;
            }
            v2[ko] = x2;
            if x2 > n {
                k2e += 2;
            } else if y2 > m {
                k2s += 2;
            } else if !front {
                let k1o = off + delta - k2;
                if k1o >= 0 && (k1o as usize) < len && v1[k1o as usize] != -1 {
                    let x1 = v1[k1o as usize];
                    let y1 = off + x1 - k1o;
                    if x1 >= n - x2 {
                        return Split::At(x1 as usize, y1 as usize);
                    }
                }
            }
            k2 += 2;
        }
    }
    Split::None
}

/// Longest increasing chain of lines that occur exactly once on each side.
fn unique_anchors(a: &[u32], b: &[u32]) -> Vec<(usize, usize)> {
    let mut count: HashMap<u32, (u32, u32, usize, usize)> = HashMap::new();
    for (i, x) in a.iter().enumerate() {
        let e = count.entry(*x).or_insert((0, 0, 0, 0));
        e.0 += 1;
        e.2 = i;
    }
    for (j, y) in b.iter().enumerate() {
        if let Some(e) = count.get_mut(y) {
            e.1 += 1;
            e.3 = j;
        }
    }
    let mut pairs: Vec<(usize, usize)> = count.values().filter(|e| e.0 == 1 && e.1 == 1).map(|e| (e.2, e.3)).collect();
    pairs.sort_unstable();
    // Patience sorting: LIS on the b indices.
    let mut tails: Vec<usize> = Vec::new();
    let mut prev: Vec<usize> = vec![usize::MAX; pairs.len()];
    for (i, &(_, y)) in pairs.iter().enumerate() {
        let pos = tails.partition_point(|&t| pairs[t].1 < y);
        if pos > 0 {
            prev[i] = tails[pos - 1];
        }
        if pos == tails.len() {
            tails.push(i);
        } else {
            tails[pos] = i;
        }
    }
    let mut out = Vec::new();
    let mut cur = tails.last().copied().unwrap_or(usize::MAX);
    while cur != usize::MAX {
        out.push(pairs[cur]);
        cur = prev[cur];
    }
    out.reverse();
    out
}

/// Turns change marks into chunks.
fn chunks_from_marks(ca: &[bool], cb: &[bool]) -> Vec<Chunk> {
    let (mut i, mut j) = (0, 0);
    let mut out = Vec::new();
    while i < ca.len() || j < cb.len() {
        if i < ca.len() && j < cb.len() && !ca[i] && !cb[j] {
            i += 1;
            j += 1;
            continue;
        }
        let (l0, r0) = (i, j);
        while i < ca.len() && ca[i] {
            i += 1;
        }
        while j < cb.len() && cb[j] {
            j += 1;
        }
        if (l0, r0) == (i, j) {
            // Mismatched tails (can't happen with consistent marks); consume them.
            i = ca.len();
            j = cb.len();
        }
        out.push(Chunk { l0, l1: i, r0, r1: j });
    }
    out
}

/// Diffs two sequences of interned ids.
pub fn diff_ids(a: &[u32], b: &[u32]) -> Vec<Chunk> {
    let mut ca = vec![false; a.len()];
    let mut cb = vec![false; b.len()];
    compare(a, b, &mut ca, &mut cb);
    chunks_from_marks(&ca, &cb)
}

/// Line diff of two texts' lines under a whitespace policy.
pub fn diff_lines(a: &[&str], b: &[&str], ignore: Ignore) -> Vec<Chunk> {
    let mut ids: HashMap<String, u32> = HashMap::new();
    let mut intern = |s: String| -> u32 {
        let n = ids.len() as u32;
        *ids.entry(s).or_insert(n)
    };
    let ka: Vec<String> = a.iter().map(|l| ignore.key(l)).collect();
    let kb: Vec<String> = b.iter().map(|l| ignore.key(l)).collect();
    if ignore != Ignore::AllAndEmpty {
        let ia: Vec<u32> = ka.into_iter().map(&mut intern).collect();
        let ib: Vec<u32> = kb.into_iter().map(&mut intern).collect();
        return diff_ids(&ia, &ib);
    }
    // Compare non-empty lines only, then map the chunks back.
    let pa: Vec<usize> = (0..a.len()).filter(|&i| !ka[i].is_empty()).collect();
    let pb: Vec<usize> = (0..b.len()).filter(|&i| !kb[i].is_empty()).collect();
    let ia: Vec<u32> = pa.iter().map(|&i| intern(ka[i].clone())).collect();
    let ib: Vec<u32> = pb.iter().map(|&i| intern(kb[i].clone())).collect();
    let map = |p: &[usize], f0: usize, f1: usize| -> (usize, usize) {
        if f0 == f1 {
            let at = if f0 == 0 { 0 } else { p[f0 - 1] + 1 };
            (at, at)
        } else {
            (p[f0], p[f1 - 1] + 1)
        }
    };
    diff_ids(&ia, &ib)
        .into_iter()
        .map(|c| {
            let (l0, l1) = map(&pa, c.l0, c.l1);
            let (r0, r1) = map(&pb, c.r0, c.r1);
            Chunk { l0, l1, r0, r1 }
        })
        .collect()
}

// --------------------------------------------------------------- word diff

/// Byte ranges of tokens: identifier runs, whitespace runs, single other chars.
fn tokens(s: &str) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut it = s.char_indices().peekable();
    while let Some((i, c)) = it.next() {
        let class = |c: char| if c.is_alphanumeric() || c == '_' { 1 } else if c.is_whitespace() { 2 } else { 0 };
        let k = class(c);
        let mut end = i + c.len_utf8();
        if k != 0 {
            while let Some(&(j, d)) = it.peek() {
                if class(d) != k || (k == 2 && (d == '\n') != (c == '\n')) {
                    break;
                }
                end = j + d.len_utf8();
                it.next();
            }
        }
        out.push((i, end));
    }
    out
}

/// Changed byte ranges of `old` and `new` (word granularity). With `ignore_ws`, whitespace
/// differences are not reported.
pub fn word_diff(old: &str, new: &str, ignore_ws: bool) -> (Vec<(usize, usize)>, Vec<(usize, usize)>) {
    let ta: Vec<(usize, usize)> = tokens(old).into_iter().filter(|&(a, b)| !ignore_ws || !old[a..b].trim().is_empty()).collect();
    let tb: Vec<(usize, usize)> = tokens(new).into_iter().filter(|&(a, b)| !ignore_ws || !new[a..b].trim().is_empty()).collect();
    let ia: Vec<u32> = intern_all(old, &ta);
    let ib: Vec<u32> = intern_all_with(new, &tb, old, &ta);
    let chunks = diff_ids(&ia, &ib);
    let mut ra = Vec::new();
    let mut rb = Vec::new();
    for c in chunks {
        if c.l0 < c.l1 {
            push_range(&mut ra, ta[c.l0].0, ta[c.l1 - 1].1);
        }
        if c.r0 < c.r1 {
            push_range(&mut rb, tb[c.r0].0, tb[c.r1 - 1].1);
        }
    }
    // Whitespace-only edges are not worth highlighting.
    let trim = |s: &str, v: Vec<(usize, usize)>| -> Vec<(usize, usize)> {
        v.into_iter()
            .filter_map(|(a, b)| {
                let t = &s[a..b];
                let lead = t.len() - t.trim_start().len();
                let trail = t.len() - t.trim_end().len();
                if lead + trail >= t.len() { if ignore_ws { None } else { Some((a, b)) } } else { Some((a + lead, b - trail)) }
            })
            .collect()
    };
    (trim(old, ra), trim(new, rb))
}

fn intern_all(s: &str, t: &[(usize, usize)]) -> Vec<u32> {
    let mut m: HashMap<&str, u32> = HashMap::new();
    t.iter()
        .map(|&(a, b)| {
            let n = m.len() as u32;
            *m.entry(&s[a..b]).or_insert(n)
        })
        .collect()
}

/// Interns `s`'s tokens with ids consistent with [`intern_all`] on `base`.
fn intern_all_with(s: &str, t: &[(usize, usize)], base: &str, bt: &[(usize, usize)]) -> Vec<u32> {
    let mut m: HashMap<&str, u32> = HashMap::new();
    for &(a, b) in bt {
        let n = m.len() as u32;
        m.entry(&base[a..b]).or_insert(n);
    }
    t.iter()
        .map(|&(a, b)| {
            let n = m.len() as u32;
            *m.entry(&s[a..b]).or_insert(n)
        })
        .collect()
}

fn push_range(v: &mut Vec<(usize, usize)>, a: usize, b: usize) {
    if let Some(last) = v.last_mut()
        && last.1 >= a
    {
        last.1 = last.1.max(b);
        return;
    }
    v.push((a, b));
}

/// Per-line char ranges of word changes for lines `first..first+n` of a block whose text
/// is those lines joined by '\n'.
pub fn split_ranges_by_line(block: &str, ranges: &[(usize, usize)]) -> Vec<Vec<(u32, u32)>> {
    let mut starts = vec![0usize];
    for (i, c) in block.bytes().enumerate() {
        if c == b'\n' {
            starts.push(i + 1);
        }
    }
    let mut out = vec![Vec::new(); starts.len()];
    for &(a, b) in ranges {
        for (li, &ls) in starts.iter().enumerate() {
            let le = starts.get(li + 1).map(|s| s - 1).unwrap_or(block.len());
            let (x, y) = (a.max(ls), b.min(le));
            if x < y {
                let line = &block[ls..le];
                let ca = line[..x - ls].chars().count() as u32;
                let cb = ca + line[x - ls..y - ls].chars().count() as u32;
                out[li].push((ca, cb));
            }
        }
    }
    out
}

// ----------------------------------------------------------- scroll mapping

/// Maps a (fractional) line position on one side to the other side through the chunks:
/// equal regions map 1:1, positions inside a chunk map proportionally.
pub fn map_line(chunks: &[Chunk], pos: f32, left_to_right: bool) -> f32 {
    let (mut s0, mut d0) = (0.0f32, 0.0f32);
    for c in chunks {
        let (a0, a1, b0, b1) = if left_to_right { (c.l0, c.l1, c.r0, c.r1) } else { (c.r0, c.r1, c.l0, c.l1) };
        let (a0, a1, b0, b1) = (a0 as f32, a1 as f32, b0 as f32, b1 as f32);
        if pos < a0 {
            return d0 + (pos - s0);
        }
        if pos < a1 || (a0 == a1 && pos == a0) {
            let t = if a1 > a0 { (pos - a0) / (a1 - a0) } else { 0.5 };
            return b0 + t * (b1 - b0);
        }
        s0 = a1;
        d0 = b1;
    }
    d0 + (pos - s0)
}

// -------------------------------------------------------------- collapsing

/// Visual rows of one pane when unchanged fragments are collapsed: `Ok(line)` or a fold
/// `Err((first, count))`.
pub type VRow = Result<usize, (usize, usize)>;

/// Equal regions longer than `2 * context + 1` lines fold to one row, keeping `context`
/// lines around each change. Returns rows for left and right (same folds on both sides).
pub fn collapse(chunks: &[Chunk], nl: usize, nr: usize, context: usize) -> (Vec<VRow>, Vec<VRow>) {
    let mut left = Vec::new();
    let mut right = Vec::new();
    let (mut pl, mut pr) = (0usize, 0usize);
    let emit_equal = |left: &mut Vec<VRow>, right: &mut Vec<VRow>, l0: usize, l1: usize, r0: usize, r1: usize, first: bool, last: bool| {
        let n = (l1 - l0).min(r1 - r0);
        let head = if first && !last { 0 } else { context };
        let tail = if last { 0 } else { context };
        if n > head + tail + 1 {
            for k in 0..head {
                left.push(Ok(l0 + k));
                right.push(Ok(r0 + k));
            }
            let fl = n - head - tail;
            left.push(Err((l0 + head, (l1 - l0) - head - tail)));
            right.push(Err((r0 + head, (r1 - r0) - head - tail)));
            let _ = fl;
            for k in 0..tail {
                left.push(Ok(l1 - tail + k));
                right.push(Ok(r1 - tail + k));
            }
        } else {
            left.extend((l0..l1).map(Ok));
            right.extend((r0..r1).map(Ok));
        }
    };
    for (i, c) in chunks.iter().enumerate() {
        emit_equal(&mut left, &mut right, pl, c.l0, pr, c.r0, i == 0, false);
        left.extend((c.l0..c.l1).map(Ok));
        right.extend((c.r0..c.r1).map(Ok));
        pl = c.l1;
        pr = c.r1;
    }
    emit_equal(&mut left, &mut right, pl, nl, pr, nr, chunks.is_empty(), true);
    (left, right)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(a: &str, b: &str) -> Vec<Chunk> {
        diff_lines(&lines(a), &lines(b), Ignore::None)
    }

    fn apply(a: &str, b: &str, chunks: &[Chunk]) -> String {
        // Rebuild b from a and the chunks: proves the chunks are a complete edit script.
        let la = lines(a);
        let lb = lines(b);
        let mut out: Vec<&str> = Vec::new();
        let mut p = 0;
        for c in chunks {
            out.extend(&la[p..c.l0]);
            out.extend(&lb[c.r0..c.r1]);
            p = c.l1;
        }
        out.extend(&la[p..]);
        out.join("\n")
    }

    #[test]
    fn identical_has_no_chunks() {
        assert!(d("a\nb\nc", "a\nb\nc").is_empty());
    }

    #[test]
    fn insert_delete_modify() {
        assert_eq!(d("a\nc", "a\nb\nc"), vec![Chunk { l0: 1, l1: 1, r0: 1, r1: 2 }]);
        assert_eq!(d("a\nb\nc", "a\nc"), vec![Chunk { l0: 1, l1: 2, r0: 1, r1: 1 }]);
        let c = d("a\nb\nc", "a\nB\nc");
        assert_eq!(c, vec![Chunk { l0: 1, l1: 2, r0: 1, r1: 2 }]);
        assert_eq!(c[0].kind(), Kind::Modified);
    }

    #[test]
    fn chunks_rebuild_target() {
        let cases = [
            ("", "x\ny"),
            ("x\ny", ""),
            ("a\nb\nc\nd\ne\nf", "a\nx\nc\nd\ny\nf\ng"),
            ("1\n2\n3\n4\n5\n6\n7\n8", "8\n7\n6\n5\n4\n3\n2\n1"),
            ("a\nb\na\nb\na", "b\na\nb\na\nb"),
        ];
        for (a, b) in cases {
            let c = d(a, b);
            assert_eq!(apply(a, b, &c), b, "{a:?} -> {b:?}: {c:?}");
        }
    }

    #[test]
    fn minimal_edit_count() {
        // Myers finds the shortest script: ABCABBA -> CBABAC has D = 5.
        let a: Vec<u32> = "ABCABBA".bytes().map(u32::from).collect();
        let b: Vec<u32> = "CBABAC".bytes().map(u32::from).collect();
        let c = diff_ids(&a, &b);
        let dels: usize = c.iter().map(|c| c.l1 - c.l0).sum();
        let ins: usize = c.iter().map(|c| c.r1 - c.r0).sum();
        assert_eq!(dels + ins, 5);
    }

    #[test]
    fn large_inputs_are_fast_and_correct() {
        let a: String = (0..60_000).map(|i| format!("line {i}\n")).collect();
        let b: String = (0..60_000).map(|i| if i % 7 == 0 { format!("changed {i}\n") } else { format!("line {i}\n") }).collect();
        let t = std::time::Instant::now();
        let c = d(&a, &b);
        assert!(t.elapsed().as_secs_f32() < 3.0, "{:?}", t.elapsed());
        assert_eq!(apply(&a, &b, &c), b);
        assert_eq!(c.len(), (0..60_000).filter(|i| i % 7 == 0).count());
        // Completely different big inputs hit the budget and still produce a valid script.
        let x: String = (0..40_000).map(|i| format!("x{i}\n")).collect();
        let y: String = (0..40_000).map(|i| format!("y{i}\n")).collect();
        let t = std::time::Instant::now();
        let c = d(&x, &y);
        assert!(t.elapsed().as_secs_f32() < 3.0);
        assert_eq!(apply(&x, &y, &c), y);
    }

    #[test]
    fn whitespace_policies() {
        let a = lines("if x:\n    y = 1\n\nz");
        let b = lines("if x:\n  y  =  1   \nz");
        assert_eq!(diff_lines(&a, &b, Ignore::None).len(), 1);
        let trim = diff_lines(&lines("  a  \nb"), &lines("a\nb"), Ignore::Trim);
        assert!(trim.is_empty());
        let all = diff_lines(&a, &b, Ignore::All);
        assert_eq!(all, vec![Chunk { l0: 2, l1: 3, r0: 2, r1: 2 }]);
        assert!(diff_lines(&a, &b, Ignore::AllAndEmpty).is_empty());
        let c = diff_lines(&lines("a\n\nb"), &lines("a\nc\nb"), Ignore::AllAndEmpty);
        assert_eq!(c, vec![Chunk { l0: 1, l1: 1, r0: 1, r1: 2 }]);
    }

    #[test]
    fn word_level() {
        let (a, b) = word_diff("let x = foo(1);", "let y = foo(2);", false);
        let old = "let x = foo(1);";
        let new = "let y = foo(2);";
        let sa: Vec<&str> = a.iter().map(|&(x, y)| &old[x..y]).collect();
        let sb: Vec<&str> = b.iter().map(|&(x, y)| &new[x..y]).collect();
        assert_eq!(sa, vec!["x", "1"]);
        assert_eq!(sb, vec!["y", "2"]);
        let (a, b) = word_diff("a  b", "a b", true);
        assert!(a.is_empty() && b.is_empty());
        let (a, b) = word_diff("a  b", "a b", false);
        assert_eq!((a.len(), b.len()), (1, 1));
    }

    #[test]
    fn ranges_split_per_line() {
        let block = "abc\ndef";
        let r = split_ranges_by_line(block, &[(1, 6)]);
        assert_eq!(r, vec![vec![(1, 3)], vec![(0, 2)]]);
    }

    #[test]
    fn scroll_mapping() {
        let chunks = vec![Chunk { l0: 2, l1: 4, r0: 2, r1: 8 }, Chunk { l0: 10, l1: 10, r0: 14, r1: 16 }];
        assert_eq!(map_line(&chunks, 1.0, true), 1.0);
        assert_eq!(map_line(&chunks, 3.0, true), 5.0);
        assert_eq!(map_line(&chunks, 5.0, true), 9.0);
        assert_eq!(map_line(&chunks, 12.0, true), 18.0);
        assert_eq!(map_line(&chunks, 18.0, false), 12.0);
        assert_eq!(map_line(&chunks, 5.0, false), 3.0);
    }

    #[test]
    fn collapsing_keeps_context() {
        let chunks = vec![Chunk { l0: 20, l1: 21, r0: 20, r1: 22 }];
        let (l, r) = collapse(&chunks, 50, 51, 4);
        assert_eq!(l[0], Err((0, 16)));
        assert_eq!(l[1], Ok(16));
        assert_eq!(r[r.len() - 1], Err((26, 25)));
        assert_eq!(l.len(), r.len() - 1);
        let (l, _) = collapse(&[], 5, 5, 4);
        assert_eq!(l.len(), 5);
    }
}
