use super::*;
type Frame = (String, String, usize);
#[derive(Default)]
pub(super) struct Graph {
    nodes: Vec<Node>,
    total: u64,
    depth: usize,
}
struct Node {
    frame: Frame,
    samples: u64,
    children: Vec<usize>,
}
impl Graph {
    pub fn feed(&mut self, line: &str) -> bool {
        let Some(raw) = line.strip_prefix("OSIRIS_STACK ") else { return false };
        // A sample line is always consumed, even when dropped, so raw JSON never reaches the
        // console or the statistics table.
        let Ok((n, stack)) = serde_json::from_str::<(u32, Vec<Frame>)>(raw) else { return true };
        if n == 0 || stack.is_empty() || stack.len() > 128 {
            return true;
        }
        // Near the node cap only the frames this sample would add count: paths already in the
        // graph keep being sampled so the percentages stay right.
        let mut at = Some(0);
        let mut new = 0;
        for frame in &stack {
            at = at.and_then(|p| self.nodes.get(p)).and_then(|p| p.children.iter().copied().find(|&i| self.nodes[i].frame == *frame));
            if at.is_none() {
                new += 1;
            }
        }
        if self.nodes.len() + new > 10000 {
            return true;
        }
        if self.nodes.is_empty() {
            self.nodes.push(Node { frame: Default::default(), samples: 0, children: vec![] });
        }
        self.total += n as u64;
        self.depth = self.depth.max(stack.len());
        let mut parent = 0;
        for frame in stack {
            let id =
                self.nodes[parent].children.iter().copied().find(|&i| self.nodes[i].frame == frame).unwrap_or_else(
                    || {
                        let i = self.nodes.len();
                        self.nodes.push(Node { frame, samples: 0, children: vec![] });
                        self.nodes[parent].children.push(i);
                        i
                    },
                );
            self.nodes[id].samples += n as u64;
            parent = id;
        }
        true
    }
    pub fn max_scroll(&self) -> f32 {
        self.depth.saturating_sub(1) as f32 * 23.
    }
    pub fn open(&self, a: &mut App, id: u32) {
        if let Some(node) = self.nodes.get((id - 1000) as usize)
            && let Some(root) = &a.project
        {
            let path = root.join(&node.frame.1);
            if path.is_file() {
                a.goto(&path, node.frame.2.saturating_sub(1), 0)
            }
        }
    }
    pub fn paint(&self, a: &mut App, r: R, offset: f32) -> bool {
        if self.total == 0 {
            return false;
        }
        a.gfx.clip(r);
        self.draw(a, 0, r.x, r.b() - 23. + offset, r.w / self.total as f32, r);
        a.gfx.unclip();
        true
    }
    fn draw(&self, a: &mut App, parent: usize, mut x: f32, y: f32, scale: f32, r: R) {
        if y + 23. < r.y {
            return;
        }
        for &id in &self.nodes[parent].children {
            let node = &self.nodes[id];
            let w = node.samples as f32 * scale;
            if w >= 2. {
                if y < r.b() && y + 22. >= r.y {
                    let hit = Hit::Panel(Profiler, 1000 + id as u32);
                    let rect = R::new(x, y, w - 1., 22.);
                    let color = if a.is_hover(hit) {
                        0xffdb83ff
                    } else {
                        [0xf59758ff, 0xf9b35eff, 0xf48d7aff, 0xfcc878ff][id % 4]
                    };
                    a.gfx.fill_round(rect, 2., color);
                    if w > 36. {
                        let title = format!(
                            "{} · {:.1}% ({} samples)",
                            node.frame.0,
                            100. * node.samples as f64 / self.total as f64,
                            node.samples
                        );
                        a.gfx.text(&title, rect.inset(4., 0.), Font::Ui12, 0x241a14ff, Align::Left);
                    }
                    if y >= r.y && rect.b() <= r.b() {
                        a.hit(rect, hit);
                    }
                }
                self.draw(a, id, x, y - 23., scale, r);
            }
            x += w;
        }
    }
}
#[test]
fn aggregates_shared_prefixes() {
    let mut g = Graph::default();
    // Malformed samples are consumed (kept out of the console) but add nothing.
    assert!(g.feed("OSIRIS_STACK 0"));
    assert!(!g.feed("plain output"));
    assert!(g.nodes.is_empty());
    for (name, n) in [("a", 2), ("b", 3), ("a", 4)] {
        assert!(g.feed(&format!("OSIRIS_STACK {}", serde_json::json!([n, [["root", "x", 1], [name, "x", 3]]]))));
    }
    assert_eq!(g.nodes.len(), 4);
    assert_eq!(g.nodes[1].samples, 9);
    assert_eq!(g.nodes[2].samples, 6);
    // At the node cap a sample on an existing path still counts; a new path is dropped.
    while g.nodes.len() < 10000 {
        g.nodes.push(Node { frame: Default::default(), samples: 0, children: vec![] });
    }
    let total = g.total;
    assert!(g.feed(&format!("OSIRIS_STACK {}", serde_json::json!([1, [["root", "x", 1], ["a", "x", 3]]]))));
    assert_eq!(g.total, total + 1);
    assert!(g.feed(&format!("OSIRIS_STACK {}", serde_json::json!([1, [["root", "x", 1], ["new", "x", 3]]]))));
    assert_eq!(g.total, total + 1);
}
