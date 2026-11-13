//! Checks a clip by listening to it: the transcript of the audio is compared
//! with the text that should have been spoken.
//!
//! Speech models occasionally drop the end of a sentence, repeat a phrase or
//! say a different word. Nobody wants to find that by listening to ten hours.
//! The comparison is forgiving about spelling and about words written together
//! or apart, and strict about missing and added words.

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Check {
    /// What the listener heard.
    pub heard: String,
    /// Word errors divided by the number of expected words.
    pub word_error: f64,
    /// Expected words that were not heard.
    pub missing: Vec<String>,
    /// Heard words that were not expected.
    pub extra: Vec<String>,
}

impl Check {
    #[must_use]
    pub fn errors(&self) -> usize {
        self.missing.len().max(self.extra.len())
    }
}

const NUMBER_WORDS: &[(&str, &str)] = &[
    ("null", "0"),
    ("eins", "1"),
    ("zwei", "2"),
    ("drei", "3"),
    ("vier", "4"),
    ("fünf", "5"),
    ("sechs", "6"),
    ("sieben", "7"),
    ("acht", "8"),
    ("neun", "9"),
    ("zehn", "10"),
    ("elf", "11"),
    ("zwölf", "12"),
    ("zero", "0"),
    ("one", "1"),
    ("two", "2"),
    ("three", "3"),
    ("four", "4"),
    ("five", "5"),
    ("six", "6"),
    ("seven", "7"),
    ("eight", "8"),
    ("nine", "9"),
    ("ten", "10"),
    ("eleven", "11"),
    ("twelve", "12"),
];

/// Words of a text in a form that ignores case, punctuation and spelling
/// variants that sound the same.
#[must_use]
pub fn words(text: &str) -> Vec<String> {
    let mut plain = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            'ß' => plain.push_str("ss"),
            '\'' | '’' | '\u{ad}' => {}
            c if c.is_alphanumeric() => plain.extend(c.to_lowercase()),
            _ => plain.push(' '),
        }
    }
    plain
        .split_whitespace()
        .map(|word| {
            NUMBER_WORDS
                .iter()
                .find(|(name, _)| *name == word)
                .map_or_else(|| word.to_owned(), |(_, digit)| (*digit).to_owned())
        })
        .collect()
}

fn distance(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.iter().enumerate() {
        let mut diagonal = row[0];
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let cost = diagonal + usize::from(ca != cb);
            diagonal = row[j + 1];
            row[j + 1] = cost.min(row[j] + 1).min(diagonal + 1);
        }
    }
    row[b.len()]
}

/// Two spellings of what is very likely the same spoken word.
fn similar(a: &str, b: &str) -> bool {
    if a == b {
        return true;
    }
    let longest = a.chars().count().max(b.chars().count());
    if longest < 4 || a.chars().all(|c| c.is_ascii_digit()) || b.chars().all(|c| c.is_ascii_digit())
    {
        return false;
    }
    distance(a, b) * 5 <= longest
}

/// Whether a written word is read as other words: a number, an initial or a
/// common abbreviation. A listener cannot be held to the written form of these.
#[must_use]
pub fn expandable(word: &str) -> bool {
    const SHORT: &[&str] = &[
        "bzw", "ca", "dr", "prof", "nr", "usw", "etc", "evtl", "ggf", "inkl", "exkl", "vgl",
        "bspw", "sog", "zzgl", "abzgl", "max", "min", "mind", "tel", "str", "mio", "mrd", "tsd",
        "std", "sek", "km", "cm", "mm", "kg", "mg", "ml", "mr", "mrs", "vs", "approx", "no", "st",
        "eur", "usd", "kwh", "gmbh", "ag", "eg", "ie", "zb", "dh", "ua",
    ];
    word.chars().any(|c| c.is_ascii_digit()) || word.chars().count() == 1 || SHORT.contains(&word)
}

/// Most heard words one written number or abbreviation may stand for.
const EXPANSION: usize = 6;

#[derive(Clone, Copy, PartialEq)]
enum Step {
    Match,
    Substitute,
    Missing,
    Extra,
    /// One expected word heard as two.
    Split,
    /// Two expected words heard as one.
    Join,
    /// A number or abbreviation heard as this many words.
    Expand(usize),
}

/// Compares the expected text with the transcript.
#[must_use]
pub fn compare(expected: &str, heard: &str) -> Check {
    let want = words(expected);
    let got = words(heard);
    let (n, m) = (want.len(), got.len());
    // cost[i][j]: cheapest way to explain the first i expected and j heard words.
    let mut cost = vec![vec![usize::MAX / 2; m + 1]; n + 1];
    let mut step = vec![vec![Step::Match; m + 1]; n + 1];
    cost[0][0] = 0;
    for i in 0..=n {
        for j in 0..=m {
            let here = cost[i][j];
            if here >= usize::MAX / 2 {
                continue;
            }
            let mut offer = |i2: usize, j2: usize, add: usize, kind: Step| {
                if here + add < cost[i2][j2] {
                    cost[i2][j2] = here + add;
                    step[i2][j2] = kind;
                }
            };
            if i < n && j < m {
                if similar(&want[i], &got[j]) {
                    offer(i + 1, j + 1, 0, Step::Match);
                } else {
                    offer(i + 1, j + 1, 1, Step::Substitute);
                }
            }
            if i < n {
                offer(i + 1, j, 1, Step::Missing);
            }
            if j < m {
                offer(i, j + 1, 1, Step::Extra);
            }
            if i < n && j + 1 < m && similar(&want[i], &format!("{}{}", got[j], got[j + 1])) {
                offer(i + 1, j + 2, 0, Step::Split);
            }
            if i + 1 < n && j < m && similar(&format!("{}{}", want[i], want[i + 1]), &got[j]) {
                offer(i + 2, j + 1, 0, Step::Join);
            }
            if i < n && expandable(&want[i]) {
                // Longer expansions are offered last, so an exact reading wins.
                for k in 1..=EXPANSION.min(m - j) {
                    offer(i + 1, j + k, 0, Step::Expand(k));
                }
            }
        }
    }
    let mut missing = Vec::new();
    let mut extra = Vec::new();
    let (mut i, mut j) = (n, m);
    while i > 0 || j > 0 {
        match step[i][j] {
            Step::Match => {
                i -= 1;
                j -= 1;
            }
            Step::Substitute => {
                i -= 1;
                j -= 1;
                missing.push(want[i].clone());
                extra.push(got[j].clone());
            }
            Step::Missing => {
                i -= 1;
                missing.push(want[i].clone());
            }
            Step::Extra => {
                j -= 1;
                extra.push(got[j].clone());
            }
            Step::Split => {
                i -= 1;
                j -= 2;
            }
            Step::Join => {
                i -= 2;
                j -= 1;
            }
            Step::Expand(k) => {
                i -= 1;
                j -= k;
            }
        }
    }
    missing.reverse();
    extra.reverse();
    Check {
        heard: heard.trim().to_owned(),
        word_error: if n == 0 {
            m as f64
        } else {
            cost[n][m] as f64 / n as f64
        },
        missing,
        extra,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identical_speech_passes_despite_punctuation_and_spelling() {
        let check = compare(
            "„Wir brauchen einen Plan“, sagte sie leise – am Montagmorgen, Punkt 3 Uhr!",
            "Wir brauchen einen Plan, sagte sie leise am Montag Morgen. Punkt drei Uhr.",
        );
        assert_eq!(check.word_error, 0.0, "{check:?}");
        assert!(check.missing.is_empty() && check.extra.is_empty());
        let check = compare(
            "Herr Meier misst die Straße.",
            "Herr Meyer misst die Strasse",
        );
        assert_eq!(check.errors(), 0, "{check:?}");
    }

    #[test]
    fn numbers_and_abbreviations_are_heard_as_words() {
        let check = compare(
            "Es zeigte z. B. alle Termine bis zum 3. Oktober 2026, ca. 25 % davon.",
            "Es zeigte ZB alle Termine bis zum dritten Oktober zweitausendsechsundzwanzig, circa fünfundzwanzig Prozent davon.",
        );
        assert_eq!(check.errors(), 0, "{check:?}");
        let check = compare("Das gilt z. B. hier.", "Das gilt zum Beispiel hier.");
        assert_eq!(check.errors(), 0, "{check:?}");
    }

    #[test]
    fn a_dropped_ending_is_reported() {
        let check = compare(
            "Niemand wusste, wer die Verantwortung trug.",
            "Niemand wusste, wer die",
        );
        assert_eq!(check.missing, ["verantwortung", "trug"]);
        assert!(check.extra.is_empty());
        assert!((check.word_error - 2.0 / 6.0).abs() < 1e-9);
    }

    #[test]
    fn added_and_changed_words_are_reported() {
        let check = compare("Das ist nicht wahr.", "Das ist wahr wahr.");
        assert_eq!(check.errors(), 1, "{check:?}");
        // A dropped word next to a number is still found.
        let check = compare("Er kam nicht um 8 Uhr.", "Er kam um acht Uhr.");
        assert_eq!(check.missing, ["nicht"]);
        let check = compare("Ja.", "");
        assert_eq!(check.missing, ["ja"]);
        assert_eq!(check.word_error, 1.0);
    }
}
