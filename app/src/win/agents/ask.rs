//! Questions the agent asks: `AskUserQuestion`, Codex's questions and MCP forms. Answered in a
//! card in the conversation: options to pick, or a typed answer.

use super::*;
use ide_agent::{AgentFormFieldKind, AgentQuestion};

/// Who gets the answer.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Reply {
    /// A permission request, and what skipping it answers.
    Permission(u32, String),
    Question(String),
}

pub(super) struct Item {
    /// The key of its answer.
    name: String,
    header: String,
    text: String,
    multi: bool,
    required: bool,
    /// Value, label and description.
    options: Vec<(String, String, String)>,
    /// A typed answer is taken too.
    typed: bool,
    default: Vec<String>,
}

pub(super) struct Ask {
    pub title: String,
    pub items: Vec<Item>,
    pub reply: Reply,
}

/// What the user picked and typed so far.
#[derive(Default)]
pub(super) struct Answers {
    picked: Vec<Vec<usize>>,
    typed: Vec<Option<TextField>>,
}

const BUTTONS: f32 = 42.0;
const FIELD: f32 = 34.0;

fn question(q: &AgentQuestion) -> Item {
    Item {
        name: q.answer_key.clone().unwrap_or_else(|| q.question.clone()),
        header: q.header.clone(),
        text: q.question.clone(),
        multi: q.multi_select,
        required: true,
        options: q.options.iter().map(|o| (o.label.clone(), o.label.clone(), o.description.clone())).collect(),
        typed: true,
        default: Vec::new(),
    }
}

/// The questions of an entry that still waits for its answer.
pub(super) fn ask_of(e: &AgentEntry) -> Option<Ask> {
    match e {
        AgentEntry::Question { id, title, questions, chosen: None } => {
            Some(Ask { title: title.clone(), items: questions.iter().map(question).collect(), reply: Reply::Question(id.clone()) })
        }
        AgentEntry::Permission { id, title, questions, chosen: None, .. } if !questions.is_empty() => {
            Some(Ask { title: title.clone(), items: questions.iter().map(question).collect(), reply: Reply::Permission(*id, "reject".into()) })
        }
        AgentEntry::Permission { id, title, form: Some(form), chosen: None, .. } => {
            let items = form.fields.iter().map(|f| {
                let options = match f.kind {
                    AgentFormFieldKind::Boolean => [("true", "Yes"), ("false", "No")].map(|(v, l)| (v.into(), l.into(), String::new())).to_vec(),
                    _ => f.options.iter().map(|o| (o.value.clone(), o.label.clone(), o.description.clone())).collect(),
                };
                Item {
                    name: f.name.clone(),
                    header: String::new(),
                    text: if f.description.is_empty() { f.title.clone() } else { format!("{}\n{}", f.title, f.description) },
                    multi: f.kind == AgentFormFieldKind::Choices,
                    required: f.required,
                    typed: options.is_empty(),
                    options,
                    default: f.default.clone(),
                }
            });
            Some(Ask { title: title.clone(), items: items.collect(), reply: Reply::Permission(*id, "decline".into()) })
        }
        _ => None,
    }
}

impl Answers {
    pub(super) fn field(&mut self, q: usize) -> Option<&mut TextField> {
        self.typed.get_mut(q)?.as_mut()
    }
}

impl Ask {
    fn start(&self) -> Answers {
        let field = |text: &str| {
            let mut f = TextField::default().placeholder("Type your answer");
            f.set(text);
            f
        };
        Answers {
            picked: self.items.iter().map(|q| (0..q.options.len()).filter(|&k| q.default.contains(&q.options[k].0)).collect()).collect(),
            typed: self.items.iter().map(|q| q.options.is_empty().then(|| field(q.default.first().map_or("", String::as_str)))).collect(),
        }
    }

    fn values(&self, a: &Answers, q: usize) -> Vec<String> {
        let typed = a.typed[q].as_ref().map(|f| f.text.trim().to_string()).filter(|t| !t.is_empty());
        a.picked[q].iter().map(|&k| self.items[q].options[k].0.clone()).chain(typed).collect()
    }

    /// Every required question has an answer, and none that was chosen is left empty.
    pub(super) fn complete(&self, a: &Answers) -> bool {
        self.items.iter().enumerate().all(|(q, item)| {
            let blank = a.typed[q].as_ref().is_some_and(|f| f.text.trim().is_empty());
            if item.required { !self.values(a, q).is_empty() && !blank } else { !blank || item.options.is_empty() }
        })
    }

    fn json(&self, a: &Answers) -> String {
        let map: serde_json::Map<String, serde_json::Value> =
            self.items.iter().enumerate().map(|(q, item)| (item.name.clone(), self.values(a, q).into())).collect();
        serde_json::Value::Object(map).to_string()
    }
}

/// A question answered: "Which database? — Postgres".
pub(super) fn record(questions: &[AgentQuestion], title: &str, chosen: &str) -> String {
    let text = if questions.is_empty() { title.to_string() } else { questions.iter().map(|q| q.question.trim()).collect::<Vec<_>>().join("\n") };
    // Codex's record repeats the questions.
    if questions.iter().all(|q| chosen.contains(q.question.as_str())) && !questions.is_empty() { chosen.to_string() } else { format!("{text}\n→ {chosen}") }
}

impl Agents {
    pub(super) fn answers(&mut self, id: &str, i: usize, ask: &Ask) -> &mut Answers {
        self.session(id).answers.entry(i).or_insert_with(|| ask.start())
    }

    fn option_h(&mut self, app: &App, id: &str, i: usize, k: usize, o: &(String, String, String), w: f32) -> f32 {
        let label = self.part(app, id, i, k, &o.1, w, false);
        let desc = if o.2.trim().is_empty() { 0.0 } else { self.part(app, id, i, k + 1, &o.2, w, false) + 2.0 };
        (label + desc + 6.0).max(26.0)
    }

    pub(super) fn ask_height(&mut self, app: &App, id: &str, i: usize, ask: &Ask, w: f32) -> f32 {
        self.answers(id, i, ask);
        let mut h = 12.0;
        if !ask.title.trim().is_empty() && !ask.items.iter().any(|q| q.text.contains(ask.title.trim())) {
            h += self.part(app, id, i, 0, &ask.title, w - 24.0, false) + 8.0;
        }
        for (q, item) in ask.items.iter().enumerate() {
            let base = (q + 1) * 1000;
            h += if item.header.is_empty() { 0.0 } else { 20.0 };
            h += self.part(app, id, i, base, &item.text, w - 24.0, true) + 6.0;
            for (k, o) in item.options.iter().enumerate() {
                h += self.option_h(app, id, i, base + 2 + k * 2, o, w - 54.0);
            }
            h += if item.typed && !item.options.is_empty() { 26.0 } else { 0.0 };
            h += if self.answers(id, i, ask).typed[q].is_some() { FIELD } else { 0.0 };
            h += 8.0;
        }
        h + BUTTONS
    }

    pub(super) fn paint_ask(&mut self, app: &mut App, id: &str, i: usize, ask: &Ask, r: R) {
        let t = app.theme;
        app.gfx.fill_round(r, 8.0, t.elev);
        app.gfx.stroke_round(r, 8.0, t.warning, 1.0);
        let (x, w) = (r.x + 12.0, r.w - 24.0);
        let mut y = r.y + 12.0;
        if !ask.title.trim().is_empty() && !ask.items.iter().any(|q| q.text.contains(ask.title.trim())) {
            y += self.paint_part(app, id, i, 0, x, y, w, t.fg_muted) + 8.0;
        }
        for (q, item) in ask.items.iter().enumerate() {
            let base = (q + 1) * 1000;
            if !item.header.is_empty() {
                app.gfx.text(&item.header, R::new(x, y, w, 18.0), Font::Ui12, t.fg_muted, Align::Left);
                y += 20.0;
            }
            y += self.paint_part(app, id, i, base, x, y, w, t.fg_strong) + 6.0;
            for (k, o) in item.options.iter().enumerate() {
                let key = base + 2 + k * 2;
                let h = self.option_h(app, id, i, key, o, w - 30.0);
                let on = self.answers(id, i, ask).picked[q].contains(&k);
                self.choice(app, R::new(x, y, w, h), item.multi, on, Target::Ask(i, q, k));
                let lh = self.paint_part(app, id, i, key, x + 26.0, y + 3.0, w - 30.0, t.fg_strong);
                if !o.2.trim().is_empty() {
                    self.paint_part(app, id, i, key + 1, x + 26.0, y + 5.0 + lh, w - 30.0, t.fg_muted);
                }
                y += h;
            }
            if item.typed && !item.options.is_empty() {
                let on = self.answers(id, i, ask).typed[q].is_some();
                self.choice(app, R::new(x, y, w, 26.0), item.multi, on, Target::Ask(i, q, item.options.len()));
                app.gfx.text("Other", R::new(x + 26.0, y, w, 26.0), Font::Ui13, t.fg_strong, Align::Left);
                y += 26.0;
            }
            if let Some(mut f) = self.answers(id, i, ask).typed[q].take() {
                let field = R::new(x + if item.options.is_empty() { 0.0 } else { 26.0 }, y + 2.0, (w - 26.0).min(460.0), 28.0);
                let h = self.target(Target::AskField(i, q));
                let focused = self.sessions[id].ask_field == Some((i, q)) && app.focus == Focus::Panel(Tool::Agents);
                app.ui_field(&mut f, field, focused, h);
                self.session(id).ask_rects.insert((i, q), field);
                self.answers(id, i, ask).typed[q] = Some(f);
                y += FIELD;
            }
            y += 8.0;
        }
        let done = ask.complete(self.answers(id, i, ask));
        let sw = app.button_w("Submit");
        let submit = self.target(Target::AskSubmit(i));
        app.ui_button(R::new(r.r() - 12.0 - sw, r.b() - 38.0, sw, 28.0), "Submit", true, done, submit);
        let kw = app.button_w("Skip");
        let skip = self.target(Target::AskSkip(i));
        app.ui_button(R::new(r.r() - 20.0 - sw - kw, r.b() - 38.0, kw, 28.0), "Skip", false, true, skip);
    }

    /// The round or square mark of an option, and its row's hover and click.
    fn choice(&mut self, app: &mut App, r: R, multi: bool, on: bool, tg: Target) {
        let t = app.theme;
        let h = self.target(tg);
        if app.hover_is(h) {
            app.gfx.fill_round(R::new(r.x - 4.0, r.y, r.w + 8.0, r.h), 4.0, t.tree_hover);
        }
        if multi {
            app.ui_checkbox(r.x, r.y + 1.0, "", on, h);
            app.hits.pop();
        } else {
            let (cx, cy) = (r.x + 8.0, r.y + 13.0);
            app.gfx.ellipse(cx, cy, 8.0, if on { t.accent } else { t.fg_faint });
            app.gfx.ellipse(cx, cy, if on { 3.5 } else { 7.0 }, if on { 0xffffffff } else { t.input_bg });
        }
        app.push_hit(r, h);
    }

    fn entry_of(&self, id: &str, i: usize) -> Option<Arc<AgentEntry>> {
        self.hub.as_ref()?.store.lock().task(id)?.entries.get(i).cloned()
    }

    /// Picks option `k` of question `q` (the one past the last is "Other").
    pub(super) fn ask_pick(&mut self, id: &str, i: usize, q: usize, k: usize) {
        let Some(ask) = self.entry_of(id, i).and_then(|e| ask_of(&e)) else { return };
        let item = &ask.items[q];
        let a = self.answers(id, i, &ask);
        let mut field = None;
        if k == item.options.len() {
            if a.typed[q].is_some() && item.multi {
                a.typed[q] = None;
            } else {
                a.typed[q].get_or_insert_with(|| TextField::default().placeholder("Type your answer"));
                field = Some((i, q));
            }
            if !item.multi {
                a.picked[q].clear();
            }
        } else if item.multi {
            match a.picked[q].iter().position(|p| *p == k) {
                Some(at) => drop(a.picked[q].remove(at)),
                None => a.picked[q].push(k),
            }
            a.picked[q].sort_unstable();
        } else {
            a.picked[q] = vec![k];
            a.typed[q] = None;
        }
        let s = self.session(id);
        s.ask_field = field;
        s.dirty(i);
    }

    pub(super) fn ask_send(&mut self, id: &str, i: usize, skip: bool) {
        let Some(ask) = self.entry_of(id, i).and_then(|e| ask_of(&e)) else { return };
        let Some(hub) = self.hub.clone() else { return };
        let a = self.answers(id, i, &ask);
        if !skip && !ask.complete(a) {
            return;
        }
        let answer = ask.json(a);
        match ask.reply {
            Reply::Permission(pid, reject) => hub.respond(id, pid, Some(if skip { reject } else { answer })),
            Reply::Question(q) => hub.answer(id, &q, (!skip).then_some(answer)),
        }
        let s = self.session(id);
        s.ask_field = None;
        s.follow = true;
        s.dirty(i);
    }

    /// The first entry that waits for an answer in the conversation.
    pub(super) fn asking(&self, id: &str) -> Option<usize> {
        let store = self.hub.as_ref()?.store.lock();
        let v = store.task(id)?;
        if v.task.status == AgentStatus::Archived {
            return None;
        }
        v.entries.iter().position(|e| matches!(**e, AgentEntry::Permission { chosen: None, .. } | AgentEntry::Question { chosen: None, .. }))
    }

    /// Keys while a typed answer has the caret, and Enter with nothing in the composer.
    pub(super) fn ask_key(&mut self, app: &App, id: &str, vk: u16, m: &Mods) -> bool {
        let key = VIRTUAL_KEY(vk);
        let field = self.session(id).ask_field;
        if key == VK_RETURN && !m.shift && !m.alt {
            let empty = field.is_some() || self.session(id).input.text.trim().is_empty();
            let Some(i) = field.map(|f| f.0).or_else(|| self.asking(id)).filter(|_| empty) else { return false };
            let ready = self.entry_of(id, i).and_then(|e| ask_of(&e)).is_some_and(|ask| ask.complete(self.answers(id, i, &ask)));
            if ready {
                self.ask_send(id, i, false);
            }
            return ready || field.is_some();
        }
        let Some((i, q)) = field else { return false };
        if key == VK_ESCAPE {
            self.session(id).ask_field = None;
            return true;
        }
        let hwnd = app.hwnd;
        self.session(id).answers.get_mut(&i).and_then(|a| a.typed.get_mut(q)?.as_mut()).is_some_and(|f| f.key(vk, m, hwnd))
    }

    /// Text goes to the typed answer; a digit in an empty composer picks an option.
    pub(super) fn ask_char(&mut self, id: &str, ch: char) -> bool {
        if let Some((i, q)) = self.session(id).ask_field {
            return self.session(id).answers.get_mut(&i).and_then(|a| a.typed.get_mut(q)?.as_mut()).is_some_and(|f| f.char(ch));
        }
        let Some(n) = ch.to_digit(10).filter(|n| *n > 0) else { return false };
        if !self.session(id).input.text.is_empty() {
            return false;
        }
        let Some(i) = self.asking(id) else { return false };
        let Some(ask) = self.entry_of(id, i).and_then(|e| ask_of(&e)) else { return false };
        let a = self.answers(id, i, &ask);
        let q = (0..ask.items.len()).find(|&q| ask.values(a, q).is_empty()).unwrap_or(ask.items.len().saturating_sub(1));
        let Some(item) = ask.items.get(q) else { return false };
        let n = n as usize - 1;
        if item.options.is_empty() || n > item.options.len() || (n == item.options.len() && !item.typed) {
            return false;
        }
        self.ask_pick(id, i, q, n);
        true
    }
}
