//! The character encoding that libarchive uses for names.

use std::{ptr, sync::LazyLock};

use libc::{LC_CTYPE_MASK, locale_t, newlocale, uselocale};

/// A locale with UTF-8. Every macOS contains it.
struct Utf8Locale(locale_t);

// SAFETY: A locale never changes after its creation.
unsafe impl Send for Utf8Locale {}
// SAFETY: A locale never changes after its creation.
unsafe impl Sync for Utf8Locale {}

static UTF_8: LazyLock<Utf8Locale> = LazyLock::new(|| {
    // SAFETY: The name is a text with a zero byte at the end.
    Utf8Locale(unsafe { newlocale(LC_CTYPE_MASK, c"en_US.UTF-8".as_ptr(), ptr::null_mut()) })
});

/// Runs `action` with UTF-8 as the encoding of the current thread.
///
/// An app starts with the locale "C", which knows only ASCII. libarchive would
/// replace all other characters of a Unicode name.
pub(crate) fn with_utf8<T>(action: impl FnOnce() -> T) -> T {
    /// Restores the previous locale, also after a panic.
    struct Restore(locale_t);

    impl Drop for Restore {
        fn drop(&mut self) {
            // SAFETY: `uselocale` returned this locale, so it is valid.
            unsafe { uselocale(self.0) };
        }
    }

    // SAFETY: The locale lives as long as the process. A null pointer only reads
    // the current locale.
    let _restore = Restore(unsafe { uselocale(UTF_8.0) });
    action()
}
