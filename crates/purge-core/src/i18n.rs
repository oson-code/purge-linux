//! gettext through glibc, with no extra crate. Every user-facing string is
//! wrapped in `tr()`; `xgettext --keyword=tr` collects them into `po/purge.pot`.

use std::ffi::{CStr, CString};
use std::os::raw::c_char;
use std::sync::OnceLock;

pub const DOMAIN: &str = "purge";

extern "C" {
    fn gettext(msgid: *const c_char) -> *mut c_char;
    fn ngettext(
        msgid: *const c_char,
        plural: *const c_char,
        n: std::os::raw::c_ulong,
    ) -> *mut c_char;
    fn bindtextdomain(domain: *const c_char, dir: *const c_char) -> *mut c_char;
    fn bind_textdomain_codeset(domain: *const c_char, codeset: *const c_char) -> *mut c_char;
    fn textdomain(domain: *const c_char) -> *mut c_char;
}

static READY: OnceLock<()> = OnceLock::new();

/// Bind the text domain. `locale_dir` is where `<lang>/LC_MESSAGES/purge.mo` lives.
pub fn init(locale_dir: &str) {
    READY.get_or_init(|| unsafe {
        libc::setlocale(libc::LC_ALL, c"".as_ptr());
        let d = CString::new(DOMAIN).unwrap();
        let dir =
            CString::new(locale_dir).unwrap_or_else(|_| CString::new("/usr/share/locale").unwrap());
        bindtextdomain(d.as_ptr(), dir.as_ptr());
        bind_textdomain_codeset(d.as_ptr(), c"UTF-8".as_ptr());
        textdomain(d.as_ptr());
    });
}

/// Where translations are: `PURGE_LOCALE_DIR`, a development build's
/// `target/locale`, or the system's.
pub fn default_locale_dir() -> String {
    if let Ok(d) = std::env::var("PURGE_LOCALE_DIR") {
        return d;
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(target) = exe.parent().and_then(|p| p.parent()) {
            let dev = target.join("locale");
            if dev.is_dir() && target.file_name().is_some_and(|n| n == "target") {
                return dev.to_string_lossy().into_owned();
            }
        }
    }
    "/usr/share/locale".into()
}

/// Translate a message.
pub fn tr(msgid: &str) -> String {
    if READY.get().is_none() {
        return msgid.to_string();
    }
    let Ok(c) = CString::new(msgid) else {
        return msgid.to_string();
    };
    unsafe {
        let out = gettext(c.as_ptr());
        if out.is_null() {
            return msgid.to_string();
        }
        CStr::from_ptr(out).to_string_lossy().into_owned()
    }
}

/// Translate a counted message. Use `{n}` in the text for the number.
pub fn trn(single: &str, plural: &str, n: u64) -> String {
    let fallback = || {
        if n == 1 {
            single.to_string()
        } else {
            plural.to_string()
        }
    };
    let text = if READY.get().is_none() {
        fallback()
    } else {
        match (CString::new(single), CString::new(plural)) {
            (Ok(s), Ok(p)) => unsafe {
                let out = ngettext(s.as_ptr(), p.as_ptr(), n as std::os::raw::c_ulong);
                if out.is_null() {
                    fallback()
                } else {
                    CStr::from_ptr(out).to_string_lossy().into_owned()
                }
            },
            _ => fallback(),
        }
    };
    text.replace("{n}", &n.to_string())
}

/// Fill `{name}` placeholders in a translated string.
pub fn fill(template: &str, pairs: &[(&str, &str)]) -> String {
    let mut s = template.to_string();
    for (k, v) in pairs {
        s = s.replace(&format!("{{{k}}}"), v);
    }
    s
}
