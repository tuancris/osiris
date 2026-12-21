use super::{
    app::{App, Hit},
    gfx::{Align, Font, R},
};
use std::sync::OnceLock;

/// Byte ranges in the original text, so ANSI runs and offsets remain intact.
pub(super) fn urls(text: &str) -> impl Iterator<Item = (usize, &str)> {
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    RE.get_or_init(|| regex::Regex::new(r#"(?i)\bhttps?://[^\s<>"'\x60\\\p{Cc}]+"#).unwrap())
        .find_iter(text)
        .filter_map(|m| {
            let mut raw = m.as_str();
            loop {
                raw = raw.trim_end_matches(['.', ',', ';', ':', '!', '?']);
                let Some((open, close)) =
                    [('(', ')'), ('[', ']'), ('{', '}')].into_iter().find(|&(_, c)| raw.ends_with(c))
                else {
                    break;
                };
                if raw.matches(close).count() <= raw.matches(open).count() {
                    break;
                }
                raw = &raw[..raw.len() - 1];
            }
            let parsed = url::Url::parse(raw).ok()?;
            (parsed.host().is_some()
                && parsed.username().is_empty()
                && parsed.password().is_none()
                && !raw.split_once("://")?.1.starts_with('/'))
            .then_some((m.start(), raw))
        })
}

impl App {
    pub(super) fn web_link(&mut self, body: R, rect: R, label: &str, url: &str) {
        let x = rect.x.max(body.x);
        let y = rect.y.max(body.y);
        let w = rect.r().min(body.r()) - x;
        let h = rect.b().min(body.b()) - y;
        if w <= 0. || h <= 0. {
            return;
        }
        let hit = Hit::WebLink(self.web_links.len());
        self.web_links.push(url.to_owned());
        self.hit(R::new(x, y, w, h), hit);
        self.gfx.text(label, R::new(rect.x, rect.y, rect.w + 40., rect.h), Font::Code, self.theme.link, Align::Left);
        self.gfx.fill(R::new(rect.x, rect.b() - 3., rect.w, 1.), self.theme.link);
    }
}

#[test]
fn web_links_preserve_queries_and_balanced_delimiters() {
    let s = "đẩy (https://github.com/a/b/pull/new/dev?x=1&y=2), http://localhost:8000/a(b).";
    assert_eq!(
        urls(s)
            .map(|(i, u)| {
                assert!(s[i..].starts_with(u));
                u
            })
            .collect::<Vec<_>>(),
        ["https://github.com/a/b/pull/new/dev?x=1&y=2", "http://localhost:8000/a(b)"]
    );
    assert_eq!(urls("file:///C:/x javascript:test https://token@github.com/a https:///bad").count(), 0);
}
