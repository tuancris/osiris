//! `windows::core`: strings, results and errors.

use std::fmt;

#[derive(Clone, Copy, Default, PartialEq, Eq, Hash, Debug)]
#[repr(transparent)]
pub struct HRESULT(pub i32);

pub const E_FAIL: HRESULT = HRESULT(0x8000_4005_u32 as i32);
pub const E_NOTIMPL: HRESULT = HRESULT(0x8000_4001_u32 as i32);
pub const E_INVALIDARG: HRESULT = HRESULT(0x8007_0057_u32 as i32);

impl HRESULT {
    pub fn is_ok(self) -> bool {
        self.0 >= 0
    }
    pub fn is_err(self) -> bool {
        self.0 < 0
    }
    pub fn ok(self) -> Result<()> {
        if self.is_ok() { Ok(()) } else { Err(Error::from_hresult(self)) }
    }
    pub fn message(self) -> String {
        format!("error 0x{:08X}", self.0 as u32)
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct Error {
    code: HRESULT,
    message: String,
}

impl Error {
    pub fn new(code: HRESULT, message: impl Into<String>) -> Self {
        Self { code, message: message.into() }
    }
    pub fn from_hresult(code: HRESULT) -> Self {
        Self { code, message: String::new() }
    }
    pub fn empty() -> Self {
        Self::from_hresult(E_FAIL)
    }
    /// The calling thread's last error (`errno` on macOS).
    pub fn from_thread() -> Self {
        let e = std::io::Error::last_os_error();
        Self { code: HRESULT(e.raw_os_error().unwrap_or(1) | 0x8007_0000_u32 as i32), message: e.to_string() }
    }
    pub fn from_win32() -> Self {
        Self::from_thread()
    }
    pub fn code(&self) -> HRESULT {
        self.code
    }
    pub fn message(&self) -> String {
        if self.message.is_empty() { self.code.message() } else { self.message.clone() }
    }
}

impl fmt::Debug for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Error({:#010X}, {:?})", self.code.0 as u32, self.message)
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message())
    }
}

impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Self::new(E_FAIL, e.to_string())
    }
}

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Clone, Copy, Default, PartialEq, Eq, Hash, Debug)]
#[repr(transparent)]
pub struct BOOL(pub i32);

impl BOOL {
    pub fn as_bool(self) -> bool {
        self.0 != 0
    }
    pub fn ok(self) -> Result<()> {
        if self.as_bool() { Ok(()) } else { Err(Error::from_thread()) }
    }
    pub fn unwrap(self) {
        self.ok().unwrap()
    }
}

impl From<bool> for BOOL {
    fn from(b: bool) -> Self {
        BOOL(b as i32)
    }
}

impl From<BOOL> for bool {
    fn from(b: BOOL) -> Self {
        b.as_bool()
    }
}

impl PartialEq<bool> for BOOL {
    fn eq(&self, other: &bool) -> bool {
        self.as_bool() == *other
    }
}

/// A NUL-terminated UTF-16 string the callee only reads.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[repr(transparent)]
pub struct PCWSTR(pub *const u16);

impl Default for PCWSTR {
    fn default() -> Self {
        Self::null()
    }
}

impl PCWSTR {
    pub const fn null() -> Self {
        Self(std::ptr::null())
    }
    pub const fn from_raw(p: *const u16) -> Self {
        Self(p)
    }
    pub fn is_null(&self) -> bool {
        self.0.is_null()
    }
    pub fn as_ptr(&self) -> *const u16 {
        self.0
    }
    /// The units before the NUL. Integer resources (`MAKEINTRESOURCE`, below 0x10000) are empty.
    pub unsafe fn as_wide(&self) -> &[u16] {
        unsafe { wide_slice(self.0) }
    }
    pub unsafe fn to_string(&self) -> std::result::Result<String, std::string::FromUtf16Error> {
        String::from_utf16(unsafe { self.as_wide() })
    }
    pub unsafe fn to_hstring(&self) -> HSTRING {
        HSTRING::from_wide(unsafe { self.as_wide() })
    }
    pub(crate) fn lossy(&self) -> String {
        String::from_utf16_lossy(unsafe { self.as_wide() })
    }
}

/// A NUL-terminated UTF-16 string the callee may write.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[repr(transparent)]
pub struct PWSTR(pub *mut u16);

impl Default for PWSTR {
    fn default() -> Self {
        Self::null()
    }
}

impl PWSTR {
    pub const fn null() -> Self {
        Self(std::ptr::null_mut())
    }
    pub const fn from_raw(p: *mut u16) -> Self {
        Self(p)
    }
    pub fn is_null(&self) -> bool {
        self.0.is_null()
    }
    pub fn as_ptr(&self) -> *mut u16 {
        self.0
    }
    pub unsafe fn as_wide(&self) -> &[u16] {
        unsafe { wide_slice(self.0) }
    }
    pub unsafe fn to_string(&self) -> std::result::Result<String, std::string::FromUtf16Error> {
        String::from_utf16(unsafe { self.as_wide() })
    }
}

/// An owned UTF-16 string with a trailing NUL.
#[derive(Clone, PartialEq, Eq, Hash, Default)]
pub struct HSTRING(Vec<u16>);

impl HSTRING {
    pub fn new() -> Self {
        Self(vec![0])
    }
    pub fn from_wide(w: &[u16]) -> Self {
        Self(w.iter().copied().chain(Some(0)).collect())
    }
    pub fn as_ptr(&self) -> *const u16 {
        static EMPTY: [u16; 1] = [0];
        if self.0.is_empty() { EMPTY.as_ptr() } else { self.0.as_ptr() }
    }
    pub fn as_wide(&self) -> &[u16] {
        match self.0.split_last() {
            Some((_, rest)) => rest,
            None => &[],
        }
    }
    pub fn is_empty(&self) -> bool {
        self.as_wide().is_empty()
    }
    pub fn len(&self) -> usize {
        self.as_wide().len()
    }
    pub fn to_string_lossy(&self) -> String {
        String::from_utf16_lossy(self.as_wide())
    }
    pub fn to_os_string(&self) -> std::ffi::OsString {
        self.to_string_lossy().into()
    }
}

impl fmt::Display for HSTRING {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_string_lossy())
    }
}

impl fmt::Debug for HSTRING {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?}", self.to_string_lossy())
    }
}

impl From<&str> for HSTRING {
    fn from(s: &str) -> Self {
        Self(s.encode_utf16().chain(Some(0)).collect())
    }
}
impl From<String> for HSTRING {
    fn from(s: String) -> Self {
        Self::from(s.as_str())
    }
}
impl From<&String> for HSTRING {
    fn from(s: &String) -> Self {
        Self::from(s.as_str())
    }
}
impl From<&std::path::Path> for HSTRING {
    fn from(p: &std::path::Path) -> Self {
        Self::from(p.to_string_lossy().as_ref())
    }
}
impl From<&std::path::PathBuf> for HSTRING {
    fn from(p: &std::path::PathBuf) -> Self {
        Self::from(p.as_path())
    }
}
impl From<std::path::PathBuf> for HSTRING {
    fn from(p: std::path::PathBuf) -> Self {
        Self::from(p.as_path())
    }
}
impl From<&std::ffi::OsStr> for HSTRING {
    fn from(p: &std::ffi::OsStr) -> Self {
        Self::from(p.to_string_lossy().as_ref())
    }
}
impl From<std::ffi::OsString> for HSTRING {
    fn from(p: std::ffi::OsString) -> Self {
        Self::from(p.as_os_str())
    }
}
impl From<&HSTRING> for HSTRING {
    fn from(h: &HSTRING) -> Self {
        h.clone()
    }
}

/// A string argument: `PCWSTR`, `&HSTRING`, `w!(…)` or a Rust string.
pub trait Param<T> {
    fn param(self) -> T;
}

/// Owned or borrowed UTF-16 text passed to a shim function.
pub struct WideArg(pub(crate) Option<HSTRING>, pub(crate) PCWSTR);

impl WideArg {
    pub fn string(&self) -> String {
        match &self.0 {
            Some(h) => h.to_string_lossy(),
            None => self.1.lossy(),
        }
    }
    pub fn is_null(&self) -> bool {
        self.0.is_none() && self.1.is_null()
    }
}

impl Param<WideArg> for PCWSTR {
    fn param(self) -> WideArg {
        WideArg(None, self)
    }
}
impl Param<WideArg> for &HSTRING {
    fn param(self) -> WideArg {
        WideArg(Some(self.clone()), PCWSTR::null())
    }
}
impl Param<WideArg> for HSTRING {
    fn param(self) -> WideArg {
        WideArg(Some(self), PCWSTR::null())
    }
}
impl Param<WideArg> for &str {
    fn param(self) -> WideArg {
        WideArg(Some(HSTRING::from(self)), PCWSTR::null())
    }
}
impl Param<WideArg> for PWSTR {
    fn param(self) -> WideArg {
        WideArg(None, PCWSTR(self.0))
    }
}

/// COM interfaces cast to each other; nothing here is COM, so casts are identity only.
pub trait Interface: Clone {
    fn cast<T: Interface + 'static>(&self) -> Result<T>
    where
        Self: 'static,
    {
        (self as &dyn std::any::Any).downcast_ref::<T>().cloned().ok_or_else(|| Error::from_hresult(E_NOTIMPL))
    }
}

/// `w!("text")`: a `PCWSTR` to a static, NUL-terminated UTF-16 copy of a literal.
#[macro_export]
macro_rules! w {
    ($s:expr) => {
        $crate::core::intern($s)
    };
}
pub use crate::w;

/// The UTF-16 copy of a string literal, made once per literal and kept for the process.
pub fn intern(s: &'static str) -> PCWSTR {
    use std::collections::HashMap;
    use std::sync::Mutex;
    static TABLE: Mutex<Option<HashMap<usize, usize>>> = Mutex::new(None);
    let mut t = TABLE.lock().unwrap_or_else(|e| e.into_inner());
    let map = t.get_or_insert_with(HashMap::new);
    let key = s.as_ptr() as usize ^ (s.len() << 48);
    let p = *map.entry(key).or_insert_with(|| {
        let v: Vec<u16> = s.encode_utf16().chain(Some(0)).collect();
        Box::leak(v.into_boxed_slice()).as_ptr() as usize
    });
    PCWSTR(p as *const u16)
}

/// Owned NUL-terminated UTF-16 for a `&str` (for shim internals and tests).
pub fn wide_z(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// The units before the NUL. Integer resources (`MAKEINTRESOURCE`, below 0x10000) are empty.
unsafe fn wide_slice<'a>(p: *const u16) -> &'a [u16] {
    if p.is_null() || (p as usize) < 0x1_0000 {
        return &[];
    }
    let mut n = 0;
    unsafe {
        while *p.add(n) != 0 {
            n += 1;
        }
        std::slice::from_raw_parts(p, n)
    }
}
