//! How the Terminal window is split: a tree of tab groups.

use crate::win::gfx::R;
use serde_json::{Value, json};

#[derive(Clone, Debug, PartialEq)]
pub enum Node {
    Group(u32),
    Split { id: u32, down: bool, at: f32, a: Box<Node>, b: Box<Node> },
}
impl Default for Node {
    fn default() -> Self {
        Node::Group(1)
    }
}

/// The line between two parts, and the area both share.
#[derive(Clone, Copy)]
pub struct Divider {
    pub id: u32,
    pub down: bool,
    pub line: R,
    pub area: R,
}

impl Node {
    pub fn groups(&self) -> Vec<u32> {
        match self {
            Node::Group(g) => vec![*g],
            Node::Split { a, b, .. } => [a.groups(), b.groups()].concat(),
        }
    }
    pub fn layout(&self, r: R, groups: &mut Vec<(u32, R)>, dividers: &mut Vec<Divider>) {
        match self {
            Node::Group(g) => groups.push((*g, r)),
            Node::Split { id, down, at, a, b } => {
                let (ra, line, rb);
                if *down {
                    let h = (r.h * at).round();
                    ra = R::new(r.x, r.y, r.w, h);
                    line = R::new(r.x, r.y + h, r.w, 1.0);
                    rb = R::new(r.x, r.y + h + 1.0, r.w, (r.h - h - 1.0).max(0.0));
                } else {
                    let w = (r.w * at).round();
                    ra = R::new(r.x, r.y, w, r.h);
                    line = R::new(r.x + w, r.y, 1.0, r.h);
                    rb = R::new(r.x + w + 1.0, r.y, (r.w - w - 1.0).max(0.0), r.h);
                }
                a.layout(ra, groups, dividers);
                b.layout(rb, groups, dividers);
                dividers.push(Divider { id: *id, down: *down, line, area: r });
            }
        }
    }
    /// Puts `new` right of (or below) `group`.
    pub fn split(&mut self, group: u32, new: u32, down: bool) -> bool {
        match self {
            Node::Group(g) if *g == group => {
                *self = Node::Split { id: new, down, at: 0.5, a: Box::new(Node::Group(group)), b: Box::new(Node::Group(new)) };
                true
            }
            Node::Group(_) => false,
            Node::Split { a, b, .. } => a.split(group, new, down) || b.split(group, new, down),
        }
    }
    /// Takes `group` out; its neighbour gets the room. Returns a group of that neighbour.
    pub fn remove(&mut self, group: u32) -> Option<u32> {
        let Node::Split { a, b, .. } = self else { return None };
        for (gone, stays) in [(&**a, &**b), (&**b, &**a)] {
            if *gone == Node::Group(group) {
                let stays = stays.clone();
                let next = stays.groups()[0];
                *self = stays;
                return Some(next);
            }
        }
        a.remove(group).or_else(|| b.remove(group))
    }
    pub fn set_ratio(&mut self, split: u32, value: f32) {
        if let Node::Split { id, at, a, b, .. } = self {
            if *id == split {
                *at = value;
            } else {
                a.set_ratio(split, value);
                b.set_ratio(split, value);
            }
        }
    }
    pub fn to_json(&self) -> Value {
        match self {
            Node::Group(g) => json!(g),
            Node::Split { id, down, at, a, b } => json!({"id": id, "down": down, "at": at, "a": a.to_json(), "b": b.to_json()}),
        }
    }
    pub fn from_json(v: &Value) -> Option<Node> {
        if let Some(g) = v.as_u64() {
            return Some(Node::Group(g as u32));
        }
        Some(Node::Split {
            id: v["id"].as_u64()? as u32,
            down: v["down"].as_bool()?,
            at: (v["at"].as_f64()? as f32).clamp(0.1, 0.9),
            a: Box::new(Self::from_json(&v["a"])?),
            b: Box::new(Self::from_json(&v["b"])?),
        })
    }
}

#[test]
fn split_layout_and_removal() {
    let mut n = Node::default();
    assert!(n.split(1, 2, false) && n.split(2, 3, true) && !n.split(9, 4, true));
    assert_eq!(n.groups(), [1, 2, 3]);
    let (mut g, mut d) = (vec![], vec![]);
    n.layout(R::new(0., 0., 201., 101.), &mut g, &mut d);
    let rect = |r: R| (r.x, r.y, r.w, r.h);
    assert_eq!(g.iter().map(|g| (g.0, rect(g.1))).collect::<Vec<_>>(), [(1, (0., 0., 101., 101.)), (2, (102., 0., 99., 51.)), (3, (102., 52., 99., 49.))]);
    assert_eq!(d.len(), 2);
    assert_eq!(Node::from_json(&n.to_json()), Some(n.clone()));
    assert_eq!(n.remove(2), Some(3));
    assert_eq!(n.groups(), [1, 3]);
    assert_eq!(n.remove(1), Some(3));
    assert_eq!((n.remove(3), n), (None, Node::Group(3)));
}
