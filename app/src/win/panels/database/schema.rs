use super::*;
type Schema = Vec<(String, ide_db::TableDetails)>;
pub(super) async fn load(
    db: &DbManager,
    id: &str,
    name: &str,
    cancel: &ide_core::CancellationToken,
) -> Result<Schema, String> {
    let mut result = vec![];
    for table in db.tables(id, name).await.map_err(|e| e.to_string())? {
        if cancel.is_cancelled() {
            return Err("Cancelled".into());
        }
        let details = db.table_details(id, name, &table.name).await.map_err(|e| e.to_string())?;
        result.push((table.name, details));
    }
    result.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(result)
}
pub(super) fn snapshot(items: &Schema) -> String {
    let mut out = String::new();
    for (name, t) in items {
        out.push_str(&format!("TABLE {name}\n"));
        for c in &t.columns {
            out.push_str(&format!(
                "  {} {}{}{} {:?}\n",
                c.name,
                c.data_type,
                if c.primary_key { " PK" } else { "" },
                if c.nullable { "" } else { " NOT NULL" },
                c.default
            ));
        }
        for fk in &t.foreign_keys {
            out.push_str(&format!("  {:?} → {}.{:?}\n", fk.columns, fk.ref_table, fk.ref_columns));
        }
        for i in &t.indexes {
            out.push_str(&format!("  INDEX {} {:?} unique={}\n", i.name, i.columns, i.unique));
        }
    }
    out
}
struct Diagram {
    left: String,
    right: Option<String>,
    data: Schema,
    selected: usize,
    scroll: f32,
    status: String,
    rx: std::sync::mpsc::Receiver<Result<(Schema, Option<Schema>), String>>,
    cancel: ide_core::CancellationToken,
}
impl Drop for Diagram {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}
pub(super) fn open(a: &mut App, id: String, left: String, right: Option<String>) {
    let db = engine(a.notify()).db(a.project.as_deref());
    let (tx, rx) = std::sync::mpsc::channel();
    let notify = a.notify();
    let cancel = ide_core::CancellationToken::new();
    a.open_dialog(Box::new(Diagram {
        left: left.clone(),
        right: right.clone(),
        rx,
        data: vec![],
        selected: 0,
        scroll: 0.,
        status: "Loading metadata…".into(),
        cancel: cancel.clone(),
    }));
    engine(a.notify()).spawn(async move {
        let r = async {
            let first = load(&db, &id, &left, &cancel).await?;
            let second = if let Some(name) = right { Some(load(&db, &id, &name, &cancel).await?) } else { None };
            Ok((first, second))
        }
        .await;
        if tx.send(r).is_ok() {
            notify();
        }
    });
}
impl Dialog for Diagram {
    fn title(&self) -> String {
        format!("Database Diagram  ·  {}", self.left)
    }
    fn size(&self) -> (f32, f32) {
        (1080., 700.)
    }
    fn poll(&mut self, a: &mut App) {
        use crate::win::diff::*;
        match self.rx.try_recv() {
            Ok(Ok((first, Some(second)))) => {
                let file = DiffRequest {
                    path: "schema.sql".into(),
                    left: DiffSide { title: self.left.clone(), text: snapshot(&first) },
                    right: DiffSide { title: self.right.clone().unwrap_or_default(), text: snapshot(&second) },
                    right_editable: false, revs: Default::default(),
                };
                open_diff(a, DiffSet { title: "Compare Schemas".into(), files: vec![file], selected: 0 });
            }
            Ok(Ok((items, None))) => {
                self.data = items;
                self.status = "No tables".into();
            }
            Ok(Err(e)) => self.status = e,
            _ => {}
        }
    }
    fn paint(&mut self, a: &mut App, b: R) {
        let Some((name, t)) = self.data.get(self.selected) else {
            a.ui_label(b, &self.status);
            return;
        };
        let theme = a.theme;
        let w = b.w * 0.31;
        a.gfx.clip(b);
        for (i, (n, _)) in self.data.iter().enumerate().skip((self.scroll / 28.) as usize) {
            let y = b.y + i as f32 * 28. - self.scroll;
            if y > b.b() {
                break;
            }
            a.ui_button(R::new(b.x + 6., y, w - 16., 26.), n, i == self.selected, true, Hit::Dialog(100 + i as u32));
        }
        let x = b.x + w;
        a.gfx.fill(R::new(x, b.y + 6., w, 30.), theme.tree_selected);
        a.ui_label(R::new(x + 8., b.y + 6., w - 16., 30.), name);
        for (j, c) in t.columns.iter().enumerate() {
            let y = b.y + 40. + j as f32 * 25.;
            if y > b.b() {
                break;
            }
            a.ui_label(
                R::new(x + 8., y, w - 12., 24.),
                &format!("{}{}  {}", if c.primary_key { "⚿ " } else { "" }, c.name, c.data_type),
            );
            for fk in t.foreign_keys.iter().filter(|fk| fk.columns.first() == Some(&c.name)) {
                let dest = self.data.iter().position(|(n, _)| n == &fk.ref_table);
                a.gfx.fill(R::new(x + w, y + 12., 32., 1.), theme.accent);
                a.ui_button(
                    R::new(x + w + 32., y, b.r() - x - w - 40., 24.),
                    &format!("→ {}.{}", fk.ref_table, fk.ref_columns.join(", ")),
                    false,
                    dest.is_some(),
                    Hit::Dialog(100 + dest.unwrap_or_default() as u32),
                );
            }
        }
        a.gfx.unclip();
    }
    fn click(&mut self, _: &mut App, id: u32, _: f32, _: f32, _: u32) {
        if id >= 100 && ((id - 100) as usize) < self.data.len() {
            self.selected = (id - 100) as usize;
        }
    }
    fn wheel(&mut self, _: &mut App, _: f32, _: f32, l: f32) {
        self.scroll = (self.scroll + l * 28.).clamp(0., self.data.len().saturating_sub(1) as f32 * 28.);
    }
    fn done(&self) -> bool {
        false
    }
    fn as_any(&mut self) -> &mut dyn Any {
        self
    }
}
