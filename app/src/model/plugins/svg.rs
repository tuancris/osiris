//! SVG sanitiser for plugin icons, ported unchanged from the original host
//! (`ide-host/src/plugins/icons.rs`): an allow-list of elements and attributes,
//! and no scripts, event handlers, external references, DTDs or entities.

/// Largest icon accepted (bytes), before sanitising.
pub const MAX_PLUGIN_ICON: usize = 16 << 10;

// ---------------------------------------------------------------------------
// SVG sanitiser

const ELEMENTS: &[&str] = &[
    "svg",
    "g",
    "path",
    "circle",
    "ellipse",
    "line",
    "polyline",
    "polygon",
    "rect",
    "defs",
    "lineargradient",
    "radialgradient",
    "stop",
    "clippath",
    "mask",
    "use",
    "symbol",
    "pattern",
    "text",
    "tspan",
    "filter",
    "fegaussianblur",
    "feoffset",
    "feblend",
    "fecolormatrix",
    "feflood",
    "fecomposite",
    "femerge",
    "femergenode",
    "fedropshadow",
];

/// Dropped with their content: harmless metadata.
const STRIPPED: &[&str] = &["title", "desc", "metadata"];

const ATTRIBUTES: &[&str] = &[
    "id",
    "class",
    "viewbox",
    "width",
    "height",
    "x",
    "y",
    "x1",
    "y1",
    "x2",
    "y2",
    "cx",
    "cy",
    "r",
    "rx",
    "ry",
    "fx",
    "fy",
    "d",
    "points",
    "transform",
    "fill",
    "fill-opacity",
    "fill-rule",
    "clip-rule",
    "clip-path",
    "mask",
    "stroke",
    "stroke-width",
    "stroke-linecap",
    "stroke-linejoin",
    "stroke-miterlimit",
    "stroke-dasharray",
    "stroke-dashoffset",
    "stroke-opacity",
    "opacity",
    "offset",
    "stop-color",
    "stop-opacity",
    "gradientunits",
    "gradienttransform",
    "spreadmethod",
    "patternunits",
    "patterncontentunits",
    "patterntransform",
    "clippathunits",
    "maskunits",
    "maskcontentunits",
    "preserveaspectratio",
    "style",
    "href",
    "xlink:href",
    "xmlns",
    "xmlns:xlink",
    "version",
    "font-family",
    "font-size",
    "font-weight",
    "text-anchor",
    "dominant-baseline",
    "letter-spacing",
    "display",
    "visibility",
    "color",
    "filter",
    "in",
    "in2",
    "result",
    "stddeviation",
    "dx",
    "dy",
    "mode",
    "operator",
    "values",
    "type",
    "flood-color",
    "flood-opacity",
    "k1",
    "k2",
    "k3",
    "k4",
    "filterunits",
    "primitiveunits",
    "vector-effect",
    "shape-rendering",
    "isolation",
    "mix-blend-mode",
];

/// Parses `src` and re-serialises the allow-listed subset. Fails on anything
/// that could execute, fetch or escape (scripts, `foreignObject`, event
/// handlers, external `href`s, `url()` to anything but a local fragment,
/// DTDs, entities, CDATA).
pub fn sanitize_svg(src: &str) -> Result<String, String> {
    let mut out = String::with_capacity(src.len());
    let mut stack: Vec<String> = Vec::new();
    // Depth inside a stripped element (its content is skipped).
    let mut skip_depth = 0usize;
    let mut seen_root = false;
    let mut rest = src;
    while !rest.is_empty() {
        let Some(lt) = rest.find('<') else {
            if skip_depth == 0 && !stack.is_empty() {
                out.push_str(&text(rest)?);
            } else if !rest.trim().is_empty() && stack.is_empty() {
                return Err("text outside the <svg> element".into());
            }
            break;
        };
        if lt > 0 {
            let t = &rest[..lt];
            if skip_depth == 0 && !stack.is_empty() {
                out.push_str(&text(t)?);
            } else if stack.is_empty() && !t.trim().is_empty() {
                return Err("text outside the <svg> element".into());
            }
        }
        rest = &rest[lt..];
        if let Some(after) = rest.strip_prefix("<!--") {
            let end = after.find("-->").ok_or("unterminated comment")?;
            rest = &after[end + 3..];
            continue;
        }
        if rest.starts_with("<?") {
            let end = rest.find("?>").ok_or("unterminated processing instruction")?;
            rest = &rest[end + 2..];
            continue;
        }
        if rest.starts_with("<!") {
            return Err("DTDs, entities and CDATA are not allowed".into());
        }
        if let Some(after) = rest.strip_prefix("</") {
            let end = after.find('>').ok_or("unterminated closing tag")?;
            let name = after[..end].trim().to_ascii_lowercase();
            rest = &after[end + 1..];
            let open = stack.pop().ok_or_else(|| format!("unexpected </{name}>"))?;
            if open != name {
                return Err(format!("</{name}> does not close <{open}>"));
            }
            if skip_depth > 0 {
                skip_depth -= 1;
            } else {
                out.push_str(&format!("</{name}>"));
            }
            continue;
        }
        // Start tag.
        let end = tag_end(rest).ok_or("unterminated tag")?;
        let inner = &rest[1..end];
        rest = &rest[end + 1..];
        let self_closing = inner.trim_end().ends_with('/');
        let inner = inner.trim_end().trim_end_matches('/');
        let name_end = inner.find(|c: char| c.is_whitespace()).unwrap_or(inner.len());
        let raw_name = &inner[..name_end];
        let name = raw_name.to_ascii_lowercase();
        if name.is_empty() {
            return Err("empty tag".into());
        }
        if stack.is_empty() {
            if seen_root || name != "svg" {
                return Err("the file must contain exactly one <svg> element".into());
            }
            seen_root = true;
        }
        if !self_closing {
            stack.push(name.clone());
        }
        if skip_depth > 0 {
            if !self_closing {
                skip_depth += 1;
            }
            continue;
        }
        if STRIPPED.contains(&name.as_str()) || name.contains(':') {
            // Editor metadata (sodipodi:namedview) or descriptive text.
            if !self_closing {
                skip_depth = 1;
            }
            continue;
        }
        if !ELEMENTS.contains(&name.as_str()) {
            return Err(format!("<{raw_name}> is not allowed"));
        }
        out.push('<');
        out.push_str(raw_name);
        for (attr, value) in attributes(&inner[name_end..])? {
            let key = attr.to_ascii_lowercase();
            if key.starts_with("on") {
                return Err(format!("event handler {attr} is not allowed"));
            }
            if key.contains(':') && !matches!(key.as_str(), "xlink:href" | "xmlns:xlink") {
                continue; // inkscape:label, sodipodi:docname, …
            }
            if !ATTRIBUTES.contains(&key.as_str()) && !key.starts_with("data-") && !key.starts_with("aria-") {
                return Err(format!("attribute {attr} is not allowed"));
            }
            check_value(&key, &value).map_err(|e| format!("{attr}: {e}"))?;
            out.push(' ');
            out.push_str(&attr);
            out.push_str("=\"");
            out.push_str(&escape(&value));
            out.push('"');
        }
        out.push_str(if self_closing { "/>" } else { ">" });
    }
    if !stack.is_empty() {
        return Err(format!("<{}> is not closed", stack.last().map(String::as_str).unwrap_or("?")));
    }
    if !seen_root {
        return Err("no <svg> element".into());
    }
    Ok(out)
}

/// Index of the `>` ending the tag at the start of `s`, skipping quoted values.
fn tag_end(s: &str) -> Option<usize> {
    let mut quote: Option<char> = None;
    for (i, c) in s.char_indices().skip(1) {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '>') => return Some(i),
            (None, '<') => return None,
            _ => {}
        }
    }
    None
}

fn attributes(s: &str) -> Result<Vec<(String, String)>, String> {
    let mut out = Vec::new();
    let mut rest = s.trim_start();
    while !rest.is_empty() {
        let eq = rest.find('=').ok_or_else(|| format!("attribute without value near {:?}", clip(rest)))?;
        let name = rest[..eq].trim();
        if name.is_empty() || name.contains(|c: char| c.is_whitespace() || c == '"' || c == '\'') {
            return Err(format!("malformed attribute near {:?}", clip(rest)));
        }
        let after = rest[eq + 1..].trim_start();
        let quote = after.chars().next().filter(|c| *c == '"' || *c == '\'').ok_or("unquoted attribute value")?;
        let close = after[1..].find(quote).ok_or("unterminated attribute value")?;
        let value = decode_entities(&after[1..1 + close])?;
        if out.iter().any(|(n, _): &(String, String)| n.eq_ignore_ascii_case(name)) {
            return Err(format!("duplicate attribute {name}"));
        }
        out.push((name.to_owned(), value));
        rest = after[close + 2..].trim_start();
    }
    Ok(out)
}

fn check_value(key: &str, value: &str) -> Result<(), String> {
    let lower = value.to_ascii_lowercase();
    if matches!(key, "href" | "xlink:href") {
        return if value.starts_with('#') { Ok(()) } else { Err("only local references (#id) are allowed".into()) };
    }
    if key == "xmlns" || key == "xmlns:xlink" {
        return Ok(());
    }
    if lower.contains("javascript:")
        || lower.contains("expression(")
        || lower.contains("@import")
        // These CSS image/URL functions accept bare strings, bypassing url().
        || ["image(", "image-set(", "src("].iter().any(|function| lower.contains(function))
        || value.contains('\\')
    {
        return Err("unsafe value".into());
    }
    let mut rest = lower.as_str();
    while let Some(i) = rest.find("url(") {
        let inner = rest[i + 4..].trim_start().trim_start_matches(['"', '\'']);
        if !inner.starts_with('#') {
            return Err("url() may only reference a local fragment".into());
        }
        rest = &rest[i + 4..];
    }
    Ok(())
}

fn decode_entities(s: &str) -> Result<String, String> {
    if !s.contains('&') {
        return Ok(s.to_owned());
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        let semi = rest[i..].find(';').ok_or("unterminated entity")?;
        let ent = &rest[i + 1..i + semi];
        let c = match ent {
            "amp" => '&',
            "lt" => '<',
            "gt" => '>',
            "quot" => '"',
            "apos" => '\'',
            _ => {
                let code = if let Some(hex) = ent.strip_prefix("#x").or_else(|| ent.strip_prefix("#X")) {
                    u32::from_str_radix(hex, 16).ok()
                } else if let Some(dec) = ent.strip_prefix('#') {
                    dec.parse().ok()
                } else {
                    None
                };
                code.and_then(char::from_u32).ok_or_else(|| format!("entity &{ent}; is not allowed"))?
            }
        };
        out.push(c);
        rest = &rest[i + semi + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

fn text(t: &str) -> Result<String, String> {
    Ok(escape(&decode_entities(t)?))
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn clip(s: &str) -> &str {
    let mut end = s.len().min(24);
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}
