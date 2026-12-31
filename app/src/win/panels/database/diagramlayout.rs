//! Geometry of the ER diagram: where the tables go, how the links run, and the saved places.
//! Nothing here draws or talks to a server; the layout runs on a worker thread.

use crate::win::gfx::R;
use serde::{Deserialize, Serialize};
use std::path::Path;

/// Between two tables of a column, two columns, and tables that are not linked to each other.
const ROW_GAP: f32 = 40.0;
const COLUMN_GAP: f32 = 80.0;
const PART_GAP: f32 = 60.0;
/// How far a link leaves a table before it turns.
const STUB: f32 = 24.0;
/// Width to height of the whole, about that of an editor.
const ASPECT: f32 = 1.6;

pub type P = (f32, f32);

/// The corners of a link from the row at `fy` of `from` to the row at `ty` of `to`: between facing
/// sides when the tables are apart, else around the right side. `lane` (-1..1) keeps links that
/// turn in the same gap from lying on each other.
pub fn link(from: R, fy: f32, to: R, ty: f32, lane: f32) -> [P; 4] {
    let mid = |a: f32, b: f32| (a + b) / 2.0 + lane * ((b - a) / 2.0 - 10.0).clamp(0.0, 28.0);
    if from.r() + STUB <= to.x {
        let m = mid(from.r(), to.x);
        return [(from.r(), fy), (m, fy), (m, ty), (to.x, ty)];
    }
    if to.r() + STUB <= from.x {
        let m = mid(to.r(), from.x);
        return [(from.x, fy), (m, fy), (m, ty), (to.r(), ty)];
    }
    let out = from.r().max(to.r()) + STUB + lane * 8.0;
    [(from.r(), fy), (out, fy), (out, ty), (to.r(), ty)]
}

/// Places boxes of `sizes`, referenced tables left of the ones that reference them. `links` are
/// (referencing, referenced).
pub fn auto_layout(sizes: &[P], links: &[(usize, usize)]) -> Vec<P> {
    let n = sizes.len();
    let mut out = vec![(0.0, 0.0); n];
    let mut pairs: Vec<(usize, usize)> = links.iter().filter(|(a, b)| a != b).map(|&(from, to)| (to, from)).collect();
    pairs.sort_unstable();
    pairs.dedup();
    let mut next: Vec<Vec<usize>> = vec![Vec::new(); n];
    let mut prev: Vec<Vec<usize>> = vec![Vec::new(); n];
    for &(a, b) in &pairs {
        next[a].push(b);
        prev[b].push(a);
    }
    // Tables linked to each other, directly or not, are laid out together.
    let mut part = vec![usize::MAX; n];
    let mut parts: Vec<Vec<usize>> = Vec::new();
    for i in 0..n {
        if part[i] != usize::MAX {
            continue;
        }
        let id = parts.len();
        let mut found = vec![i];
        part[i] = id;
        let mut k = 0;
        while k < found.len() {
            let v = found[k];
            for &w in next[v].iter().chain(&prev[v]) {
                if part[w] == usize::MAX {
                    part[w] = id;
                    found.push(w);
                }
            }
            k += 1;
        }
        found.sort_unstable();
        parts.push(found);
    }
    let mut boxes: Vec<(f32, f32)> = Vec::new();
    for p in &parts {
        boxes.push(if p.len() == 1 { sizes[p[0]] } else { layered(p, sizes, &next, &prev, &mut out) });
    }
    // The parts go on shelves: the biggest first, single tables last.
    let mut order: Vec<usize> = (0..parts.len()).collect();
    order.sort_by(|&a, &b| (parts[a].len() == 1).cmp(&(parts[b].len() == 1)).then(if parts[a].len() == 1 { a.cmp(&b) } else { boxes[b].1.total_cmp(&boxes[a].1) }));
    let area: f32 = boxes.iter().map(|b| (b.0 + PART_GAP) * (b.1 + PART_GAP)).sum();
    let width = boxes.iter().map(|b| b.0).fold((area * ASPECT).sqrt(), f32::max);
    let (mut x, mut y, mut tall) = (0.0, 0.0, 0.0f32);
    for i in order {
        let (w, h) = boxes[i];
        if x > 0.0 && x + w > width {
            (x, y, tall) = (0.0, y + tall + PART_GAP, 0.0);
        }
        for &v in &parts[i] {
            out[v] = (out[v].0 + x, out[v].1 + y);
        }
        x += w + PART_GAP;
        tall = tall.max(h);
    }
    out
}

/// Lays out one connected part from (0, 0) and returns its size.
fn layered(part: &[usize], sizes: &[P], next: &[Vec<usize>], prev: &[Vec<usize>], out: &mut [P]) -> (f32, f32) {
    // Which links point backwards: those that close a cycle when walking from the tables that
    // reference the least.
    let mut roots = part.to_vec();
    roots.sort_by_key(|&v| (prev[v].len(), usize::MAX - next[v].len()));
    let n = sizes.len();
    let mut mark = vec![0u8; n];
    let mut post = Vec::with_capacity(part.len());
    for &r in &roots {
        if mark[r] != 0 {
            continue;
        }
        mark[r] = 1;
        let mut stack = vec![(r, 0)];
        while let Some((v, k)) = stack.last_mut() {
            if let Some(&w) = next[*v].get(*k) {
                *k += 1;
                if mark[w] == 0 {
                    mark[w] = 1;
                    stack.push((w, 0));
                }
            } else {
                post.push(*v);
                stack.pop();
            }
        }
    }
    let mut rank = vec![0usize; n];
    for (i, &v) in post.iter().rev().enumerate() {
        rank[v] = i;
    }
    // The longest way from a table that references nothing.
    let mut layer = vec![0usize; n];
    for &v in post.iter().rev() {
        for &w in &next[v] {
            if rank[w] > rank[v] {
                layer[w] = layer[w].max(layer[v] + 1);
            }
        }
    }
    let mut columns: Vec<Vec<usize>> = vec![Vec::new(); part.iter().map(|&v| layer[v]).max().unwrap_or(0) + 1];
    for &v in post.iter().rev() {
        columns[layer[v]].push(v);
    }
    // Linked tables next to each other: every column in turn is sorted by the mean place of its
    // neighbours. Tables that everything references say little about the place and count little.
    let weight = |v: usize| 1.0 / ((next[v].len() + prev[v].len()) as f32).sqrt();
    let mut place = vec![0.0f32; n];
    let settle = |c: &[usize], place: &mut [f32]| {
        for (i, &v) in c.iter().enumerate() {
            place[v] = (i as f32 + 0.5) / c.len() as f32;
        }
    };
    for c in &columns {
        settle(c, &mut place);
    }
    let mean = |v: usize, at: &dyn Fn(usize) -> f32| {
        let (mut sum, mut all) = (0.0, 0.0);
        for &w in next[v].iter().chain(&prev[v]) {
            sum += weight(w) * at(w);
            all += weight(w);
        }
        if all > 0.0 { sum / all } else { at(v) }
    };
    for round in 0..12 {
        for i in 0..columns.len() {
            let i = if round % 2 == 0 { i } else { columns.len() - 1 - i };
            let mut keyed: Vec<(f32, usize)> = columns[i].iter().map(|&v| (mean(v, &|w| place[w]), v)).collect();
            keyed.sort_by(|a, b| a.0.total_cmp(&b.0));
            columns[i] = keyed.into_iter().map(|k| k.1).collect();
            settle(&columns[i], &mut place);
        }
    }
    // A column much taller than the picture should be is folded into several; a long row of short
    // columns is pushed together, neighbours into one.
    let area: f32 = part.iter().map(|&v| (sizes[v].0 + COLUMN_GAP) * (sizes[v].1 + ROW_GAP)).sum();
    let most = (area / ASPECT).sqrt().max(1400.0);
    let tall = |c: &[usize]| c.iter().map(|&v| sizes[v].1 + ROW_GAP).sum::<f32>();
    let wide: f32 = columns.iter().map(|c| c.iter().map(|&v| sizes[v].0).fold(0.0, f32::max) + COLUMN_GAP).sum();
    if wide > 2.2 * ASPECT * most {
        let mut merged: Vec<Vec<usize>> = Vec::new();
        for c in columns {
            match merged.last_mut() {
                Some(last) if tall(last) + tall(&c) <= most => last.extend(c),
                _ => merged.push(c),
            }
        }
        columns = merged;
        for c in &columns {
            settle(c, &mut place);
        }
        for c in &mut columns {
            let mut keyed: Vec<(f32, usize)> = c.iter().map(|&v| (mean(v, &|w| place[w]), v)).collect();
            keyed.sort_by(|a, b| a.0.total_cmp(&b.0));
            *c = keyed.into_iter().map(|k| k.1).collect();
        }
    }
    let mut stacks: Vec<Vec<usize>> = Vec::new();
    for c in columns {
        let total = tall(&c);
        let each = total / (total / most).ceil().max(1.0);
        let (mut stack, mut h) = (Vec::new(), 0.0);
        for v in c {
            let own = sizes[v].1 + ROW_GAP;
            if !stack.is_empty() && h + own / 2.0 > each {
                stacks.push(std::mem::take(&mut stack));
                h = 0.0;
            }
            h += own;
            stack.push(v);
        }
        stacks.push(stack);
    }
    let mut x = 0.0;
    let mut centre = vec![0.0f32; n];
    for s in &stacks {
        let w = s.iter().map(|&v| sizes[v].0).fold(0.0, f32::max);
        let total: f32 = s.iter().map(|&v| sizes[v].1 + ROW_GAP).sum();
        let mut y = -total / 2.0;
        for &v in s {
            out[v].0 = x;
            centre[v] = y + sizes[v].1 / 2.0;
            y += sizes[v].1 + ROW_GAP;
        }
        x += w + COLUMN_GAP;
    }
    // Every table moves towards its neighbours as far as the ones above and below let it.
    for round in 0..8 {
        for i in 0..stacks.len() {
            let s = &stacks[if round % 2 == 0 { i } else { stacks.len() - 1 - i }];
            let wish: Vec<f32> = s.iter().map(|&v| mean(v, &|w| centre[w])).collect();
            spread(s, &wish, sizes, &mut centre);
        }
    }
    let top = part.iter().map(|&v| centre[v] - sizes[v].1 / 2.0).fold(f32::MAX, f32::min);
    let mut h = 0.0f32;
    for &v in part {
        out[v].1 = (centre[v] - sizes[v].1 / 2.0 - top).round();
        h = h.max(out[v].1 + sizes[v].1);
    }
    (x - COLUMN_GAP, h)
}

/// The places closest to `wish` that keep the order and the gaps of a column (least squares).
fn spread(column: &[usize], wish: &[f32], sizes: &[P], centre: &mut [f32]) {
    // Without the heights the task is to find the nearest non-decreasing row of numbers.
    let mut offset = 0.0;
    let mut offsets = Vec::with_capacity(column.len());
    let mut blocks: Vec<(f32, usize)> = Vec::new();
    for (i, &v) in column.iter().enumerate() {
        if i > 0 {
            offset += (sizes[column[i - 1]].1 + sizes[v].1) / 2.0 + ROW_GAP;
        }
        offsets.push(offset);
        blocks.push((wish[i] - offset, 1));
        while blocks.len() > 1 && blocks[blocks.len() - 2].0 > blocks[blocks.len() - 1].0 {
            let (b, m) = blocks.pop().unwrap();
            let (a, n) = blocks.pop().unwrap();
            blocks.push(((a * n as f32 + b * m as f32) / (n + m) as f32, n + m));
        }
    }
    let mut i = 0;
    for (at, count) in blocks {
        for _ in 0..count {
            centre[column[i]] = at + offsets[i];
            i += 1;
        }
    }
}

/// What a diagram remembers between openings.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Saved {
    pub tables: Vec<SavedTable>,
}
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SavedTable {
    pub key: String,
    pub x: f32,
    pub y: f32,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub collapsed: bool,
}

const FILE: &str = "db-diagrams.json";
/// Diagrams remembered at most; the least recently saved goes first.
const KEPT: usize = 50;
static LOCK: parking_lot::Mutex<()> = parking_lot::Mutex::new(());

fn read(dir: &Path) -> Vec<(String, Saved)> {
    std::fs::read(dir.join(FILE)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}
pub fn load(dir: &Path, key: &str) -> Option<Saved> {
    let _lock = LOCK.lock();
    read(dir).into_iter().find(|(k, _)| k == key).map(|(_, s)| s)
}
pub fn save(dir: &Path, key: &str, layout: Saved) {
    let _lock = LOCK.lock();
    let mut all = read(dir);
    all.retain(|(k, _)| k != key);
    all.push((key.to_owned(), layout));
    all.drain(..all.len().saturating_sub(KEPT));
    // Only the arrangement is lost when this fails: the next opening lays the tables out again.
    let new = dir.join(format!("{FILE}.new"));
    if let Ok(text) = serde_json::to_vec(&all)
        && std::fs::write(&new, text).is_ok()
    {
        let _ = std::fs::rename(new, dir.join(FILE));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn apart(at: &[P], sizes: &[P]) {
        for i in 0..at.len() {
            for j in 0..i {
                let (a, b) = (R::new(at[i].0, at[i].1, sizes[i].0, sizes[i].1), R::new(at[j].0, at[j].1, sizes[j].0, sizes[j].1));
                let over = a.x < b.r() && b.x < a.r() && a.y < b.b() && b.y < a.b();
                assert!(!over, "{i} {a:?} and {j} {b:?} overlap");
            }
        }
    }

    #[test]
    fn referenced_tables_come_first_and_nothing_overlaps() {
        // partner <- order <- line -> product; a self reference, a cycle and two loose tables.
        let sizes = vec![(200.0, 300.0), (220.0, 150.0), (180.0, 90.0), (240.0, 200.0), (140.0, 50.0), (150.0, 60.0)];
        let at = auto_layout(&sizes, &[(1, 0), (2, 1), (2, 3), (0, 0), (0, 1)]);
        apart(&at, &sizes);
        assert!(at[1].0 < at[2].0 && at[3].0 < at[2].0, "{at:?}");
    }

    #[test]
    fn a_big_schema_is_fast_and_has_a_readable_shape() {
        // Every table references the users and companies, as in Odoo, and a few others.
        let n = 640;
        let sizes: Vec<P> = (0..n).map(|i| (180.0 + (i % 7) as f32 * 20.0, 28.0 + 22.0 * (5 + i * 13 % 40) as f32)).collect();
        let mut links = Vec::new();
        for i in 0..n {
            links.extend([(i, 0), (i, 0), (i, 1), (i, i * 7 % (i + 1)), (i, i * 31 % (i / 2 + 1))]);
        }
        let t = std::time::Instant::now();
        let at = auto_layout(&sizes, &links);
        let took = t.elapsed();
        apart(&at, &sizes);
        let w = at.iter().zip(&sizes).map(|(p, s)| p.0 + s.0).fold(0.0, f32::max);
        let h = at.iter().zip(&sizes).map(|(p, s)| p.1 + s.1).fold(0.0, f32::max);
        println!("{w} x {h} in {took:?}");
        assert!((0.4..6.0).contains(&(w / h)), "{w} x {h}");
        assert!(took.as_millis() < 3000, "{took:?}");
    }

    #[test]
    fn links_leave_the_facing_sides() {
        let (a, b) = (R::new(0.0, 0.0, 100.0, 50.0), R::new(300.0, 0.0, 100.0, 50.0));
        assert_eq!(link(a, 10.0, b, 20.0, 0.0), [(100.0, 10.0), (200.0, 10.0), (200.0, 20.0), (300.0, 20.0)]);
        assert_eq!(link(b, 10.0, a, 20.0, 0.0)[3], (100.0, 20.0));
        // Above each other, or the same table: around the right side.
        assert_eq!(link(a, 10.0, a, 20.0, 0.0), [(100.0, 10.0), (124.0, 10.0), (124.0, 20.0), (100.0, 20.0)]);
    }

    #[test]
    fn layouts_are_kept_per_diagram() {
        let dir = tempfile::tempdir().unwrap();
        let one = |x| Saved { tables: vec![SavedTable { key: "t".into(), x, ..Default::default() }] };
        for i in 0..60 {
            save(dir.path(), &format!("k{i}"), one(i as f32));
        }
        assert_eq!(load(dir.path(), "k59"), Some(one(59.0)));
        assert_eq!(load(dir.path(), "k0"), None);
    }
}
