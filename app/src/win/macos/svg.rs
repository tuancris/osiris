//! A small SVG reader for the IntelliJ expui icons: `path`, `rect`, `circle`, `ellipse`,
//! `line`, `polygon`/`polyline` and nested `g` with transforms. Each icon is parsed once into
//! AppKit paths and drawn with the view's transform, so 16 and 20 px icons stay crisp at any
//! backing scale. Gradients draw in their first stop colour; clip paths (always the icon box in
//! this set) are ignored. Paths are CGPaths drawn straight into the frame's CGContext.

use std::{cell::RefCell, collections::HashMap, rc::Rc};

use windows::mac::ffi::*;

use crate::icons::Icon;

pub(super) struct Shape {
    path: Cf,
    cap: i32,
    join: i32,
    miter: f64,
    even_odd: bool,
    fill: Option<u32>,
    stroke: Option<u32>,
    width: f64,
}

pub(super) struct Svg {
    size: f64,
    shapes: Vec<Shape>,
}

thread_local! {
    static CACHE: RefCell<HashMap<(usize, bool), Rc<Svg>>> = RefCell::new(HashMap::new());
}

/// Draws `icon` with its top-left corner at (`x`, `y`) of a flipped view, `size` points wide.
pub(super) fn draw(ctx: CGContextRef, icon: Icon, dark: bool, x: f64, y: f64, size: f64) {
    let svg = CACHE.with(|cache| {
        cache
            .borrow_mut()
            .entry((icon.light.as_ptr() as usize, dark))
            .or_insert_with(|| {
                let bytes = match (dark, icon.dark) {
                    (true, Some(dark)) => dark.to_vec(),
                    (true, None) => crate::icons::darken(icon.light),
                    _ => icon.light.to_vec(),
                };
                Rc::new(parse(&String::from_utf8_lossy(&bytes)))
            })
            .clone()
    });
    draw_svg(ctx, &svg, x, y, size);
}

/// Draws SVG text that isn't one of the bundled icons (generated badges), cached by content.
pub(super) fn draw_source(ctx: CGContextRef, source: &str, x: f64, y: f64, size: f64) -> bool {
    thread_local! {
        static BY_TEXT: RefCell<HashMap<u64, Rc<Svg>>> = RefCell::new(HashMap::new());
    }
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    source.hash(&mut h);
    let key = h.finish();
    let svg = BY_TEXT.with(|cache| {
        let mut c = cache.borrow_mut();
        if c.len() >= 64 {
            c.clear();
        }
        c.entry(key).or_insert_with(|| Rc::new(parse(source))).clone()
    });
    if svg.shapes.is_empty() {
        return false;
    }
    draw_svg(ctx, &svg, x, y, size);
    true
}


fn draw_svg(ctx: CGContextRef, svg: &Svg, x: f64, y: f64, size: f64) {
    if svg.shapes.is_empty() || svg.size <= 0.0 || ctx.is_null() {
        return;
    }
    unsafe {
        CGContextSaveGState(ctx);
        CGContextTranslateCTM(ctx, x, y);
        let scale = size / svg.size;
        CGContextScaleCTM(ctx, scale, scale);
        for shape in &svg.shapes {
            if let Some(fill) = shape.fill {
                fill_color(ctx, fill);
                CGContextBeginPath(ctx);
                CGContextAddPath(ctx, shape.path.get());
                if shape.even_odd {
                    CGContextEOFillPath(ctx);
                } else {
                    CGContextFillPath(ctx);
                }
            }
            if let Some(stroke) = shape.stroke {
                stroke_color(ctx, stroke);
                CGContextSetLineWidth(ctx, shape.width);
                CGContextSetLineCap(ctx, shape.cap);
                CGContextSetLineJoin(ctx, shape.join);
                CGContextSetMiterLimit(ctx, shape.miter);
                CGContextBeginPath(ctx);
                CGContextAddPath(ctx, shape.path.get());
                CGContextStrokePath(ctx);
            }
        }
        CGContextRestoreGState(ctx);
    }
}

#[derive(Clone)]
struct Style {
    fill: Paint,
    stroke: Paint,
    width: f64,
    cap: i32,
    join: i32,
    miter: f64,
    even_odd: bool,
    opacity: f64,
    fill_opacity: f64,
    stroke_opacity: f64,
    matrix: [f64; 6],
}

#[derive(Clone, Copy, PartialEq)]
enum Paint {
    None,
    Color(u32),
}

impl Default for Style {
    fn default() -> Self {
        Self {
            fill: Paint::Color(0x000000ff),
            stroke: Paint::None,
            width: 1.0,
            cap: 0,
            join: 0,
            miter: 4.0,
            even_odd: false,
            opacity: 1.0,
            fill_opacity: 1.0,
            stroke_opacity: 1.0,
            matrix: IDENTITY,
        }
    }
}

const IDENTITY: [f64; 6] = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

fn multiply(a: [f64; 6], b: [f64; 6]) -> [f64; 6] {
    // a ∘ b: apply b first, then a.
    [
        a[0] * b[0] + a[2] * b[1],
        a[1] * b[0] + a[3] * b[1],
        a[0] * b[2] + a[2] * b[3],
        a[1] * b[2] + a[3] * b[3],
        a[0] * b[4] + a[2] * b[5] + a[4],
        a[1] * b[4] + a[3] * b[5] + a[5],
    ]
}

fn parse(source: &str) -> Svg {
    let mut size = 16.0;
    let mut shapes = Vec::new();
    let mut stack: Vec<Style> = vec![Style::default()];
    let mut gradients: HashMap<String, u32> = HashMap::new();
    let mut current_gradient: Option<String> = None;
    // Elements whose content is not painted directly.
    let mut skip_depth = 0usize;
    let mut rest = source;
    while let Some(start) = rest.find('<') {
        rest = &rest[start + 1..];
        let Some(end) = find_tag_end(rest) else { break };
        let tag = &rest[..end];
        rest = &rest[end + 1..];
        if tag.starts_with('!') || tag.starts_with('?') {
            continue;
        }
        if let Some(name) = tag.strip_prefix('/') {
            let name = name.trim();
            match name {
                "g" | "svg" | "a" => {
                    if skip_depth == 0 && stack.len() > 1 {
                        stack.pop();
                    }
                }
                "defs" | "clipPath" | "mask" | "title" | "text" | "metadata" | "pattern" | "symbol" | "style" => {
                    skip_depth = skip_depth.saturating_sub(1);
                }
                "linearGradient" | "radialGradient" => current_gradient = None,
                _ => {}
            }
            continue;
        }
        let self_closing = tag.ends_with('/');
        let tag = tag.trim_end_matches('/');
        let (name, attrs) = tag.split_once(|c: char| c.is_ascii_whitespace()).unwrap_or((tag, ""));
        let attrs = attributes(attrs);
        let get = |key: &str| attrs.iter().find(|(k, _)| *k == key).map(|(_, v)| v.as_str());
        match name {
            "linearGradient" | "radialGradient" => {
                if !self_closing {
                    current_gradient = get("id").map(str::to_owned);
                }
                continue;
            }
            "stop" => {
                if let Some(id) = &current_gradient
                    && !gradients.contains_key(id)
                {
                    let style_attr = get("style").map(style_pairs).unwrap_or_default();
                    let color = get("stop-color")
                        .or_else(|| style_attr.iter().find(|(k, _)| k == "stop-color").map(|(_, v)| v.as_str()))
                        .and_then(|c| parse_color(c, &HashMap::new()));
                    if let Some(Paint::Color(c)) = color {
                        gradients.insert(id.clone(), c);
                    }
                }
                continue;
            }
            "defs" | "clipPath" | "mask" | "title" | "text" | "metadata" | "pattern" | "symbol" | "style" => {
                if !self_closing {
                    skip_depth += 1;
                }
                continue;
            }
            _ => {}
        }
        if skip_depth > 0 {
            continue;
        }
        let parent = stack.last().cloned().unwrap_or_default();
        let mut style = parent.clone();
        apply_style(&mut style, &attrs, &gradients);
        if get("display") == Some("none") {
            if matches!(name, "g") && !self_closing {
                skip_depth += 1;
            }
            continue;
        }
        match name {
            "svg" => {
                let view_box: Vec<f64> = get("viewBox").map(numbers).unwrap_or_default();
                size = if view_box.len() == 4 {
                    view_box[2].max(view_box[3])
                } else {
                    get("width").and_then(|w| w.trim_end_matches("px").parse().ok()).unwrap_or(16.0)
                };
                if view_box.len() == 4 && (view_box[0] != 0.0 || view_box[1] != 0.0) {
                    style.matrix = multiply(style.matrix, [1.0, 0.0, 0.0, 1.0, -view_box[0], -view_box[1]]);
                }
                if !self_closing {
                    stack.push(style);
                }
            }
            "g" | "a" => {
                if !self_closing {
                    stack.push(style);
                }
            }
            _ => {
                let mut builder = Builder::new(style.matrix);
                let num = |key: &str| get(key).and_then(|v| v.trim_end_matches("px").parse::<f64>().ok()).unwrap_or(0.0);
                match name {
                    "path" => {
                        if let Some(d) = get("d") {
                            path_data(&mut builder, d);
                        }
                    }
                    "rect" => {
                        let (x, y, w, h) = (num("x"), num("y"), num("width"), num("height"));
                        let (mut rx, mut ry) = (get("rx").map(|_| num("rx")), get("ry").map(|_| num("ry")));
                        if rx.is_none() {
                            rx = ry;
                        }
                        if ry.is_none() {
                            ry = rx;
                        }
                        builder.rect(x, y, w, h, rx.unwrap_or(0.0).min(w / 2.0), ry.unwrap_or(0.0).min(h / 2.0));
                    }
                    "circle" => {
                        let r = num("r");
                        builder.ellipse(num("cx"), num("cy"), r, r);
                    }
                    "ellipse" => builder.ellipse(num("cx"), num("cy"), num("rx"), num("ry")),
                    "line" => {
                        builder.move_to(num("x1"), num("y1"));
                        builder.line_to(num("x2"), num("y2"));
                    }
                    "polygon" | "polyline" => {
                        let points = get("points").map(numbers).unwrap_or_default();
                        for (i, pair) in points.chunks_exact(2).enumerate() {
                            if i == 0 {
                                builder.move_to(pair[0], pair[1]);
                            } else {
                                builder.line_to(pair[0], pair[1]);
                            }
                        }
                        if name == "polygon" {
                            builder.close();
                        }
                    }
                    _ => continue,
                }
                let path = builder.path;
                let scale = (style.matrix[0] * style.matrix[3] - style.matrix[1] * style.matrix[2]).abs().sqrt();
                let alpha = |color: u32, opacity: f64| {
                    let a = ((color & 0xff) as f64 * opacity * style.opacity).round().clamp(0.0, 255.0) as u32;
                    (color & 0xffffff00) | a
                };
                let fill = match style.fill {
                    Paint::Color(c) if name != "line" => Some(alpha(c, style.fill_opacity)),
                    _ => None,
                };
                let stroke = match style.stroke {
                    Paint::Color(c) => Some(alpha(c, style.stroke_opacity)),
                    Paint::None => None,
                };
                shapes.push(Shape { path, cap: style.cap, join: style.join, miter: style.miter, even_odd: style.even_odd, fill, stroke, width: style.width * scale });
            }
        }
    }
    Svg { size, shapes }
}

fn find_tag_end(text: &str) -> Option<usize> {
    let mut quote = None;
    for (i, c) in text.char_indices() {
        match (quote, c) {
            (None, '"' | '\'') => quote = Some(c),
            (Some(q), _) if c == q => quote = None,
            (None, '>') => return Some(i),
            _ => {}
        }
    }
    None
}

fn attributes(text: &str) -> Vec<(&str, String)> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(eq) = rest.find('=') {
        let key = rest[..eq].trim();
        let after = rest[eq + 1..].trim_start();
        let Some(quote) = after.chars().next().filter(|c| *c == '"' || *c == '\'') else { break };
        let Some(close) = after[1..].find(quote) else { break };
        out.push((key, after[1..1 + close].to_owned()));
        rest = &after[close + 2..];
    }
    out
}

fn style_pairs(text: &str) -> Vec<(String, String)> {
    text.split(';')
        .filter_map(|part| part.split_once(':'))
        .map(|(k, v)| (k.trim().to_owned(), v.trim().to_owned()))
        .collect()
}

fn apply_style(style: &mut Style, attrs: &[(&str, String)], gradients: &HashMap<String, u32>) {
    let inline: Vec<(String, String)> =
        attrs.iter().find(|(k, _)| *k == "style").map(|(_, v)| style_pairs(v)).unwrap_or_default();
    let pairs = attrs.iter().map(|(k, v)| (*k, v.as_str())).chain(inline.iter().map(|(k, v)| (k.as_str(), v.as_str())));
    for (key, value) in pairs {
        match key {
            "fill" => {
                if let Some(paint) = parse_color(value, gradients) {
                    style.fill = paint;
                }
            }
            "stroke" => {
                if let Some(paint) = parse_color(value, gradients) {
                    style.stroke = paint;
                }
            }
            "stroke-width" => style.width = value.trim_end_matches("px").parse().unwrap_or(style.width),
            "stroke-linecap" => {
                style.cap = match value {
                    "round" => 1,
                    "square" => 2,
                    _ => 0,
                }
            }
            "stroke-linejoin" => {
                style.join = match value {
                    "round" => 1,
                    "bevel" => 2,
                    _ => 0,
                }
            }
            "stroke-miterlimit" => style.miter = value.parse().unwrap_or(style.miter),
            "fill-rule" => style.even_odd = value == "evenodd",
            "opacity" => style.opacity *= value.parse::<f64>().unwrap_or(1.0),
            "fill-opacity" => style.fill_opacity = value.parse().unwrap_or(1.0),
            "stroke-opacity" => style.stroke_opacity = value.parse().unwrap_or(1.0),
            "transform" => style.matrix = multiply(style.matrix, transform(value)),
            _ => {}
        }
    }
}

fn parse_color(value: &str, gradients: &HashMap<String, u32>) -> Option<Paint> {
    let value = value.trim();
    if value == "none" || value == "transparent" {
        return Some(Paint::None);
    }
    if let Some(id) = value.strip_prefix("url(#").and_then(|v| v.split(')').next()) {
        return Some(gradients.get(id).map(|c| Paint::Color(*c)).unwrap_or(Paint::None));
    }
    if let Some(hex) = value.strip_prefix('#') {
        let rgb = match hex.len() {
            3 => {
                let v = u32::from_str_radix(hex, 16).ok()?;
                let (r, g, b) = ((v >> 8) & 0xf, (v >> 4) & 0xf, v & 0xf);
                (r * 17) << 16 | (g * 17) << 8 | b * 17
            }
            6 => u32::from_str_radix(hex, 16).ok()?,
            8 => return Some(Paint::Color(u32::from_str_radix(hex, 16).ok()?)),
            _ => return None,
        };
        return Some(Paint::Color(rgb << 8 | 0xff));
    }
    if let Some(inner) = value.strip_prefix("rgb(").and_then(|v| v.strip_suffix(')')) {
        let parts = numbers(inner);
        if parts.len() >= 3 {
            let c = |v: f64| v.clamp(0.0, 255.0) as u32;
            return Some(Paint::Color(c(parts[0]) << 24 | c(parts[1]) << 16 | c(parts[2]) << 8 | 0xff));
        }
    }
    Some(Paint::Color(match value {
        "white" => 0xffffffff,
        "black" | "currentColor" => 0x000000ff,
        "red" => 0xff0000ff,
        "green" => 0x008000ff,
        "blue" => 0x0000ffff,
        "gray" | "grey" => 0x808080ff,
        _ => return None,
    }))
}

fn transform(value: &str) -> [f64; 6] {
    let mut m = IDENTITY;
    for part in value.split(')') {
        let Some((name, args)) = part.split_once('(') else { continue };
        let a = numbers(args);
        let arg = |i: usize, default: f64| a.get(i).copied().unwrap_or(default);
        let t = match name.trim().trim_start_matches(',').trim() {
            "translate" => [1.0, 0.0, 0.0, 1.0, arg(0, 0.0), arg(1, 0.0)],
            "scale" => [arg(0, 1.0), 0.0, 0.0, arg(1, arg(0, 1.0)), 0.0, 0.0],
            "rotate" => {
                let (s, c) = arg(0, 0.0).to_radians().sin_cos();
                let (cx, cy) = (arg(1, 0.0), arg(2, 0.0));
                let r = [c, s, -s, c, 0.0, 0.0];
                multiply(multiply([1.0, 0.0, 0.0, 1.0, cx, cy], r), [1.0, 0.0, 0.0, 1.0, -cx, -cy])
            }
            "matrix" if a.len() == 6 => [a[0], a[1], a[2], a[3], a[4], a[5]],
            "skewX" => [1.0, 0.0, arg(0, 0.0).to_radians().tan(), 1.0, 0.0, 0.0],
            "skewY" => [1.0, arg(0, 0.0).to_radians().tan(), 0.0, 1.0, 0.0, 0.0],
            _ => IDENTITY,
        };
        m = multiply(m, t);
    }
    m
}

/// Numbers in an attribute: separators are whitespace, commas, or a sign/dot starting the next.
fn numbers(text: &str) -> Vec<f64> {
    let mut lexer = Lexer { bytes: text.as_bytes(), pos: 0 };
    let mut out = Vec::new();
    while let Some(n) = lexer.number() {
        out.push(n);
    }
    out
}

struct Lexer<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl Lexer<'_> {
    fn skip_separators(&mut self) {
        while self.pos < self.bytes.len() && (self.bytes[self.pos].is_ascii_whitespace() || self.bytes[self.pos] == b',') {
            self.pos += 1;
        }
    }

    fn number(&mut self) -> Option<f64> {
        self.skip_separators();
        let start = self.pos;
        let b = self.bytes;
        if self.pos < b.len() && (b[self.pos] == b'-' || b[self.pos] == b'+') {
            self.pos += 1;
        }
        let mut dot = false;
        let mut digits = false;
        while self.pos < b.len() {
            match b[self.pos] {
                b'0'..=b'9' => digits = true,
                b'.' if !dot => dot = true,
                b'e' | b'E' if digits => {
                    self.pos += 1;
                    if self.pos < b.len() && (b[self.pos] == b'-' || b[self.pos] == b'+') {
                        self.pos += 1;
                    }
                    continue;
                }
                _ => break,
            }
            self.pos += 1;
        }
        if !digits {
            self.pos = start;
            return None;
        }
        std::str::from_utf8(&b[start..self.pos]).ok()?.parse().ok()
    }

    /// An arc flag: a single 0 or 1, which may run into the next number ("a1 1 0 011 1").
    fn flag(&mut self) -> Option<bool> {
        self.skip_separators();
        let c = *self.bytes.get(self.pos)?;
        self.pos += 1;
        match c {
            b'0' => Some(false),
            b'1' => Some(true),
            _ => None,
        }
    }

    fn command(&mut self) -> Option<u8> {
        self.skip_separators();
        let c = *self.bytes.get(self.pos)?;
        if c.is_ascii_alphabetic() && c != b'e' && c != b'E' {
            self.pos += 1;
            Some(c)
        } else {
            None
        }
    }

    fn done(&mut self) -> bool {
        self.skip_separators();
        self.pos >= self.bytes.len()
    }
}

struct Builder {
    path: Cf,
    m: [f64; 6],
    current: (f64, f64),
    start: (f64, f64),
}

impl Builder {
    fn new(m: [f64; 6]) -> Self {
        Self { path: Cf(unsafe { CGPathCreateMutable() }), m, current: (0.0, 0.0), start: (0.0, 0.0) }
    }

    fn point(&self, x: f64, y: f64) -> (f64, f64) {
        let m = self.m;
        (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5])
    }

    fn empty(&self) -> bool {
        unsafe { CGPathIsEmpty(self.path.get()) }
    }

    fn move_to(&mut self, x: f64, y: f64) {
        let p = self.point(x, y);
        unsafe { CGPathMoveToPoint(self.path.get(), std::ptr::null(), p.0, p.1) };
        self.current = (x, y);
        self.start = (x, y);
    }

    fn line_to(&mut self, x: f64, y: f64) {
        if self.empty() {
            self.move_to(self.current.0, self.current.1);
        }
        let p = self.point(x, y);
        unsafe { CGPathAddLineToPoint(self.path.get(), std::ptr::null(), p.0, p.1) };
        self.current = (x, y);
    }

    fn cubic(&mut self, x1: f64, y1: f64, x2: f64, y2: f64, x: f64, y: f64) {
        if self.empty() {
            self.move_to(self.current.0, self.current.1);
        }
        let (p, c1, c2) = (self.point(x, y), self.point(x1, y1), self.point(x2, y2));
        unsafe { CGPathAddCurveToPoint(self.path.get(), std::ptr::null(), c1.0, c1.1, c2.0, c2.1, p.0, p.1) };
        self.current = (x, y);
    }

    fn close(&mut self) {
        if !self.empty() {
            unsafe { CGPathCloseSubpath(self.path.get()) };
        }
        self.current = self.start;
    }

    fn ellipse(&mut self, cx: f64, cy: f64, rx: f64, ry: f64) {
        if rx <= 0.0 || ry <= 0.0 {
            return;
        }
        const K: f64 = 0.552_284_749_8;
        let (kx, ky) = (rx * K, ry * K);
        self.move_to(cx + rx, cy);
        self.cubic(cx + rx, cy + ky, cx + kx, cy + ry, cx, cy + ry);
        self.cubic(cx - kx, cy + ry, cx - rx, cy + ky, cx - rx, cy);
        self.cubic(cx - rx, cy - ky, cx - kx, cy - ry, cx, cy - ry);
        self.cubic(cx + kx, cy - ry, cx + rx, cy - ky, cx + rx, cy);
        self.close();
    }

    fn rect(&mut self, x: f64, y: f64, w: f64, h: f64, rx: f64, ry: f64) {
        if w <= 0.0 || h <= 0.0 {
            return;
        }
        if rx <= 0.0 || ry <= 0.0 {
            self.move_to(x, y);
            self.line_to(x + w, y);
            self.line_to(x + w, y + h);
            self.line_to(x, y + h);
            self.close();
            return;
        }
        const K: f64 = 0.552_284_749_8;
        let (kx, ky) = (rx * K, ry * K);
        self.move_to(x + rx, y);
        self.line_to(x + w - rx, y);
        self.cubic(x + w - rx + kx, y, x + w, y + ry - ky, x + w, y + ry);
        self.line_to(x + w, y + h - ry);
        self.cubic(x + w, y + h - ry + ky, x + w - rx + kx, y + h, x + w - rx, y + h);
        self.line_to(x + rx, y + h);
        self.cubic(x + rx - kx, y + h, x, y + h - ry + ky, x, y + h - ry);
        self.line_to(x, y + ry);
        self.cubic(x, y + ry - ky, x + rx - kx, y, x + rx, y);
        self.close();
    }

    /// SVG elliptical arc (F.6.5 endpoint → centre parameterisation), as cubic segments.
    #[allow(clippy::too_many_arguments)]
    fn arc(&mut self, mut rx: f64, mut ry: f64, angle: f64, large: bool, sweep: bool, x: f64, y: f64) {
        let (x0, y0) = self.current;
        if (x0 - x).abs() < 1e-9 && (y0 - y).abs() < 1e-9 {
            return;
        }
        rx = rx.abs();
        ry = ry.abs();
        if rx < 1e-9 || ry < 1e-9 {
            self.line_to(x, y);
            return;
        }
        let (sin, cos) = angle.to_radians().sin_cos();
        let dx = (x0 - x) / 2.0;
        let dy = (y0 - y) / 2.0;
        let x1 = cos * dx + sin * dy;
        let y1 = -sin * dx + cos * dy;
        let lambda = (x1 * x1) / (rx * rx) + (y1 * y1) / (ry * ry);
        if lambda > 1.0 {
            let s = lambda.sqrt();
            rx *= s;
            ry *= s;
        }
        let num = rx * rx * ry * ry - rx * rx * y1 * y1 - ry * ry * x1 * x1;
        let den = rx * rx * y1 * y1 + ry * ry * x1 * x1;
        let mut coef = (num / den).max(0.0).sqrt();
        if large == sweep {
            coef = -coef;
        }
        let cx1 = coef * (rx * y1 / ry);
        let cy1 = coef * -(ry * x1 / rx);
        let cx = cos * cx1 - sin * cy1 + (x0 + x) / 2.0;
        let cy = sin * cx1 + cos * cy1 + (y0 + y) / 2.0;
        let angle_of = |ux: f64, uy: f64, vx: f64, vy: f64| {
            let dot = ux * vx + uy * vy;
            let len = (ux * ux + uy * uy).sqrt() * (vx * vx + vy * vy).sqrt();
            let mut a = (dot / len).clamp(-1.0, 1.0).acos();
            if ux * vy - uy * vx < 0.0 {
                a = -a;
            }
            a
        };
        let theta = angle_of(1.0, 0.0, (x1 - cx1) / rx, (y1 - cy1) / ry);
        let mut delta = angle_of((x1 - cx1) / rx, (y1 - cy1) / ry, (-x1 - cx1) / rx, (-y1 - cy1) / ry);
        if !sweep && delta > 0.0 {
            delta -= std::f64::consts::TAU;
        } else if sweep && delta < 0.0 {
            delta += std::f64::consts::TAU;
        }
        let segments = (delta.abs() / std::f64::consts::FRAC_PI_2).ceil().max(1.0) as usize;
        let step = delta / segments as f64;
        let k = 4.0 / 3.0 * (step / 4.0).tan();
        let mut a = theta;
        let ellipse = |t: f64| {
            let (s, c) = t.sin_cos();
            (cx + rx * c * cos - ry * s * sin, cy + rx * c * sin + ry * s * cos)
        };
        let derivative = |t: f64| {
            let (s, c) = t.sin_cos();
            (-rx * s * cos - ry * c * sin, -rx * s * sin + ry * c * cos)
        };
        for i in 0..segments {
            let b = a + step;
            let p0 = ellipse(a);
            let p3 = if i + 1 == segments { (x, y) } else { ellipse(b) };
            let d0 = derivative(a);
            let d3 = derivative(b);
            self.cubic(p0.0 + k * d0.0, p0.1 + k * d0.1, p3.0 - k * d3.0, p3.1 - k * d3.1, p3.0, p3.1);
            a = b;
        }
    }
}

fn path_data(b: &mut Builder, d: &str) {
    let mut lx = Lexer { bytes: d.as_bytes(), pos: 0 };
    let mut command = b'M';
    // Reflection points for S/s and T/t.
    let mut last_cubic: Option<(f64, f64)> = None;
    let mut last_quad: Option<(f64, f64)> = None;
    while !lx.done() {
        if let Some(c) = lx.command() {
            command = c;
        } else if command == b'Z' || command == b'z' {
            break;
        }
        let rel = command.is_ascii_lowercase();
        let (ox, oy) = if rel { b.current } else { (0.0, 0.0) };
        let mut next_cubic = None;
        let mut next_quad = None;
        match command.to_ascii_uppercase() {
            b'M' => {
                let (Some(x), Some(y)) = (lx.number(), lx.number()) else { break };
                b.move_to(ox + x, oy + y);
                // Further pairs after a moveto are implicit linetos.
                command = if rel { b'l' } else { b'L' };
            }
            b'L' => {
                let (Some(x), Some(y)) = (lx.number(), lx.number()) else { break };
                b.line_to(ox + x, oy + y);
            }
            b'H' => {
                let Some(x) = lx.number() else { break };
                b.line_to(ox + x, b.current.1);
            }
            b'V' => {
                let Some(y) = lx.number() else { break };
                b.line_to(b.current.0, oy + y);
            }
            b'C' => {
                let v: Option<Vec<f64>> = (0..6).map(|_| lx.number()).collect();
                let Some(v) = v else { break };
                b.cubic(ox + v[0], oy + v[1], ox + v[2], oy + v[3], ox + v[4], oy + v[5]);
                next_cubic = Some((ox + v[2], oy + v[3]));
            }
            b'S' => {
                let v: Option<Vec<f64>> = (0..4).map(|_| lx.number()).collect();
                let Some(v) = v else { break };
                let (cx, cy) = b.current;
                let (x1, y1) = last_cubic.map(|(px, py)| (2.0 * cx - px, 2.0 * cy - py)).unwrap_or((cx, cy));
                b.cubic(x1, y1, ox + v[0], oy + v[1], ox + v[2], oy + v[3]);
                next_cubic = Some((ox + v[0], oy + v[1]));
            }
            b'Q' => {
                let v: Option<Vec<f64>> = (0..4).map(|_| lx.number()).collect();
                let Some(v) = v else { break };
                quad(b, ox + v[0], oy + v[1], ox + v[2], oy + v[3]);
                next_quad = Some((ox + v[0], oy + v[1]));
            }
            b'T' => {
                let (Some(x), Some(y)) = (lx.number(), lx.number()) else { break };
                let (cx, cy) = b.current;
                let (qx, qy) = last_quad.map(|(px, py)| (2.0 * cx - px, 2.0 * cy - py)).unwrap_or((cx, cy));
                quad(b, qx, qy, ox + x, oy + y);
                next_quad = Some((qx, qy));
            }
            b'A' => {
                let (Some(rx), Some(ry), Some(angle)) = (lx.number(), lx.number(), lx.number()) else { break };
                let (Some(large), Some(sweep)) = (lx.flag(), lx.flag()) else { break };
                let (Some(x), Some(y)) = (lx.number(), lx.number()) else { break };
                b.arc(rx, ry, angle, large, sweep, ox + x, oy + y);
            }
            b'Z' => b.close(),
            _ => break,
        }
        last_cubic = next_cubic;
        last_quad = next_quad;
    }
}

fn quad(b: &mut Builder, qx: f64, qy: f64, x: f64, y: f64) {
    let (x0, y0) = b.current;
    b.cubic(
        x0 + 2.0 / 3.0 * (qx - x0),
        y0 + 2.0 / 3.0 * (qy - y0),
        x + 2.0 / 3.0 * (qx - x),
        y + 2.0 / 3.0 * (qy - y),
        x,
        y,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_split_on_signs_and_dots() {
        assert_eq!(numbers("1-2.5.5,3e1"), vec![1.0, -2.5, 0.5, 30.0]);
    }

    #[test]
    fn arc_flags_may_touch_numbers() {
        let mut lx = Lexer { bytes: b"011 1", pos: 0 };
        assert_eq!((lx.flag(), lx.flag(), lx.number(), lx.number()), (Some(false), Some(true), Some(1.0), Some(1.0)));
    }

    #[test]
    fn colours() {
        let none = HashMap::new();
        assert!(parse_color("#fff", &none) == Some(Paint::Color(0xffffffff)));
        assert!(parse_color("#CED0D6", &none) == Some(Paint::Color(0xced0d6ff)));
        assert!(parse_color("none", &none) == Some(Paint::None));
    }
}
