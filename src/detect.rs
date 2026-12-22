//! Languages as data, plus local (offline) language detection.
//!
//! Adding a language means adding a row to [`LANGUAGES`] (and, if its script overlaps with an
//! existing one, improving [`detect`]). Nothing else in the app hard-codes language specifics.

/// A language the app knows about.
#[derive(Debug, PartialEq, Eq)]
pub struct Language {
    /// ISO 639-1 code, e.g. `"fa"`.
    pub code: &'static str,
    /// English name, e.g. `"Persian"`.
    pub name: &'static str,
    /// Inclusive Unicode ranges of the letters of this language's script.
    pub script_ranges: &'static [(u32, u32)],
    /// Whether text in this language is laid out right-to-left.
    pub rtl: bool,
}

impl Language {
    /// Short label used in the popup header, e.g. `"FA"`.
    pub fn label(&self) -> String {
        self.code.to_ascii_uppercase()
    }

    fn owns(&self, c: char) -> bool {
        let cp = c as u32;
        self.script_ranges.iter().any(|&(lo, hi)| (lo..=hi).contains(&cp))
    }
}

pub static ENGLISH: Language = Language {
    code: "en",
    name: "English",
    // Basic Latin letters, Latin-1 Supplement and Latin Extended-A/B.
    script_ranges: &[(0x41, 0x5A), (0x61, 0x7A), (0xC0, 0x24F)],
    rtl: false,
};

pub static PERSIAN: Language = Language {
    code: "fa",
    name: "Persian",
    // Arabic, Arabic Presentation Forms-A and -B.
    script_ranges: &[(0x0600, 0x06FF), (0xFB50, 0xFDFF), (0xFE70, 0xFEFF)],
    rtl: true,
};

/// Every supported language.
pub static LANGUAGES: &[&Language] = &[&ENGLISH, &PERSIAN];

/// The pair the app translates between: text in one is translated into the other.
pub static PAIR: (&Language, &Language) = (&ENGLISH, &PERSIAN);

/// Looks a language up by its ISO 639-1 code (case-insensitive).
#[allow(dead_code)] // used when more languages are added
pub fn by_code(code: &str) -> Option<&'static Language> {
    LANGUAGES.iter().copied().find(|l| l.code.eq_ignore_ascii_case(code))
}

/// Detects the language of `text` by counting letters of each known script.
///
/// Returns `None` when the text contains no letters of any known language
/// (empty, whitespace, numbers or symbols only).
pub fn detect(text: &str) -> Option<&'static Language> {
    let mut counts = [0usize; 8];
    debug_assert!(LANGUAGES.len() <= counts.len());
    for c in text.chars().filter(|c| c.is_alphabetic()) {
        if let Some(i) = LANGUAGES.iter().position(|l| l.owns(c)) {
            counts[i] += 1;
        }
    }
    let (best, &count) = counts.iter().enumerate().max_by_key(|&(i, c)| (*c, usize::MAX - i))?;
    (count > 0).then(|| LANGUAGES[best])
}

/// The language to translate into, given the detected source language.
pub fn target_for(source: &Language) -> &'static Language {
    if source == PAIR.0 {
        PAIR.1
    } else {
        PAIR.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn english_sentence() {
        assert_eq!(detect("The quick brown fox jumps over the lazy dog."), Some(&ENGLISH));
    }

    #[test]
    fn persian_sentence() {
        assert_eq!(detect("امروز هوا خیلی خوب است."), Some(&PERSIAN));
    }

    #[test]
    fn mostly_persian_with_english_word() {
        assert_eq!(detect("من دیروز با Python یک برنامه کوچک نوشتم"), Some(&PERSIAN));
    }

    #[test]
    fn mostly_english_with_persian_word() {
        assert_eq!(detect("The word سلام means hello in Persian"), Some(&ENGLISH));
    }

    #[test]
    fn numbers_only() {
        assert_eq!(detect("123 456.78 - 90%"), None);
        assert_eq!(detect("۱۲۳۴ ٥٦"), None, "Persian/Arabic digits are not letters");
    }

    #[test]
    fn empty_and_whitespace() {
        assert_eq!(detect(""), None);
        assert_eq!(detect("  \n\t "), None);
    }

    #[test]
    fn persian_with_zwnj() {
        // "می‌خواهم" and "کتاب‌ها" contain U+200C (zero-width non-joiner).
        assert_eq!(detect("می\u{200C}خواهم کتاب\u{200C}ها را بخوانم"), Some(&PERSIAN));
    }

    #[test]
    fn targets() {
        assert_eq!(target_for(&ENGLISH), &PERSIAN);
        assert_eq!(target_for(&PERSIAN), &ENGLISH);
    }

    #[test]
    fn lookup_by_code() {
        assert_eq!(by_code("FA"), Some(&PERSIAN));
        assert_eq!(by_code("xx"), None);
    }
}
