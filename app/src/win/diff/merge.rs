use super::*;
struct Conflict {
    start: usize,
    end: usize,
    left: String,
    right: String,
    choice: u8,
}
fn parse(text: &str) -> Option<Vec<Conflict>> {
    let mut out = vec![];
    let mut state = 0;
    let mut offset = 0;
    let (mut start, mut left, mut end_left, mut right) = (0, 0, 0, 0);
    for line in text.split_inclusive('\n') {
        let next = offset + line.len();
        if line.starts_with("<<<<<<< ") {
            if state != 0 {
                return None;
            }
            start = offset;
            left = next;
            state = 1;
        } else if line.starts_with("||||||| ") && state == 1 {
            end_left = offset;
            state = 2;
        } else if line.trim_end() == "=======" && state != 0 {
            if state == 1 {
                end_left = offset
            } else if state != 2 {
                return None;
            }
            right = next;
            state = 3;
        } else if line.starts_with(">>>>>>> ") {
            if state != 3 {
                return None;
            }
            out.push(Conflict {
                start,
                end: next,
                left: text[left..end_left].into(),
                right: text[right..offset].into(),
                choice: 0,
            });
            state = 0;
        }
        offset = next;
    }
    (state == 0 && !out.is_empty()).then_some(out)
}
impl Conflict {
    fn result(&self) -> String {
        match self.choice {
            1 => self.left.clone(),
            2 => self.right.clone(),
            3 => format!("{}{}", self.left, self.right),
            _ => String::new(),
        }
    }
}
struct Merge {
    src: String,
    files: Vec<Conflict>,
    idx: usize,
    top: usize,
    done: bool,
    path: PathBuf,
}
pub fn open(a: &mut App) {
    let Some(d) = a.doc() else { return };
    let Some(path) = d.doc.path.clone() else { return };
    let src = d.doc.rope.to_string();
    let Some(files) = parse(&src) else {
        a.flash("No complete Git conflicts in this file");
        return;
    };
    a.open_dialog(Box::new(Merge { src, files, idx: 0, top: 0, done: false, path }));
}
impl Dialog for Merge {
    fn title(&self) -> String {
        format!("Merge  ·  {}  ·  {} / {}", self.path.display(), self.idx + 1, self.files.len())
    }
    fn size(&self) -> (f32, f32) {
        (1180., 720.)
    }
    fn paint(&mut self, a: &mut App, b: R) {
        let f = &self.files[self.idx];
        let result = f.result();
        let t = a.theme;
        let w = b.w / 3.;
        for (i, (label, s)) in [("Yours", f.left.as_str()), ("Result", result.as_str()), ("Theirs", f.right.as_str())]
            .into_iter()
            .enumerate()
        {
            let x = b.x + i as f32 * w;
            a.ui_label(R::new(x + 12., b.y, w - 24., 32.), label);
            let r = R::new(x + 3., b.y + 34., w - 6., b.h - 88.);
            a.gfx.fill(r, t.island);
            a.gfx.clip(r);
            for (k, line) in s.lines().skip(self.top).take((r.h / 20.) as usize).enumerate() {
                a.gfx.text(line, R::new(x + 9., r.y + k as f32 * 20., w - 18., 20.), Font::Ui13, t.fg, Align::Left);
            }
            a.gfx.unclip();
        }
        for (j, label) in
            ["Accept Yours", "Accept Theirs", "Accept Both", "Previous", "Next", "Apply"].iter().enumerate()
        {
            let enabled = match j {
                3 => self.idx > 0,
                4 => self.idx + 1 < self.files.len(),
                5 => self.files.iter().all(|f| f.choice != 0),
                _ => true,
            };
            a.ui_button(
                R::new(b.x + 8. + j as f32 * 120., b.b() - 42., 114., 28.),
                label,
                f.choice as usize == j + 1,
                enabled,
                Hit::Dialog(j as u32 + 1),
            );
        }
    }
    fn click(&mut self, a: &mut App, id: u32, _: f32, _: f32, _: u32) {
        match id {
            1..=3 => self.files[self.idx].choice = id as u8,
            4 => self.idx = self.idx.saturating_sub(1),
            5 => self.idx = (self.idx + 1).min(self.files.len() - 1),
            6 if self.files.iter().all(|f| f.choice != 0) => {
                let Some(d) = a.doc_mut() else { return };
                if d.doc.path.as_ref() != Some(&self.path) || d.doc.rope != self.src.as_str() {
                    a.flash("Document changed. Reopen Merge.");
                    return;
                }
                let mut output = String::new();
                let mut pos = 0;
                for f in &self.files {
                    output.push_str(&self.src[pos..f.start]);
                    output.push_str(&f.result());
                    pos = f.end;
                }
                output.push_str(&self.src[pos..]);
                d.doc.select_all();
                d.doc.insert(&output, crate::model::editor::EditKind::Other);
                self.done = true;
            }
            _ => {}
        }
        self.top = 0;
    }
    fn wheel(&mut self, _: &mut App, _: f32, _: f32, l: f32) {
        let f = &self.files[self.idx];
        self.top = ((self.top as f32 + l).max(0.) as usize)
            .min((f.left.lines().count() + f.right.lines().count()).saturating_sub(1));
    }
    fn done(&self) -> bool {
        self.done
    }
    fn as_any(&mut self) -> &mut dyn std::any::Any {
        self
    }
}
#[test]
fn merge_conflicts() {
    let mut blocks = parse("top\n<<<<<<< HEAD\nα\n||||||| base\nold\n=======\nβ\n>>>>>>> branch\nend").unwrap();
    blocks[0].choice = 3;
    assert_eq!(blocks[0].result(), "α\nβ\n");
    assert!(parse("<<<<<<< HEAD\nabc\n=======\n").is_none());
}
