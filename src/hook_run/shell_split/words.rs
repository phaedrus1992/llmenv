//! The word pass of the splitter: quotes, escapes, and operators.

use super::is_descriptor_copy;

/// One command of a split command line.
#[derive(Debug, Default)]
pub(crate) struct Segment {
    /// The words, with their quotes removed.
    pub(crate) words: Vec<String>,
    /// For each word, whether its first character after any digits was quoted or escaped. The shell
    /// reads such a `>` as text and not as a redirect, and the removed quotes no longer show that
    /// (#4331).
    pub(crate) quoted: Vec<bool>,
}

/// The word that the scan is in.
#[derive(Default)]
struct Word {
    text: String,
    quoted: bool,
}

impl Word {
    fn push(&mut self, c: char, quoted: bool) {
        // Only the first character after the digits of `2>` can start a redirect operator.
        if quoted && self.text.bytes().all(|b| b.is_ascii_digit()) {
            self.quoted = true;
        }
        self.text.push(c);
    }
}

impl Segment {
    fn take_word(&mut self, word: &mut Option<Word>) {
        if let Some(word) = word.take() {
            self.words.push(word.text);
            self.quoted.push(word.quoted);
        }
    }
}

/// Split `command` into segments of words. The command must already have its substitutions split
/// out, so this pass only groups quotes, escapes, and operators.
pub(super) fn split_words(command: &str) -> Vec<Segment> {
    let mut segments: Vec<Segment> = Vec::new();
    let mut segment = Segment::default();
    let mut word: Option<Word> = None;
    let mut quote: Option<char> = None;
    let mut chars = command.chars();
    // Whether the last character was a `>` outside quotes and escapes (#4305).
    let mut after_gt = false;
    while let Some(c) = chars.next() {
        let prev_gt = std::mem::take(&mut after_gt);
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some('"'), '\\') => {
                if let Some(next) = chars.next() {
                    word.get_or_insert_default().push(next, true);
                }
            }
            (Some(_), c) => word.get_or_insert_default().push(c, true),
            (None, '\'' | '"') => {
                quote = Some(c);
                word.get_or_insert_default();
            }
            (None, '\\') => {
                if let Some(next) = chars.next() {
                    word.get_or_insert_default().push(next, true);
                }
            }
            (None, ';' | '|' | '&' | '\n') if !is_descriptor_copy(c, prev_gt) => {
                segment.take_word(&mut word);
                if !segment.words.is_empty() {
                    segments.push(std::mem::take(&mut segment));
                }
            }
            (None, c) if c.is_whitespace() => segment.take_word(&mut word),
            (None, c) => {
                word.get_or_insert_default().push(c, false);
                after_gt = c == '>';
            }
        }
    }
    segment.take_word(&mut word);
    if !segment.words.is_empty() {
        segments.push(segment);
    }
    segments
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::split_words;

    /// The words and flags of every segment, in order.
    fn flat(command: &str) -> Vec<(String, bool)> {
        split_words(command)
            .into_iter()
            .flat_map(|segment| segment.words.into_iter().zip(segment.quoted))
            .collect()
    }

    proptest! {
        #[test]
        fn every_word_has_one_flag(command in "\\PC{0,40}") {
            for segment in split_words(&command) {
                prop_assert_eq!(segment.words.len(), segment.quoted.len());
            }
        }

        #[test]
        fn a_single_quoted_word_keeps_its_text_and_is_marked(text in "[ -&(-~]{1,16}") {
            prop_assert_eq!(flat(&format!("'{text}'")), vec![(text, true)]);
        }

        #[test]
        fn an_unquoted_word_is_not_marked(text in "[a-z0-9>./_-]{1,16}") {
            prop_assert_eq!(flat(&text), vec![(text.clone(), false)]);
        }

        /// Only the first character after the digits decides, so a later quote changes nothing.
        #[test]
        fn a_quote_after_the_start_does_not_mark_the_word(
            head in "[a-z>]{1,4}",
            tail in "[a-z>]{1,4}",
        ) {
            let command = format!("{head}'{tail}'");
            prop_assert_eq!(flat(&command), vec![(format!("{head}{tail}"), false)]);
        }

        #[test]
        fn a_quoted_sign_after_digits_marks_the_word(fd in "[0-9]{0,3}") {
            prop_assert_eq!(flat(&format!("{fd}'>'")), vec![(format!("{fd}>"), true)]);
        }
    }
}
