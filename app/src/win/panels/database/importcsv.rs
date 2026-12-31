//! Reads CSV and TSV files of any size record by record: UTF-8 with or without a byte order mark
//! and UTF-16, quoted fields with separators and line breaks in them. Every record knows its line.

use ide_db::import::{ImportBatch, ImportError};
use std::io::Read;

/// Rows and bytes of one batch on the way to the database.
const BATCH_ROWS: usize = 2000;
const BATCH_BYTES: usize = 1 << 20;
/// A longer field means a quote that is never closed.
const FIELD_MAX: usize = 64 << 20;

pub const SEPARATORS: [(char, &str); 4] = [(',', "Comma"), ('\t', "Tab"), (';', "Semicolon"), ('|', "Pipe")];
pub const QUOTES: [(Option<char>, &str); 3] = [(Some('"'), "Double quote"), (Some('\''), "Single quote"), (None, "None")];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Encoding {
    Utf8,
    Utf8Bom,
    Utf16Le,
    Utf16Be,
}

impl Encoding {
    pub fn label(self) -> &'static str {
        match self {
            Self::Utf8 => "UTF-8",
            Self::Utf8Bom => "UTF-8 with BOM",
            Self::Utf16Le => "UTF-16 LE",
            Self::Utf16Be => "UTF-16 BE",
        }
    }

    /// The encoding of a file that starts with `b`, and the length of its byte order mark.
    pub fn of(b: &[u8]) -> Result<(Self, usize), String> {
        match b {
            [b'P', b'K', 3, 4, ..] => return Err("This is an Excel workbook or a ZIP file. Save the sheet as \"CSV UTF-8\" first.".into()),
            [0xFF, 0xFE, 0, 0, ..] | [0, 0, 0xFE, 0xFF, ..] => return Err("UTF-32 files cannot be read. Save the file as UTF-8 first.".into()),
            [0xEF, 0xBB, 0xBF, ..] => return Ok((Self::Utf8Bom, 3)),
            [0xFF, 0xFE, ..] => return Ok((Self::Utf16Le, 2)),
            [0xFE, 0xFF, ..] => return Ok((Self::Utf16Be, 2)),
            _ => {}
        }
        // UTF-16 without a mark: the high bytes of the separators and digits are zero.
        let sample = &b[..b.len().min(4096)];
        let zeros = |from: usize| sample.iter().skip(from).step_by(2).filter(|b| **b == 0).count();
        let (even, odd) = (zeros(0), zeros(1));
        match (even, odd) {
            (0, 0) => Ok((Self::Utf8, 0)),
            (0, n) if n * 8 > sample.len() => Ok((Self::Utf16Le, 0)),
            (n, 0) if n * 8 > sample.len() => Ok((Self::Utf16Be, 0)),
            _ => Err("This is not a text file.".into()),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Options {
    pub separator: char,
    pub quote: Option<char>,
    pub header: bool,
    pub empty_null: bool,
}

#[derive(Default, Debug, PartialEq)]
pub struct Record {
    /// Where it starts, from 1.
    pub line: u64,
    pub cells: Vec<String>,
}

fn fail(line: u64, message: impl Into<String>) -> ImportError {
    ImportError { lines: Some((line, line)), message: message.into(), ..Default::default() }
}

fn io(e: std::io::Error) -> ImportError {
    ImportError { message: format!("Cannot read the file: {e}"), ..Default::default() }
}

pub struct Reader<R> {
    src: R,
    pub encoding: Encoding,
    separator: u8,
    quote: Option<u8>,
    raw: Vec<u8>,
    /// Decoded text and how much of it is parsed.
    text: Vec<u8>,
    at: usize,
    eof: bool,
    line: u64,
    /// The last byte was `\r`: a `\n` belongs to the same line end.
    cr: bool,
    /// Bytes of the file read so far.
    pub bytes: u64,
}

impl<R: Read> Reader<R> {
    pub fn new(src: R, o: &Options) -> Result<Self, ImportError> {
        let mut r = Self {
            src,
            encoding: Encoding::Utf8,
            separator: o.separator as u8,
            quote: o.quote.map(|q| q as u8),
            raw: Vec::new(),
            text: Vec::new(),
            at: 0,
            eof: false,
            line: 1,
            cr: false,
            bytes: 0,
        };
        r.fill()?;
        let (encoding, skip) = Encoding::of(&r.raw).map_err(|message| ImportError { message, ..Default::default() })?;
        r.encoding = encoding;
        r.raw.drain(..skip);
        r.decode()?;
        Ok(r)
    }

    fn fill(&mut self) -> Result<(), ImportError> {
        let n = (&mut self.src).take(64 << 10).read_to_end(&mut self.raw).map_err(io)?;
        self.bytes += n as u64;
        self.eof = n == 0;
        Ok(())
    }

    /// Turns the raw bytes into text; an unfinished character waits for the next ones.
    fn decode(&mut self) -> Result<(), ImportError> {
        self.text.clear();
        self.at = 0;
        let wrong = |line: u64, before: &[u8], what: &str| {
            fail(line + before.iter().filter(|b| **b == b'\n').count() as u64, format!("the text is not valid {what}. Save the file as UTF-8 first."))
        };
        let big = match self.encoding {
            Encoding::Utf8 | Encoding::Utf8Bom => {
                let good = match std::str::from_utf8(&self.raw) {
                    Ok(_) => self.raw.len(),
                    Err(e) if e.error_len().is_some() || self.eof => return Err(wrong(self.line, &self.raw[..e.valid_up_to()], "UTF-8")),
                    Err(e) => e.valid_up_to(),
                };
                let rest = self.raw.split_off(good);
                self.text = std::mem::replace(&mut self.raw, rest);
                return Ok(());
            }
            Encoding::Utf16Be => true,
            Encoding::Utf16Le => false,
        };
        let mut n = self.raw.len() / 2;
        let unit = |i: usize| {
            let b = [self.raw[2 * i], self.raw[2 * i + 1]];
            if big { u16::from_be_bytes(b) } else { u16::from_le_bytes(b) }
        };
        if !self.eof && n > 0 && (0xD800..0xDC00).contains(&unit(n - 1)) {
            n -= 1;
        }
        let mut text = String::with_capacity(n);
        for c in char::decode_utf16((0..n).map(unit)) {
            match c {
                Ok(c) => text.push(c),
                Err(_) => return Err(wrong(self.line, text.as_bytes(), "UTF-16")),
            }
        }
        if self.eof && self.raw.len() % 2 == 1 {
            return Err(wrong(self.line, text.as_bytes(), "UTF-16"));
        }
        self.raw.drain(..2 * n);
        self.text = text.into_bytes();
        Ok(())
    }

    /// The next byte of text, `None` at the end.
    fn peek(&mut self) -> Result<Option<u8>, ImportError> {
        while self.at == self.text.len() {
            if self.eof {
                return Ok(None);
            }
            self.fill()?;
            self.decode()?;
        }
        Ok(Some(self.text[self.at]))
    }

    fn take(&mut self, b: u8) {
        self.at += 1;
        if b == b'\n' && !self.cr || b == b'\r' {
            self.line += 1;
        }
        self.cr = b == b'\r';
    }

    /// The next record; blank lines and rows of empty fields are skipped.
    pub fn next(&mut self) -> Result<Option<Record>, ImportError> {
        loop {
            let Some(r) = self.record()? else { return Ok(None) };
            if r.cells.iter().any(|c| !c.is_empty()) {
                return Ok(Some(r));
            }
        }
    }

    fn record(&mut self) -> Result<Option<Record>, ImportError> {
        if self.cr && self.peek()? == Some(b'\n') {
            self.take(b'\n');
        }
        if self.peek()?.is_none() {
            return Ok(None);
        }
        let mut out = Record { line: self.line, cells: vec![] };
        let mut field: Vec<u8> = Vec::new();
        // The line of an open quote.
        let mut open = None;
        let mut start = true;
        let mut push = |field: &mut Vec<u8>| {
            // Cut at ASCII bytes only, so the text stays valid.
            out.cells.push(String::from_utf8(std::mem::take(field)).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned()));
        };
        loop {
            let Some(b) = self.peek()? else {
                if let Some(line) = open {
                    return Err(fail(line, "a quote is opened here and never closed"));
                }
                push(&mut field);
                return Ok(Some(out));
            };
            self.take(b);
            if open.is_some() {
                if Some(b) != self.quote {
                    field.push(b);
                    if field.len() > FIELD_MAX {
                        return Err(fail(open.unwrap_or(0), "a quote is opened here and not closed within 64 MB"));
                    }
                } else if self.peek()? == self.quote {
                    self.take(b);
                    field.push(b);
                } else {
                    open = None;
                }
            } else if start && Some(b) == self.quote {
                open = Some(self.line);
                start = false;
            } else if b == self.separator {
                push(&mut field);
                start = true;
            } else if b == b'\n' || b == b'\r' {
                push(&mut field);
                return Ok(Some(out));
            } else {
                field.push(b);
                start = false;
            }
        }
    }
}

/// The separator that occurs most often outside quotes in the first record; a comma on a tie.
pub fn guess_separator(text: &str) -> char {
    let mut counts = [0usize; SEPARATORS.len()];
    let (mut quoted, mut start) = (false, true);
    for c in text.chars() {
        if quoted {
            quoted = c != '"';
        } else if c == '\n' || c == '\r' {
            break;
        } else if let Some(i) = SEPARATORS.iter().position(|s| s.0 == c) {
            counts[i] += 1;
            start = true;
            continue;
        } else {
            quoted = start && c == '"';
        }
        start = false;
    }
    let mut best = 0;
    for (i, n) in counts.iter().enumerate() {
        if *n > counts[best] {
            best = i;
        }
    }
    SEPARATORS[best].0
}

/// What the dialog shows of a file.
#[derive(Default, Debug)]
pub struct Preview {
    pub encoding: Option<Encoding>,
    pub separator: Option<char>,
    /// With the header, when there is one.
    pub records: Vec<Record>,
    pub size: u64,
}

/// Reads the first records. Without a separator the best one is guessed.
pub fn preview(path: &std::path::Path, o: &Options, separator: Option<char>, rows: usize) -> Result<Preview, String> {
    const PART: u64 = 1 << 20;
    let open = || std::fs::File::open(path).map_err(|e| format!("Cannot read the file: {e}"));
    let size = open()?.metadata().map_err(|e| e.to_string())?.len();
    let mut o = *o;
    if separator.is_none() {
        let r = Reader::new(open()?.take(PART), &o).map_err(|e| e.to_string())?;
        o.separator = guess_separator(&String::from_utf8_lossy(&r.text));
    }
    let mut r = Reader::new(open()?.take(PART), &o).map_err(|e| e.to_string())?;
    let mut out = Preview { encoding: Some(r.encoding), separator: Some(o.separator), records: vec![], size };
    while out.records.len() < rows {
        match r.next() {
            Ok(Some(rec)) => {
                // Cut off by the size of the preview, not by the file.
                if r.eof && size > PART && !out.records.is_empty() {
                    break;
                }
                out.records.push(rec);
            }
            Ok(None) => break,
            Err(_) if size > PART && !out.records.is_empty() => break,
            Err(e) => return Err(e.to_string()),
        }
    }
    Ok(out)
}

/// Reads the whole file and hands it over in batches: `map` gives the file column of each value.
/// Stops when the receiver is gone.
pub fn feed(path: &std::path::Path, o: &Options, map: &[usize], bytes: &std::sync::atomic::AtomicU64, mut send: impl FnMut(Result<ImportBatch, ImportError>) -> bool) {
    let mut run = || -> Result<(), ImportError> {
        let mut r = Reader::new(std::fs::File::open(path).map_err(io)?, o)?;
        let mut width = 0;
        let mut batch = ImportBatch::default();
        let mut size = 0;
        while let Some(mut rec) = r.next()? {
            if width == 0 {
                width = rec.cells.len();
                if o.header {
                    continue;
                }
            }
            let n = rec.cells.len();
            // More fields than columns mean a missing quote; empty ones at the end do no harm.
            if n < width || rec.cells[width..].iter().any(|c| !c.is_empty()) {
                return Err(fail(rec.line, format!("{n} fields instead of {width}. Check the separator and the quotes.")));
            }
            let row: Vec<Option<String>> = map.iter().map(|&i| Some(std::mem::take(&mut rec.cells[i])).filter(|v| !(o.empty_null && v.is_empty()))).collect();
            size += row.iter().flatten().map(String::len).sum::<usize>() + 16;
            batch.lines.push(rec.line);
            batch.rows.push(row);
            if batch.rows.len() == BATCH_ROWS || size > BATCH_BYTES {
                bytes.store(r.bytes, std::sync::atomic::Ordering::Relaxed);
                size = 0;
                if !send(Ok(std::mem::take(&mut batch))) {
                    return Ok(());
                }
            }
        }
        bytes.store(r.bytes, std::sync::atomic::Ordering::Relaxed);
        if batch.rows.is_empty() || send(Ok(batch)) {
            send(Ok(ImportBatch::default()));
        }
        Ok(())
    };
    if let Err(e) = run() {
        send(Err(e));
    }
}

/// `Unit Price` and `unit_price` are the same column.
fn plain(name: &str) -> String {
    name.trim().to_lowercase().chars().map(|c| if c.is_alphanumeric() { c } else { '_' }).collect()
}

/// The table column of each file column: by name with a header, else by position.
pub fn map_columns(first: &[String], header: bool, columns: &[String]) -> Vec<Option<usize>> {
    if !header {
        return (0..first.len()).map(|i| Some(i).filter(|i| *i < columns.len())).collect();
    }
    let mut used = vec![false; columns.len()];
    let mut out = vec![None; first.len()];
    for exact in [true, false] {
        for (i, h) in first.iter().enumerate().filter(|(_, h)| !h.trim().is_empty()) {
            let same = |c: &String| if exact { c.eq_ignore_ascii_case(h.trim()) } else { plain(c) == plain(h) };
            if out[i].is_none()
                && let Some(k) = (0..columns.len()).find(|&k| !used[k] && same(&columns[k]))
            {
                (out[i], used[k]) = (Some(k), true);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const O: Options = Options { separator: ',', quote: Some('"'), header: true, empty_null: true };

    /// Hands out one byte at a time: every state survives the edge of a block.
    struct Drip<'a>(&'a [u8]);
    impl Read for Drip<'_> {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            let n = self.0.len().min(1).min(buf.len());
            buf[..n].copy_from_slice(&self.0[..n]);
            self.0 = &self.0[n..];
            Ok(n)
        }
    }

    fn all(b: &[u8], o: &Options) -> Result<Vec<(u64, Vec<String>)>, String> {
        let mut r = Reader::new(Drip(b), o).map_err(|e| e.to_string())?;
        let mut out = vec![];
        while let Some(r) = r.next().map_err(|e| e.to_string())? {
            out.push((r.line, r.cells));
        }
        Ok(out)
    }

    fn row(line: u64, cells: &[&str]) -> (u64, Vec<String>) {
        (line, cells.iter().map(|s| s.to_string()).collect())
    }

    #[test]
    fn records_with_quotes_and_line_breaks() {
        let text = "id,name\r\n1,\"a \"\"b\"\", c\"\r\n\r\n2,\"two\r\nlines\"\n3,Hà Nội\r,,\n4,x\"y";
        let want = vec![row(1, &["id", "name"]), row(2, &["1", "a \"b\", c"]), row(4, &["2", "two\r\nlines"]), row(6, &["3", "Hà Nội"]), row(8, &["4", "x\"y"])];
        assert_eq!(all(text.as_bytes(), &O).unwrap(), want);
        let bom = [b"\xEF\xBB\xBF".as_slice(), text.as_bytes()].concat();
        assert_eq!(all(&bom, &O).unwrap(), want);
        for big in [false, true] {
            for mark in [true, false] {
                let units = mark.then_some(0xFEFF).into_iter().chain(text.encode_utf16());
                let b: Vec<u8> = units.flat_map(|u: u16| if big { u.to_be_bytes() } else { u.to_le_bytes() }).collect();
                assert_eq!(all(&b, &O).unwrap(), want, "{big} {mark}");
            }
        }
        let o = Options { separator: ';', quote: None, ..O };
        assert_eq!(all(b"a;\"b\n", &o).unwrap(), [row(1, &["a", "\"b"])]);
    }

    #[test]
    fn unreadable_files_say_why() {
        assert_eq!(all(b"a,b\n1,\"x\ny", &O).unwrap_err(), "Line 2: a quote is opened here and never closed");
        assert!(all(b"a,b\n1,H\xE0 N\xF4i\n", &O).unwrap_err().starts_with("Line 2: the text is not valid UTF-8"));
        assert!(all(b"PK\x03\x04zip", &O).unwrap_err().contains("CSV UTF-8"));
        assert!(all(&[1, 0, 0, 0, 7, 7, 0, 0], &O).unwrap_err().contains("not a text file"));
    }

    #[test]
    fn separators_and_mapping() {
        assert_eq!(guess_separator("a;\"x,y,z\";c\n,,,,"), ';');
        assert_eq!(guess_separator("a\tb"), '\t');
        assert_eq!(guess_separator("a"), ',');
        let names = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let columns = names(&["id", "name", "unit_price"]);
        assert_eq!(map_columns(&names(&["Unit Price", "NAME", "other", "name"]), true, &columns), [Some(2), Some(1), None, None]);
        assert_eq!(map_columns(&names(&["1", "2", "3", "4"]), false, &columns), [Some(0), Some(1), Some(2), None]);
    }
}
