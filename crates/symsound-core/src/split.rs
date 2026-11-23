//! Sentence splitting for German and English prose.
//!
//! One sentence becomes one synthesis call, so a wrong cut is audible: the
//! voice drops as if the sentence ended. A missed cut only makes a segment
//! longer. The rules therefore cut only when the evidence is clear.

use std::ops::Range;

/// Abbreviations that do not end a sentence. Compared in lower case without
/// the dot. Single letters ("z. B.", initials) are handled separately.
const ABBREVIATIONS: &[&str] = &[
    // German
    "abs", "abzgl", "art", "aufl", "bd", "bspw", "bzgl", "bzw", "ca", "dipl", "dr", "evtl", "exkl",
    "geb", "gem", "ggf", "hr", "hrsg", "inkl", "jh", "jhd", "kap", "lt", "max", "mind", "mio",
    "mrd", "nr", "prof", "sog", "st", "str", "tel", "tsd", "vgl", "zzgl", // English
    "approx", "co", "fig", "inc", "jr", "ltd", "mr", "mrs", "ms", "no", "sr", "vs",
];

fn is_terminator(c: char) -> bool {
    matches!(c, '.' | '!' | '?' | '…')
}

/// Characters that may close a sentence after its final punctuation.
fn is_closer(c: char) -> bool {
    matches!(
        c,
        '"' | '“' | '”' | '«' | '»' | '‹' | '›' | '\'' | '’' | '‘' | ')' | ']'
    )
}

/// Characters that may open a sentence before its first letter.
fn is_opener(c: char) -> bool {
    matches!(
        c,
        '"' | '„' | '“' | '»' | '«' | '›' | '‹' | '‚' | '‘' | '\'' | '(' | '[' | '–' | '—'
    )
}

/// The letters directly before byte position `end`.
fn word_before(text: &str, end: usize) -> &str {
    let start = text[..end]
        .char_indices()
        .rev()
        .take_while(|(_, c)| c.is_alphanumeric())
        .last()
        .map_or(end, |(i, _)| i);
    &text[start..end]
}

/// Whether the dot at byte position `dot` belongs to an abbreviation, an
/// initial or an ordinal number rather than to the end of a sentence.
fn dot_is_not_final(text: &str, dot: usize) -> bool {
    let word = word_before(text, dot);
    if word.is_empty() {
        return false;
    }
    if word.chars().all(|c| c.is_ascii_digit()) {
        // "am 3. Oktober" is an ordinal. Years and larger numbers end sentences.
        return word.len() <= 2;
    }
    if word.chars().count() == 1 {
        return true;
    }
    ABBREVIATIONS.contains(&word.to_lowercase().as_str())
}

/// Whether a sentence can start at byte position `at`.
fn starts_sentence(text: &str, at: usize) -> bool {
    let mut chars = text[at..].chars();
    let Some(mut first) = chars.next() else {
        return false;
    };
    // Up to two opening marks, e.g. a dash followed by a quote.
    for _ in 0..2 {
        if !is_opener(first) {
            break;
        }
        match chars.find(|c| !c.is_whitespace()) {
            Some(next) => first = next,
            None => return false,
        }
    }
    first.is_uppercase() || first.is_ascii_digit()
}

/// Splits a paragraph into sentences. The ranges are byte ranges into `text`,
/// in order, without the whitespace between them.
#[must_use]
pub fn sentences(text: &str) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut iter = text.char_indices().peekable();
    while let Some((pos, c)) = iter.next() {
        if !is_terminator(c) {
            continue;
        }
        // Take the whole run: "?!", "...".
        let mut end = pos + c.len_utf8();
        let mut last = c;
        let mut last_pos = pos;
        while let Some(&(next_pos, next)) = iter.peek() {
            if !is_terminator(next) {
                break;
            }
            last = next;
            last_pos = next_pos;
            end = next_pos + next.len_utf8();
            iter.next();
        }
        let single_dot = last == '.' && last_pos == pos;
        while let Some(&(next_pos, next)) = iter.peek() {
            if !is_closer(next) {
                break;
            }
            end = next_pos + next.len_utf8();
            iter.next();
        }
        let after = &text[end..];
        let gap = after.len() - after.trim_start().len();
        if gap == 0 {
            continue;
        }
        let next_start = end + gap;
        if next_start >= text.len() || !starts_sentence(text, next_start) {
            continue;
        }
        if single_dot && dot_is_not_final(text, pos) {
            continue;
        }
        out.push(start..end);
        start = next_start;
    }
    let tail = text[start..].trim_end();
    if !tail.is_empty() {
        out.push(start..start + tail.len());
    }
    out
}

/// Cuts a range that is longer than `max_chars` at clause boundaries, as close
/// to the middle as possible, until every part fits.
#[must_use]
pub fn limit(text: &str, range: Range<usize>, max_chars: usize) -> Vec<Range<usize>> {
    let piece = &text[range.clone()];
    if piece.chars().count() <= max_chars {
        return vec![range];
    }
    let middle = piece.len() / 2;
    // Preference: sentence-like breaks first, plain blanks last.
    let classes: [&[&str]; 3] = [&["; ", ": ", " – ", " — "], &[", "], &[" "]];
    let mut cut = None;
    for class in classes {
        let best = class
            .iter()
            .flat_map(|sep| {
                piece
                    .match_indices(sep)
                    .map(|(i, s)| i + s.trim_end().len())
            })
            .filter(|&i| i > piece.len() / 5 && i < piece.len() * 4 / 5)
            .min_by_key(|&i| i.abs_diff(middle));
        if best.is_some() {
            cut = best;
            break;
        }
    }
    let Some(cut) = cut else {
        return vec![range];
    };
    let left_end = range.start + cut;
    let rest = &text[left_end..range.end];
    let right_start = left_end + (rest.len() - rest.trim_start().len());
    let mut out = limit(text, range.start..left_end, max_chars);
    out.extend(limit(text, right_start..range.end, max_chars));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn split(text: &str) -> Vec<&str> {
        sentences(text).into_iter().map(|r| &text[r]).collect()
    }

    #[test]
    fn plain_sentences() {
        assert_eq!(
            split("Erster Satz. Zweiter Satz! Dritter? Vierter."),
            ["Erster Satz.", "Zweiter Satz!", "Dritter?", "Vierter."]
        );
    }

    #[test]
    fn abbreviations_and_initials_stay_together() {
        assert_eq!(
            split("Das gilt z. B. für Äpfel bzw. Birnen. Danach kam Dr. Meier."),
            [
                "Das gilt z. B. für Äpfel bzw. Birnen.",
                "Danach kam Dr. Meier."
            ]
        );
        assert_eq!(
            split("J. R. R. Tolkien schrieb das. Mr. Smith read it."),
            ["J. R. R. Tolkien schrieb das.", "Mr. Smith read it."]
        );
    }

    #[test]
    fn ordinals_stay_together_but_years_end_sentences() {
        assert_eq!(
            split("Am 3. Oktober war es so weit."),
            ["Am 3. Oktober war es so weit."]
        );
        assert_eq!(
            split("Das war 1998. Seitdem ist Ruhe."),
            ["Das war 1998.", "Seitdem ist Ruhe."]
        );
    }

    #[test]
    fn quotes_do_not_cut_a_running_sentence() {
        // The first version of the audiobook script cut after the closing quote here.
        assert_eq!(
            split("Ein System, das sie „das PMS“ nannten. Niemand mochte es."),
            [
                "Ein System, das sie „das PMS“ nannten.",
                "Niemand mochte es."
            ]
        );
        assert_eq!(
            split("„Komm!“ rief er. „Wir brauchen einen Plan“, sagte sie leise."),
            [
                "„Komm!“ rief er.",
                "„Wir brauchen einen Plan“, sagte sie leise."
            ]
        );
    }

    #[test]
    fn quoted_sentences_are_cut_after_the_closing_mark() {
        assert_eq!(
            split("„Komm!“ Er ging. »Wohin?« »Nach Hause.« Sie nickte."),
            [
                "„Komm!“",
                "Er ging.",
                "»Wohin?«",
                "»Nach Hause.«",
                "Sie nickte."
            ]
        );
        assert_eq!(
            split("She said, \"Go.\" Then he left."),
            ["She said, \"Go.\"", "Then he left."]
        );
    }

    #[test]
    fn runs_of_marks_and_lowercase_continuations() {
        assert_eq!(
            split("Wirklich?! Ja … Vielleicht."),
            ["Wirklich?!", "Ja …", "Vielleicht."]
        );
        assert_eq!(
            split("Er zögerte ... und ging dann doch."),
            ["Er zögerte ... und ging dann doch."]
        );
        assert_eq!(
            split("Version 2.5 ist da. Und usw. Dann weiter."),
            ["Version 2.5 ist da.", "Und usw.", "Dann weiter."]
        );
    }

    #[test]
    fn long_sentences_are_cut_near_the_middle_at_clause_marks() {
        let text = "Der erste Teil ist lang genug, um allein zu stehen; der zweite Teil ist ebenfalls lang genug, damit beide Hälften ungefähr gleich groß werden.";
        let parts: Vec<&str> = limit(text, 0..text.len(), 90)
            .into_iter()
            .map(|r| &text[r])
            .collect();
        assert_eq!(parts.len(), 2);
        assert!(parts[0].ends_with("stehen;"), "{parts:?}");
        assert!(parts[1].starts_with("der zweite"), "{parts:?}");
        assert!(parts.iter().all(|p| p.chars().count() <= 90));
        assert_eq!(limit(text, 0..text.len(), 400).len(), 1);
    }
}
