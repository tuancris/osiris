//! View as Table (OpenIDEA's `tableView.ts`, PyCharm's View as DataFrame / Array): one page of a
//! pandas DataFrame / Series or numpy array at a time, read with `evaluate` in the paused frame.
//! The program slices the object itself, so only the rows and columns shown cross the wire.

use serde::Deserialize;

pub const ROW_PAGE: usize = 100;
pub const COLUMN_PAGE: usize = 30;

/// The name in "View as …" for a type debugpy reports; `None` for values without a table.
pub fn table_name(ty: &str) -> Option<&'static str> {
    match ty {
        "DataFrame" => Some("DataFrame"),
        "Series" => Some("Series"),
        "ndarray" => Some("Array"),
        _ => None,
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Page {
    /// `frame`, `series` or `array`.
    pub kind: String,
    pub shape: Vec<usize>,
    pub rows: usize,
    pub columns: usize,
    /// One per shown column for a DataFrame, else the object's own.
    pub dtypes: Vec<String>,
    pub headers: Vec<String>,
    pub index: Vec<String>,
    pub cells: Vec<Vec<String>>,
}

/// Runs in the debugged program. Cells are cut so one huge cell can't flood the reply.
const HELPER: &str = r#"
def f(o, r0, nr, c0, nc):
    import json
    s = lambda v: str(v)[:200]
    try:
        if hasattr(o, 'iloc') and hasattr(o, 'columns'):
            k, d = 'frame', o.iloc[r0:r0 + nr, c0:c0 + nc]
            R, C = o.shape
            dt, h = [str(x) for x in d.dtypes], [s(c) for c in d.columns]
            idx, cells = [s(i) for i in d.index], [[s(v) for v in r] for r in d.itertuples(index=False, name=None)]
        elif hasattr(o, 'iloc'):
            k, d = 'series', o.iloc[r0:r0 + nr]
            R, C = len(o), 1
            dt, h = [str(o.dtype)], ['' if o.name is None else s(o.name)]
            idx, cells = [s(i) for i in d.index], [[s(v)] for v in d]
        elif hasattr(o, 'ndim') and hasattr(o, 'dtype'):
            if o.ndim > 2:
                return json.dumps({'error': 'ndim', 'ndim': o.ndim})
            k, a = 'array', (o.reshape(1, 1) if o.ndim == 0 else o)
            R, C = a.shape[0], (a.shape[1] if a.ndim == 2 else 1)
            d = a[r0:r0 + nr, c0:c0 + nc] if a.ndim == 2 else a[r0:r0 + nr].reshape(-1, 1)
            dt, h = [str(o.dtype)], [str(c0 + j) for j in range(d.shape[1])] if a.ndim == 2 else ['0']
            idx, cells = [str(r0 + i) for i in range(d.shape[0])], [[s(v) for v in r] for r in d]
        else:
            return json.dumps({'error': 'type'})
        return json.dumps({'kind': k, 'shape': list(o.shape), 'rows': R, 'columns': C, 'dtypes': dt,
                           'headers': h, 'index': idx, 'cells': cells})
    except Exception as e:
        return json.dumps({'error': '%s: %s' % (type(e).__name__, e)})
"#;

/// One expression (`evaluate` takes no statements): it defines the helper in a namespace of its
/// own and calls it. `expr` is an argument, outside the lambda, whose body can't see the locals.
pub fn expression(expr: &str, row: usize, column: usize) -> String {
    let helper = serde_json::to_string(HELPER).unwrap_or_default();
    format!("(lambda g, o: (exec({helper}, g), g['f'](o, {row}, {ROW_PAGE}, {column}, {COLUMN_PAGE}))[1])({{}}, ({expr}))")
}

/// `text` is the helper's JSON; anything else is the adapter's own error text.
pub fn parse(text: &str) -> Result<Page, String> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(text) else { return Err(text.to_owned()) };
    match v["error"].as_str() {
        Some("type") => Err("Not a pandas DataFrame or Series, or a numpy array".into()),
        Some("ndim") => Err(format!("A {}-dimensional array can't be shown as a table: view a 2-D slice, e.g. a[0]", v["ndim"])),
        Some(e) => Err(e.to_owned()),
        None => serde_json::from_value(v).map_err(|e| e.to_string()),
    }
}

/// `at` moved back onto the object when a step left it with fewer rows or columns.
pub fn clamp(at: usize, total: usize, page: usize) -> usize {
    if at < total { at } else { total.saturating_sub(1) / page * page }
}

#[test]
fn pages_parse_and_clamp() {
    let p = parse(r#"{"kind":"frame","shape":[2,1],"rows":2,"columns":1,"dtypes":["int64"],"headers":["a"],"index":["x","y"],"cells":[["1"],["2"]]}"#).unwrap();
    assert_eq!((p.rows, p.cells[1][0].as_str()), (2, "2"));
    assert!(parse(r#"{"error":"ndim","ndim":3}"#).unwrap_err().starts_with("A 3-dimensional"));
    assert_eq!(parse("name 'x' is not defined").unwrap_err(), "name 'x' is not defined");
    assert_eq!((clamp(200, 250, 100), clamp(300, 250, 100), clamp(100, 100, 100), clamp(100, 0, 100)), (200, 200, 0, 0));
    assert!(!expression("df", 0, 0).contains('\n'));
}
