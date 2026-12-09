//! Where the words of a clip are spoken.
//!
//! The speech between the silent edges of a clip is shared out by the length
//! of the words. Pauses that can be measured in the signal anchor that
//! estimate: each one is matched to the word boundary it most likely belongs
//! to (preferring boundaries after punctuation), and the words on either side
//! are shared out within their own stretch of speech.
//!
//! A forced aligner (Qwen3-ForcedAligner 0.6B, 4 bit) was measured against
//! the pauses in real clips first: it was off by 0.3 to 0.6 s where this
//! estimate was within about 0.1 s, so the estimate is used.
//!
//! ponytail: words inside one stretch of speech are still placed by their
//! length; a better aligner can replace `place` without changing the timeline.

use serde::{Deserialize, Serialize};

use crate::SAMPLE_RATE;
use crate::plan::Token;

/// Window over which the level is measured, in samples (10 ms).
const WINDOW: usize = (SAMPLE_RATE / 100) as usize;
/// Shortest silence inside a clip that counts as a pause: 100 ms.
const MIN_GAP_WINDOWS: usize = 10;
/// Level below which a window is silent: about -40 dBFS.
const QUIET_RMS: f64 = 328.0;
/// How far a pause may sit from the boundary it is matched to: 0.8 s.
const REACH: f64 = 0.8 * SAMPLE_RATE as f64;
/// Head start of a boundary after punctuation when pauses are matched: 0.25 s.
const PUNCTUATION_BONUS: f64 = 0.25 * SAMPLE_RATE as f64;

/// A word of a segment and where it is spoken, in samples from the start of
/// the clip.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WordTime {
    /// Index into the tokens of the segment.
    pub token: usize,
    pub start: u64,
    pub end: u64,
}

/// Silences of at least 100 ms inside `samples[from..to]`, as sample ranges.
#[must_use]
pub fn gaps(samples: &[i16], from: usize, to: usize) -> Vec<(u64, u64)> {
    let to = to.min(samples.len());
    let mut found = Vec::new();
    let mut quiet_since: Option<usize> = None;
    let mut at = from;
    while at + WINDOW <= to {
        let window = &samples[at..at + WINDOW];
        let energy: f64 = window.iter().map(|&s| f64::from(s) * f64::from(s)).sum();
        let quiet = (energy / WINDOW as f64).sqrt() < QUIET_RMS;
        match (quiet, quiet_since) {
            (true, None) => quiet_since = Some(at),
            (false, Some(start)) => {
                if (at - start) / WINDOW >= MIN_GAP_WINDOWS {
                    found.push((start as u64, at as u64));
                }
                quiet_since = None;
            }
            _ => {}
        }
        at += WINDOW;
    }
    // A silence that runs into the end belongs to the trailing edge, not inside.
    found
}

/// How much room a word takes: its letters and one for the space.
fn weight(token: &Token) -> f64 {
    let letters = token.text.chars().filter(|c| c.is_alphanumeric()).count();
    letters.max(1) as f64 + 1.0
}

/// The breath taken after a word, in the same units as `weight`.
fn breath(token: &Token) -> f64 {
    match token.text.chars().last() {
        Some('.' | '!' | '?' | ':' | ';' | '…') => 3.0,
        Some(',' | '–' | '—') => 1.5,
        _ => 0.0,
    }
}

/// Shares `tokens[range]` out over `from..to` by weight, with breaths between
/// words that have no measured pause.
fn share(
    tokens: &[Token],
    range: std::ops::Range<usize>,
    from: f64,
    to: f64,
    out: &mut Vec<WordTime>,
) {
    let last = range.end.saturating_sub(1);
    let weights: Vec<f64> = range
        .clone()
        .map(|i| weight(&tokens[i]) + if i < last { breath(&tokens[i]) } else { 0.0 })
        .collect();
    let total: f64 = weights.iter().sum();
    let mut passed = 0.0;
    for (i, w) in range.zip(weights) {
        let start = from + (to - from) * passed / total;
        let speech = weight(&tokens[i]);
        let end = from + (to - from) * (passed + speech) / total;
        passed += w;
        out.push(WordTime {
            token: i,
            start: start.round() as u64,
            end: end.round().max(start.round()) as u64,
        });
    }
}

/// Places the tokens of a segment in a clip of `len` samples with silent edges
/// `lead` and `trail` and inner pauses `gaps`.
#[must_use]
pub fn place(
    tokens: &[Token],
    len: u64,
    lead: u64,
    trail: u64,
    gaps: &[(u64, u64)],
) -> Vec<WordTime> {
    if tokens.is_empty() || lead + trail >= len {
        return Vec::new();
    }
    let (start, end) = (lead as f64, (len - trail) as f64);
    // Estimated position of the boundary after each word but the last.
    let total: f64 = tokens.iter().map(weight).sum::<f64>()
        + tokens[..tokens.len() - 1].iter().map(breath).sum::<f64>();
    let mut passed = 0.0;
    let boundaries: Vec<f64> = tokens[..tokens.len() - 1]
        .iter()
        .map(|t| {
            passed += weight(t) + breath(t);
            start + (end - start) * passed / total
        })
        .collect();

    // Match each pause to a boundary, in order.
    let mut anchors: Vec<(usize, f64, f64)> = Vec::new();
    for &(from, to) in gaps {
        let (from, to) = (from as f64, to as f64);
        let middle = (from + to) / 2.0;
        let first = anchors.last().map_or(0, |a| a.0 + 1);
        let best = (first..boundaries.len())
            .filter(|&j| (boundaries[j] - middle).abs() <= REACH)
            .min_by(|&a, &b| {
                let cost = |j: usize| {
                    (boundaries[j] - middle).abs()
                        - if breath(&tokens[j]) > 0.0 {
                            PUNCTUATION_BONUS
                        } else {
                            0.0
                        }
                };
                cost(a).total_cmp(&cost(b))
            });
        if let Some(j) = best {
            anchors.push((j, from, to));
        }
    }

    let mut out = Vec::with_capacity(tokens.len());
    let mut first = 0;
    let mut from = start;
    for (j, gap_start, gap_end) in anchors {
        share(tokens, first..j + 1, from, gap_start, &mut out);
        first = j + 1;
        from = gap_end;
    }
    share(tokens, first..tokens.len(), from, end, &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::script::Emphasis;

    fn tokens(text: &str) -> Vec<Token> {
        text.split_whitespace()
            .map(|t| Token {
                text: t.to_owned(),
                word: None,
                emphasis: Emphasis::None,
            })
            .collect()
    }

    const S: u64 = SAMPLE_RATE as u64;

    #[test]
    fn a_measured_pause_moves_the_words_around_it() {
        // Sentence 21 of a real prologue: speech from 0.04 s to 5.28 s, silences measured at
        // 1.38 to 1.70 s and 3.46 to 3.72 s, after "Pinkelpausen," and "Kreuz,".
        let t = tokens("Zwei Pinkelpausen, ein Stau am Kamener Kreuz, ein verschütteter Kakao.");
        let len = 5 * S + S * 28 / 100;
        let gaps = [
            (S * 138 / 100, S * 170 / 100),
            (S * 346 / 100, S * 372 / 100),
        ];
        let words = place(&t, len, S * 4 / 100, 48, &gaps);
        assert_eq!(words.len(), t.len());
        assert_eq!(words[1].end, S * 138 / 100);
        assert_eq!(words[2].start, S * 170 / 100);
        assert_eq!(words[6].end, S * 346 / 100);
        assert_eq!(words[7].start, S * 372 / 100);
        assert!(words.windows(2).all(|w| w[0].end <= w[1].start));
        assert_eq!(words[9].end, len - 48);
    }

    #[test]
    fn without_pauses_it_is_the_plain_estimate() {
        let t = tokens("Katrin las sie dreimal.");
        let words = place(&t, S, 0, 0, &[]);
        assert_eq!(words.first().map(|w| w.start), Some(0));
        assert_eq!(words.last().map(|w| w.end), Some(S));
        // Longer words take longer.
        assert!(words[3].end - words[3].start > words[2].end - words[2].start);
    }

    #[test]
    fn a_pause_far_from_any_boundary_is_ignored() {
        let t = tokens("Ja.");
        assert_eq!(place(&t, S, 0, 0, &[(S / 4, S / 2)]).len(), 1);
        assert!(place(&t, S, S, 0, &[]).is_empty());
    }

    #[test]
    fn gaps_are_found_in_the_signal() {
        let mut samples = vec![3000i16; S as usize];
        for s in &mut samples[S as usize / 4..S as usize / 2] {
            *s = 0;
        }
        // Too short to count.
        for s in &mut samples[S as usize * 3 / 4..S as usize * 3 / 4 + 2400] {
            *s = 0;
        }
        let found = gaps(&samples, 0, samples.len());
        assert_eq!(found.len(), 1);
        let (from, to) = found[0];
        assert!(from.abs_diff(S / 4) <= WINDOW as u64);
        assert!(to.abs_diff(S / 2) <= WINDOW as u64);
    }
}
