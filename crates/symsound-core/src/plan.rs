//! From script to plan: segments, pauses and clip keys.
//!
//! A segment is the unit of synthesis (one sentence, normally). Its key is a
//! hash of everything that decides how it sounds: the spoken text, the voice,
//! the direction, the language and the take number. The same key always names
//! the same audio, which is what makes rendering resumable.

use std::collections::BTreeMap;

use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::script::{
    Block, Emphasis, MarkKind, Meta, Paragraph, Script, SoundLayer, SoundMark, Span, Warning,
};
use crate::split;
use crate::voice::{Backend, CloneMode, EmphasisMode, Voice, VoiceBook};
use crate::{Error, Result};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum PauseKind {
    Start,
    End,
    Sentence,
    Paragraph,
    Heading,
    Chapter,
    Scene,
    Clause,
    /// Written into the script as `[600ms]`.
    Explicit,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Pause {
    pub ms: u32,
    pub kind: PauseKind,
    /// Position of the `[…]` mark when the pause is explicit.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mark: Option<Span>,
    /// Source position where a mark for this pause belongs.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub anchor: Option<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum SegmentKind {
    Heading,
    Text,
}

/// A word with the punctuation attached to it, as shown in an editor.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Token {
    pub text: String,
    /// Source range of the word itself, without punctuation. Absent when the
    /// token has no letters or digits.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub word: Option<Span>,
    pub emphasis: Emphasis,
}

#[derive(Clone, Debug, Serialize)]
pub struct Segment {
    /// Running number through the whole script, starting at 1.
    pub index: usize,
    pub kind: SegmentKind,
    /// Name of the clip: `clips/<key>.wav`.
    pub key: String,
    /// Key without the take number. Retakes are stored under it.
    pub base_key: String,
    pub take: u32,
    pub voice: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub style: Option<String>,
    /// What the engine is told about the delivery: the direction plus a request
    /// to stress strongly emphasised words, where the engine works that way.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub instruct: Option<String>,
    pub language: String,
    /// Text as written, without marks.
    pub text: String,
    /// Text as handed to the engine.
    pub spoken: String,
    pub tokens: Vec<Token>,
    pub span: Span,
    /// Paragraph number within the script, for grouping in an editor.
    pub paragraph: usize,
}

/// Length of a sound effect in a script when the mark gives none, in seconds. Silence at its
/// end is cut off when it is laid out.
pub const SFX_SECONDS: f32 = 4.0;
/// Length of the loop a bed is made of when the mark gives none, in seconds.
pub const BED_SECONDS: f32 = 30.0;

/// A sound mark of the script, ready to be made and laid out.
#[derive(Clone, Debug, Serialize)]
pub struct Cue {
    /// Running number through the whole script, starting at 1.
    pub index: usize,
    pub layer: SoundLayer,
    pub description: String,
    /// Ends the bed of its layer; nothing to make.
    pub stop: bool,
    /// A sound effect under the next sentence instead of a wait for it.
    pub under: bool,
    /// Length of the clip, for a bed the length of its loop.
    pub seconds: f32,
    /// Level relative to the usual level of the layer.
    pub gain_db: f32,
    /// Version, 1 for the first.
    pub take: u32,
    pub seed: u64,
    /// Name of the clip: `sounds/<key>.wav`. Empty for a stop.
    pub key: String,
    /// Length asked of the model: a bed gets a little more, crossfaded into its start.
    pub make_seconds: f32,
    pub span: Span,
}

impl Cue {
    fn new(mark: &SoundMark, index: usize) -> Self {
        let default = if mark.layer.is_bed() {
            BED_SECONDS
        } else {
            SFX_SECONDS
        };
        let seconds = mark.seconds.unwrap_or(default);
        let take = mark.take.unwrap_or(1);
        let seed = crate::sound::default_seed(&mark.description).wrapping_add(u64::from(take - 1));
        let make_seconds = if mark.layer.is_bed() {
            seconds + crate::sound::loop_fade(seconds)
        } else {
            seconds
        };
        let key = if mark.stop {
            String::new()
        } else {
            crate::sound::clip_key(&mark.description, make_seconds, seed)
        };
        Self {
            index,
            layer: mark.layer,
            description: mark.description.trim().to_owned(),
            stop: mark.stop,
            under: mark.under,
            seconds,
            gain_db: mark.gain_db.unwrap_or(0.0),
            take,
            seed,
            key,
            make_seconds,
            span: mark.span,
        }
    }

    /// Whether the speech waits for this sound.
    #[must_use]
    pub const fn waits(&self) -> bool {
        matches!(self.layer, SoundLayer::Sfx) && !self.under
    }
}

// Segments outnumber pauses only slightly and both live in one list per
// chapter; boxing the segment would add an allocation per sentence for nothing.
#[allow(clippy::large_enum_variant)]
#[derive(Clone, Debug, Serialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Item {
    Segment(Segment),
    Pause(Pause),
    Sound(Cue),
}

#[derive(Clone, Debug, Serialize)]
pub struct Chapter {
    pub index: usize,
    pub title: String,
    pub items: Vec<Item>,
}

impl Chapter {
    pub fn segments(&self) -> impl Iterator<Item = &Segment> {
        self.items.iter().filter_map(|item| match item {
            Item::Segment(segment) => Some(segment),
            _ => None,
        })
    }

    pub fn cues(&self) -> impl Iterator<Item = &Cue> {
        self.items.iter().filter_map(|item| match item {
            Item::Sound(cue) => Some(cue),
            _ => None,
        })
    }
}

#[derive(Clone, Debug)]
pub struct Plan {
    pub title: Option<String>,
    pub author: Option<String>,
    /// Cover image named in the head, as written there (relative to the script).
    pub cover: Option<String>,
    pub narrator: Option<String>,
    pub language: String,
    pub trim: bool,
    pub chapters: Vec<Chapter>,
    pub voices: BTreeMap<String, Voice>,
    pub warnings: Vec<Warning>,
}

impl Plan {
    pub fn segments(&self) -> impl Iterator<Item = &Segment> {
        self.chapters.iter().flat_map(Chapter::segments)
    }

    pub fn cues(&self) -> impl Iterator<Item = &Cue> {
        self.chapters.iter().flat_map(Chapter::cues)
    }

    /// A script with sound marks is mixed in stereo; one without stays as it always was.
    #[must_use]
    pub fn has_sounds(&self) -> bool {
        self.cues().next().is_some()
    }
}

/// Take numbers per segment (`base_key` to take). Zero is the first take.
pub type Takes = BTreeMap<String, u32>;

/// Applies the lexicon to whole words. Entries are sorted longest first.
#[must_use]
pub fn apply_lexicon(text: &str, lexicon: &[(String, String)]) -> String {
    if lexicon.is_empty() {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    let mut prev: Option<char> = None;
    'outer: while let Some(c) = rest.chars().next() {
        if prev.is_none_or(|p| !p.is_alphanumeric()) {
            for (from, to) in lexicon {
                if let Some(after) = rest.strip_prefix(from.as_str())
                    && after.chars().next().is_none_or(|n| !n.is_alphanumeric())
                {
                    out.push_str(to);
                    prev = from.chars().last();
                    rest = after;
                    continue 'outer;
                }
            }
        }
        out.push(c);
        prev = Some(c);
        rest = &rest[c.len_utf8()..];
    }
    out
}

/// Characters that only differ typographically are made plain, so the same
/// sentence always produces the same key.
fn clean(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\u{a0}' | '\u{202f}' | '\u{2009}' | '\u{2007}' => out.push(' '),
            '\u{2010}' | '\u{2011}' => out.push('-'),
            c => out.push(c),
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

struct Piece {
    start: usize,
    end: usize,
    /// Pause that follows this piece inside its paragraph.
    after: Option<Pause>,
}

/// Cuts a paragraph at its pause marks, then into sentences, then to length.
fn pieces(para: &Paragraph, meta: &Meta) -> (Vec<Piece>, Option<Pause>, Option<Pause>) {
    let text = &para.text;
    let mut leading = None;
    let mut trailing = None;
    let mut cuts: Vec<(usize, Pause)> = Vec::new();
    for mark in &para.marks {
        let MarkKind::Pause(ms) = mark.kind else {
            continue;
        };
        let pause = Pause {
            ms,
            kind: PauseKind::Explicit,
            mark: Some(mark.span),
            anchor: None,
        };
        if text[..mark.at].trim().is_empty() {
            leading = Some(pause);
        } else if text[mark.at..].trim().is_empty() {
            trailing = Some(pause);
        } else {
            cuts.push((mark.at, pause));
        }
    }
    let mut out = Vec::new();
    let mut from = 0;
    let mut bounds: Vec<(usize, Option<Pause>)> =
        cuts.into_iter().map(|(at, p)| (at, Some(p))).collect();
    bounds.push((text.len(), None));
    for (to, explicit) in bounds {
        let chunk = &text[from..to];
        let offset = from + (chunk.len() - chunk.trim_start().len());
        let chunk = chunk.trim();
        let first = out.len();
        for sentence in split::sentences(chunk) {
            let parts = split::limit(chunk, sentence, meta.max_chars);
            let last = parts.len() - 1;
            for (n, part) in parts.into_iter().enumerate() {
                let (kind, ms) = if n < last {
                    (PauseKind::Clause, meta.pauses.clause)
                } else {
                    (PauseKind::Sentence, meta.pauses.sentence)
                };
                out.push(Piece {
                    start: offset + part.start,
                    end: offset + part.end,
                    after: Some(Pause {
                        ms,
                        kind,
                        mark: None,
                        anchor: None,
                    }),
                });
            }
        }
        if out.len() > first {
            let last = out.len() - 1;
            out[last].after = explicit;
        }
        from = to;
    }
    if let Some(last) = out.last_mut() {
        last.after = None;
    }
    (out, leading, trailing)
}

fn tokens(para: &Paragraph, start: usize, end: usize) -> Vec<Token> {
    let text = &para.text[start..end];
    let mut out = Vec::new();
    let mut pos = 0;
    for chunk in text.split(' ') {
        let chunk_start = start + pos;
        pos += chunk.len() + 1;
        if chunk.is_empty() {
            continue;
        }
        let lead = chunk.len()
            - chunk
                .trim_start_matches(|c: char| !c.is_alphanumeric())
                .len();
        let core = chunk.trim_matches(|c: char| !c.is_alphanumeric());
        let word = (!core.is_empty())
            .then(|| para.source_span(chunk_start + lead, chunk_start + lead + core.len()));
        let at = chunk_start + lead;
        let emphasis = para
            .emphasis
            .iter()
            .find(|run| !core.is_empty() && run.start <= at && at < run.end)
            .map_or(Emphasis::None, |run| run.level);
        out.push(Token {
            text: chunk.to_owned(),
            word,
            emphasis,
        });
    }
    out
}

/// Text for the engine: capitals for strong emphasis and inline tags where the
/// engine understands them (by their English name), then the lexicon.
fn spoken(para: &Paragraph, start: usize, end: usize, voice: &Voice, meta: &Meta) -> String {
    let caps = voice.capabilities();
    let capitals = caps.emphasis == EmphasisMode::Capitals;
    let mut inserts: Vec<(usize, String)> = Vec::new();
    if caps.tags {
        for mark in &para.marks {
            if let MarkKind::Tag(tag) = &mark.kind
                && mark.at >= start
                && mark.at < end
            {
                let tag = crate::tags::canonical(tag).unwrap_or(tag);
                inserts.push((mark.at, format!("[{tag}] ")));
            }
        }
    }
    let mut out = String::new();
    let mut pos = start;
    let flush = |out: &mut String, to: usize, pos: &mut usize| {
        let mut at = *pos;
        while at < to {
            let run = para.emphasis.iter().find(|run| {
                capitals && run.level == Emphasis::Strong && run.start <= at && at < run.end
            });
            let next = match run {
                Some(run) => run.end.min(to),
                None => para
                    .emphasis
                    .iter()
                    .filter(|run| capitals && run.level == Emphasis::Strong && run.start > at)
                    .map(|run| run.start)
                    .min()
                    .unwrap_or(to)
                    .min(to),
            };
            if run.is_some() {
                out.push_str(&para.text[at..next].to_uppercase());
            } else {
                out.push_str(&para.text[at..next]);
            }
            at = next;
        }
        *pos = to;
    };
    for (at, tag) in inserts {
        flush(&mut out, at, &mut pos);
        out.push_str(&tag);
    }
    flush(&mut out, end, &mut pos);
    let out = clean(&apply_lexicon(&out, &meta.lexicon));
    match voice.backend {
        Backend::Local(_) => unbracket(&out),
        Backend::Provider(_) => out,
    }
}

/// Round brackets become commas. The local engine takes round brackets for a
/// direction to the voice and tends to skip their words: "das hineinkommt
/// (Input), in etwas" lost the word in two renderings of the same sentence and
/// kept it with commas.
fn unbracket(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text.chars().peekable();
    while let Some(c) = rest.next() {
        match c {
            '(' => {
                let before = out.trim_end().chars().next_back();
                out.truncate(out.trim_end().len());
                match before {
                    None => {}
                    Some(c) if c.is_alphanumeric() => out.push_str(", "),
                    Some(_) => out.push(' '),
                }
            }
            ')' => {
                // Before punctuation and at the end the bracket just goes.
                if rest.peek().is_some_and(|next| next.is_whitespace()) {
                    out.push(',');
                }
            }
            c => out.push(c),
        }
    }
    out
}

fn hash(parts: &[&str]) -> String {
    let mut hasher = Sha256::new();
    for part in parts {
        hasher.update(part.as_bytes());
        hasher.update([0]);
    }
    hex::encode(&hasher.finalize()[..16])
}

/// The sentence that asks an engine to stress words.
fn stress_request(words: &[&str], language: &str) -> String {
    let quoted = |word: &str| {
        if language == "en" {
            format!("\"{word}\"")
        } else {
            format!("„{word}“")
        }
    };
    let list = match words {
        [one] => quoted(one),
        [first @ .., last] => {
            let head = first
                .iter()
                .map(|w| quoted(w))
                .collect::<Vec<_>>()
                .join(", ");
            format!(
                "{head} {} {}",
                if language == "en" { "and" } else { "und" },
                quoted(last)
            )
        }
        [] => String::new(),
    };
    match (language, words.len()) {
        ("en", 1) => format!("stress the word {list} clearly"),
        ("en", _) => format!("stress the words {list} clearly"),
        (_, 1) => format!("betone das Wort {list} deutlich"),
        _ => format!("betone die Wörter {list} deutlich"),
    }
}

/// Language code as the local engine wants it.
#[must_use]
pub fn engine_language(code: &str) -> &'static str {
    if code == "en" { "english" } else { "german" }
}

/// Whether a local voice continues its reference for this segment.
#[must_use]
pub fn uses_prompt(voice: &Voice, style: Option<&str>) -> bool {
    match &voice.backend {
        Backend::Local(local) => match local.clone {
            CloneMode::Ultimate => true,
            CloneMode::Controllable => false,
            CloneMode::Auto => local.ref_text.is_some() && style.is_none(),
        },
        Backend::Provider(_) => false,
    }
}

struct Builder<'a, 'b> {
    meta: &'a Meta,
    book: &'b mut VoiceBook<'a>,
    takes: &'a Takes,
    default_voice: String,
    chapters: Vec<Chapter>,
    /// Pause waiting to be placed before the next segment.
    pending: Option<Pause>,
    next_index: usize,
    next_cue: usize,
    paragraph: usize,
    ignored_emphasis: BTreeMap<String, usize>,
    stress_requests: BTreeMap<String, usize>,
    ignored_tags: BTreeMap<String, usize>,
    mode_switches: BTreeMap<String, usize>,
}

impl Builder<'_, '_> {
    fn chapter(&mut self) -> &mut Chapter {
        if self.chapters.is_empty() {
            self.chapters.push(Chapter {
                index: 0,
                title: self.meta.title.clone().unwrap_or_default(),
                items: Vec::new(),
            });
        }
        self.chapters.last_mut().expect("chapter exists")
    }

    /// Records the pause before the next segment. An explicit pause wins over
    /// a default one, otherwise the longer one wins.
    fn want(&mut self, pause: Pause) {
        let replace = match &self.pending {
            None => true,
            Some(current) => match (
                current.kind == PauseKind::Explicit,
                pause.kind == PauseKind::Explicit,
            ) {
                (false, true) => true,
                (true, false) => false,
                _ => pause.ms >= current.ms,
            },
        };
        if replace {
            let anchor = self
                .pending
                .as_ref()
                .and_then(|p| p.anchor)
                .or(pause.anchor);
            self.pending = Some(Pause { anchor, ..pause });
        }
    }

    fn default_pause(&self, kind: PauseKind, anchor: Option<usize>) -> Pause {
        let p = &self.meta.pauses;
        let ms = match kind {
            PauseKind::Start => p.start,
            PauseKind::End => p.end,
            PauseKind::Sentence => p.sentence,
            PauseKind::Paragraph => p.paragraph,
            PauseKind::Heading => p.heading,
            PauseKind::Chapter => p.chapter,
            PauseKind::Scene => p.scene,
            PauseKind::Clause => p.clause,
            PauseKind::Explicit => 0,
        };
        Pause {
            ms,
            kind,
            mark: None,
            anchor,
        }
    }

    fn push_segment(&mut self, segment: Segment) {
        let pending = self.pending.take();
        let start = self.default_pause(PauseKind::Start, None);
        let chapter = self.chapter();
        if chapter.items.is_empty() {
            chapter.items.push(Item::Pause(start));
            // A pause written before the first sentence is kept in addition.
            if let Some(pause) = pending.filter(|p| p.kind == PauseKind::Explicit) {
                chapter.items.push(Item::Pause(pause));
            }
        } else if let Some(pause) = pending {
            chapter.items.push(Item::Pause(pause));
        }
        chapter.items.push(Item::Segment(segment));
    }

    /// Places a sound where the script has it: after the pause that was due, so a sound
    /// effect comes between two paragraphs and a bed starts with the next sentence.
    fn push_sound(&mut self, cue: Cue) {
        let pending = self.pending.take();
        let start = self.default_pause(PauseKind::Start, None);
        let waits = cue.waits();
        let chapter = self.chapter();
        if chapter.items.is_empty() {
            chapter.items.push(Item::Pause(start));
            if let Some(pause) = pending.filter(|p| p.kind == PauseKind::Explicit) {
                chapter.items.push(Item::Pause(pause));
            }
        } else if let Some(pause) = pending {
            chapter.items.push(Item::Pause(pause));
        }
        chapter.items.push(Item::Sound(cue));
        if waits {
            // After the sound the text goes on as after a paragraph.
            let pause = self.default_pause(PauseKind::Paragraph, None);
            self.want(pause);
        }
    }

    fn paragraph(&mut self, para: &Paragraph, kind: SegmentKind) -> Result<()> {
        self.paragraph += 1;
        let voice_name = para
            .speaker
            .as_ref()
            .map_or(self.default_voice.clone(), |s| s.name.clone());
        let voice = self
            .book
            .get(&voice_name)
            .map_err(|e| match (&e, &para.speaker) {
                (Error::Voice { name, message }, Some(_)) => Error::Voice {
                    name: name.clone(),
                    message: format!("{message} (speaker @{voice_name} in the script)"),
                },
                _ => e,
            })?;
        let voice = voice.clone();
        let caps = voice.capabilities();
        let (pieces, leading, trailing) = pieces(para, self.meta);
        if let Some(pause) = leading {
            self.want(pause);
        }
        let speaker_style = para.speaker.as_ref().and_then(|s| s.style.clone());
        let count = pieces.len();
        for (n, piece) in pieces.into_iter().enumerate() {
            // The last direction at or before the start of the piece applies.
            let style = para
                .marks
                .iter()
                .filter(|m| m.at <= piece.start)
                .filter_map(|m| match &m.kind {
                    MarkKind::Direction(text) => Some(text.clone()),
                    _ => None,
                })
                .next_back()
                .map_or(speaker_style.clone(), |text| {
                    if text.is_empty() { None } else { Some(text) }
                })
                .or_else(|| voice.style.clone());
            let text = para.text[piece.start..piece.end].to_owned();
            let spoken = spoken(para, piece.start, piece.end, &voice, self.meta);
            let language = voice
                .language
                .clone()
                .unwrap_or_else(|| self.meta.language.clone());
            let tokens = tokens(para, piece.start, piece.end);
            let stressed: Vec<&str> = tokens
                .iter()
                .filter(|t| t.emphasis == Emphasis::Strong && t.word.is_some())
                .map(|t| t.text.trim_matches(|c: char| !c.is_alphanumeric()))
                .collect();
            let instruct = if caps.emphasis == EmphasisMode::Instruction && !stressed.is_empty() {
                *self.stress_requests.entry(voice.key.clone()).or_default() += 1;
                let request = stress_request(&stressed, &language);
                Some(match &style {
                    Some(style) => format!("{style}; {request}"),
                    None => request,
                })
            } else {
                style.clone()
            };
            let prompt = uses_prompt(&voice, instruct.as_deref());
            if let Backend::Local(local) = &voice.backend
                && local.clone == CloneMode::Auto
                && local.ref_text.is_some()
                && !prompt
            {
                *self.mode_switches.entry(voice.key.clone()).or_default() += 1;
            }
            let base_key = hash(&[
                "v1",
                &voice.fingerprint,
                &language,
                &spoken,
                instruct.as_deref().unwrap_or(""),
                if prompt { "prompt" } else { "plain" },
            ]);
            let take = self.takes.get(&base_key).copied().unwrap_or(0);
            let key = if take == 0 {
                base_key.clone()
            } else {
                hash(&[&base_key, &take.to_string()])
            };
            let moderate = tokens
                .iter()
                .filter(|t| t.emphasis == Emphasis::Moderate)
                .count();
            if moderate > 0 {
                *self.ignored_emphasis.entry(voice.key.clone()).or_default() += moderate;
            }
            if !caps.tags {
                let tags = para
                    .marks
                    .iter()
                    .filter(|m| {
                        matches!(m.kind, MarkKind::Tag(_))
                            && m.at >= piece.start
                            && m.at < piece.end
                    })
                    .count();
                if tags > 0 {
                    *self.ignored_tags.entry(voice.key.clone()).or_default() += tags;
                }
            }
            let span = para.source_span(piece.start, piece.end);
            let index = self.next_index;
            self.next_index += 1;
            self.push_segment(Segment {
                index,
                kind,
                key,
                base_key,
                take,
                voice: voice.key.clone(),
                style,
                instruct,
                language,
                text,
                spoken,
                tokens,
                span,
                paragraph: self.paragraph,
            });
            let after = if n + 1 < count { piece.after } else { None };
            if let Some(mut pause) = after {
                pause.anchor = Some(span.end);
                self.want(pause);
            } else {
                let kind = if kind == SegmentKind::Heading {
                    PauseKind::Heading
                } else {
                    PauseKind::Paragraph
                };
                let pause = self.default_pause(kind, Some(span.end));
                self.pending = None;
                self.want(pause);
                if let Some(mut pause) = trailing.clone() {
                    pause.anchor = Some(span.end);
                    self.want(pause);
                }
            }
        }
        Ok(())
    }
}

/// Builds the plan for a parsed script.
///
/// # Errors
/// Returns an error when no voice is set or a voice cannot be resolved.
pub fn build<'a>(
    script: &'a Script,
    book: &mut VoiceBook<'a>,
    default_voice: Option<&str>,
    takes: &'a Takes,
) -> Result<Plan> {
    let meta = &script.meta;
    let default_voice = meta
        .voice
        .as_deref()
        .or(default_voice)
        .map(str::to_lowercase)
        .or_else(|| (meta.voices.len() == 1).then(|| meta.voices.keys().next().expect("one voice").to_lowercase()))
        .ok_or_else(|| {
            Error::Other(
                "no voice set. Add `voice: <name>` to the front matter, set [defaults] voice in the configuration, or \
                 pass --voice. `symsound voice list` shows the library."
                    .to_owned(),
            )
        })?;
    let mut builder = Builder {
        meta,
        book,
        takes,
        default_voice,
        chapters: Vec::new(),
        pending: None,
        next_index: 1,
        next_cue: 1,
        paragraph: 0,
        ignored_emphasis: BTreeMap::new(),
        stress_requests: BTreeMap::new(),
        ignored_tags: BTreeMap::new(),
        mode_switches: BTreeMap::new(),
    };
    for block in &script.blocks {
        match block {
            Block::Heading { level, para } => {
                if *level == 1 {
                    // Sounds written before the heading of a chapter that has no text yet
                    // belong to the chapter that starts here (music before `# Prolog`).
                    let mut carried = Vec::new();
                    if let Some(last) = builder
                        .chapters
                        .pop_if(|last| last.segments().next().is_none())
                    {
                        carried.extend(last.items.into_iter().filter_map(|item| match item {
                            Item::Sound(cue) => Some(cue),
                            _ => None,
                        }));
                    }
                    let index = builder.chapters.len();
                    builder.chapters.push(Chapter {
                        index,
                        title: para.text.clone(),
                        items: Vec::new(),
                    });
                    builder.pending = None;
                    for cue in carried {
                        builder.push_sound(cue);
                    }
                } else {
                    let pause = builder.default_pause(PauseKind::Chapter, None);
                    builder.want(pause);
                }
                if meta.speak_headings {
                    builder.paragraph(para, SegmentKind::Heading)?;
                }
            }
            Block::Paragraph(para) => builder.paragraph(para, SegmentKind::Text)?,
            Block::Pause { ms, span } => builder.want(Pause {
                ms: *ms,
                kind: PauseKind::Explicit,
                mark: Some(*span),
                anchor: None,
            }),
            Block::SceneBreak { .. } => {
                let pause = builder.default_pause(PauseKind::Scene, None);
                builder.want(pause);
            }
            Block::Sound(mark) => {
                let cue = Cue::new(mark, builder.next_cue);
                builder.next_cue += 1;
                builder.push_sound(cue);
            }
        }
    }
    let end = builder.default_pause(PauseKind::End, None);
    let mut warnings = script.warnings.clone();
    for (voice, count) in &builder.ignored_emphasis {
        warnings.push(Warning {
            line: 0,
            message: format!(
                "voice '{voice}': {count} word(s) with light emphasis (*word*) are kept in the script but not spoken differently; use **word** for stress"
            ),
        });
    }
    for (voice, count) in &builder.stress_requests {
        warnings.push(Warning {
            line: 0,
            message: format!(
                "voice '{voice}': {count} segment(s) ask for a stressed word by instruction; how clearly that is heard depends on the model"
            ),
        });
    }
    for (voice, count) in &builder.ignored_tags {
        warnings.push(Warning {
            line: 0,
            message: format!(
                "voice '{voice}' does not understand audio tags: {count} tag(s) are left out"
            ),
        });
    }
    for (voice, count) in &builder.mode_switches {
        warnings.push(Warning {
            line: 0,
            message: format!(
                "voice '{voice}': {count} segment(s) with a direction are cloned from the timbre only (clone: auto), \
                 which can sound slightly different from the other segments"
            ),
        });
    }
    let mut chapters = builder.chapters;
    chapters.retain(|chapter| {
        chapter
            .items
            .iter()
            .any(|item| matches!(item, Item::Segment(_)))
    });
    for (index, chapter) in chapters.iter_mut().enumerate() {
        chapter.index = index;
        // A pause after the last sentence has nothing to separate; the end pause replaces it.
        chapter.items.push(Item::Pause(end.clone()));
        if chapter.title.is_empty() {
            chapter.title = meta
                .title
                .clone()
                .unwrap_or_else(|| format!("{}", index + 1));
        }
    }
    let voices = builder.book.resolved().clone();
    Ok(Plan {
        title: meta.title.clone(),
        author: meta.author.clone(),
        cover: meta.cover.clone(),
        narrator: meta.narrator.clone(),
        language: meta.language.clone(),
        trim: meta.trim,
        chapters,
        voices,
        warnings,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use crate::script;
    use std::path::Path;

    fn voices(dir: &Path) -> std::path::PathBuf {
        let voices = dir.join("voices");
        for name in ["yan", "anna"] {
            std::fs::create_dir_all(voices.join(name)).unwrap();
            std::fs::write(voices.join(name).join("referenz.wav"), name).unwrap();
            std::fs::write(
                voices.join(name).join("voice.toml"),
                "ref = \"referenz.wav\"\nref_text = \"Der Bootsmann blickte hinaus.\"\n",
            )
            .unwrap();
        }
        voices
    }

    fn plan(source: &str, takes: &Takes) -> Plan {
        let tmp = tempfile::tempdir().unwrap();
        let voices = voices(tmp.path());
        let script = script::parse(source).unwrap();
        let config = Config::default();
        let mut book = VoiceBook::new(&script.meta.voices, tmp.path(), &voices, &config);
        build(&script, &mut book, Some("yan"), takes).unwrap()
    }

    #[test]
    fn the_clip_hash_is_stable_across_hash_library_versions() {
        // First 16 bytes of SHA-256("voice\0Hallo Welt.\0"), computed with Python's hashlib.
        // A changed value renames every existing clip.
        assert_eq!(
            hash(&["voice", "Hallo Welt."]),
            "429cbfae1ed2f9b8ab153c9f44643ee4"
        );
    }

    #[test]
    fn cover_and_narrator_are_not_part_of_the_clip_hash() {
        let plain = plan("Der Bootsmann blickte hinaus.\n", &Takes::new());
        let with_head = plan(
            "---\ncover: umschlag.png\nnarrator: Erzählerin\n---\nDer Bootsmann blickte hinaus.\n",
            &Takes::new(),
        );
        let keys = |p: &Plan| p.segments().map(|s| s.key.clone()).collect::<Vec<_>>();
        assert!(!keys(&plain).is_empty());
        assert_eq!(keys(&plain), keys(&with_head));
    }

    fn outline(chapter: &Chapter) -> Vec<String> {
        chapter
            .items
            .iter()
            .map(|item| match item {
                Item::Segment(s) => s.text.clone(),
                Item::Pause(p) => format!("<{:?} {}>", p.kind, p.ms),
                Item::Sound(c) => format!("<{} {}>", c.layer.word(), c.description),
            })
            .collect()
    }

    #[test]
    fn sentences_paragraphs_headings_and_explicit_pauses() {
        let source = "# Prolog\n\nErster Satz. Zweiter Satz. [900ms] Dritter Satz.\n\nNeuer Absatz. [1s]\n\n[2s]\n\nNach der Pause.\n\n***\n\nNeue Szene.\n";
        let plan = plan(source, &Takes::new());
        assert_eq!(plan.chapters.len(), 1);
        assert_eq!(plan.chapters[0].title, "Prolog");
        assert_eq!(
            outline(&plan.chapters[0]),
            [
                "<Start 300>",
                "Prolog",
                "<Heading 1000>",
                "Erster Satz.",
                "<Sentence 200>",
                "Zweiter Satz.",
                "<Explicit 900>",
                "Dritter Satz.",
                "<Paragraph 500>",
                "Neuer Absatz.",
                "<Explicit 2000>",
                "Nach der Pause.",
                "<Scene 1500>",
                "Neue Szene.",
                "<End 800>",
            ]
        );
    }

    #[test]
    fn pause_anchors_and_marks_point_into_the_source() {
        let source = "Erster Satz. Zweiter Satz. [900ms] Dritter Satz.\n\nNeuer Absatz.\n";
        let plan = plan(source, &Takes::new());
        let pauses: Vec<&Pause> = plan.chapters[0]
            .items
            .iter()
            .filter_map(|i| match i {
                Item::Pause(p) => Some(p),
                _ => None,
            })
            .collect();
        // After "Erster Satz." a mark would be inserted right behind the full stop.
        assert_eq!(pauses[1].kind, PauseKind::Sentence);
        assert_eq!(&source[..pauses[1].anchor.unwrap()], "Erster Satz.");
        let mark = pauses[2].mark.unwrap();
        assert_eq!(&source[mark.start..mark.end], "[900ms]");
        assert_eq!(pauses[3].kind, PauseKind::Paragraph);
        assert_eq!(
            &source[..pauses[3].anchor.unwrap()],
            "Erster Satz. Zweiter Satz. [900ms] Dritter Satz."
        );
    }

    #[test]
    fn speakers_directions_and_keys() {
        let source = "---\nlexicon:\n  PMS: P M S\n---\nDas PMS lief. {leise} Sehr leise. {} Wieder normal.\n\n@anna {besorgt}: „Wirklich?“ Sie **zweifelte**.\n\nDas PMS lief.\n";
        let plan = plan(source, &Takes::new());
        let segments: Vec<&Segment> = plan.segments().collect();
        assert_eq!(segments.len(), 6);
        assert_eq!(segments[0].spoken, "Das P M S lief.");
        assert_eq!(segments[0].text, "Das PMS lief.");
        assert_eq!(segments[0].style, None);
        assert_eq!(segments[1].style.as_deref(), Some("leise"));
        assert_eq!(segments[2].style, None);
        assert_eq!(segments[3].voice, "anna");
        assert_eq!(segments[3].style.as_deref(), Some("besorgt"));
        assert_eq!(segments[4].style.as_deref(), Some("besorgt"));
        let word = segments[4]
            .tokens
            .iter()
            .find(|t| t.emphasis == Emphasis::Strong)
            .unwrap();
        assert_eq!(word.text, "zweifelte.");
        let span = word.word.unwrap();
        assert_eq!(&source[span.start..span.end], "zweifelte");
        // Same text, voice and direction: same clip. Different voice: different clip.
        assert_eq!(segments[0].key, segments[5].key);
        assert_ne!(segments[0].key, segments[2].key);
        assert_eq!(plan.voices.len(), 2);
        assert_eq!(
            segments[4].instruct.as_deref(),
            Some("besorgt; betone das Wort „zweifelte“ deutlich")
        );
        assert_eq!(segments[3].instruct.as_deref(), Some("besorgt"));
        assert!(
            plan.warnings
                .iter()
                .any(|w| w.message.contains("stressed word"))
        );
        assert!(
            plan.warnings
                .iter()
                .any(|w| w.message.contains("timbre only"))
        );
    }

    #[test]
    fn a_retake_changes_the_key_of_one_segment_only() {
        let source = "Erster Satz. Zweiter Satz.\n";
        let first = plan(source, &Takes::new());
        let base = first.segments().nth(1).unwrap().base_key.clone();
        let takes = Takes::from([(base, 2)]);
        let second = plan(source, &takes);
        let a: Vec<&Segment> = first.segments().collect();
        let b: Vec<&Segment> = second.segments().collect();
        assert_eq!(a[0].key, b[0].key);
        assert_ne!(a[1].key, b[1].key);
        assert_eq!(a[1].base_key, b[1].base_key);
        assert_eq!(b[1].take, 2);
    }

    #[test]
    fn chapters_follow_first_level_headings() {
        let source = "---\ntitle: Buch\n---\nVorwort ohne Überschrift.\n\n# Eins\n\nText.\n\n## Unterabschnitt\n\nMehr.\n\n# Zwei\n\nEnde.\n";
        let plan = plan(source, &Takes::new());
        let titles: Vec<&str> = plan.chapters.iter().map(|c| c.title.as_str()).collect();
        assert_eq!(titles, ["Buch", "Eins", "Zwei"]);
        assert_eq!(
            outline(&plan.chapters[1]),
            [
                "<Start 300>",
                "Eins",
                "<Heading 1000>",
                "Text.",
                "<Chapter 1500>",
                "Unterabschnitt",
                "<Heading 1000>",
                "Mehr.",
                "<End 800>"
            ]
        );
    }

    #[test]
    fn brackets_are_spoken_as_commas() {
        for (written, spoken) in [
            (
                "etwas, das hineinkommt (Input), in etwas, das herauskommt (Output).",
                "etwas, das hineinkommt, Input, in etwas, das herauskommt, Output.",
            ),
            (
                "Um drei (15 Uhr) war alles fertig.",
                "Um drei, 15 Uhr, war alles fertig.",
            ),
            ("(Leise) Sie ging.", "Leise, Sie ging."),
            (
                "Sie ging, (leise) wie immer.",
                "Sie ging, leise, wie immer.",
            ),
            ("Ohne Klammern.", "Ohne Klammern."),
        ] {
            assert_eq!(unbracket(written), spoken);
        }
    }

    #[test]
    fn tags_reach_the_engine_by_their_english_name() {
        use crate::config::ProviderKind;
        use crate::voice::{Backend, ProviderVoice};
        let eleven = Voice {
            key: "host".to_owned(),
            backend: Backend::Provider(ProviderVoice {
                provider: "p".to_owned(),
                kind: ProviderKind::Elevenlabs,
                base_url: String::new(),
                api_key: None,
                model: "eleven_v3".to_owned(),
                voice: "v1".to_owned(),
            }),
            style: None,
            language: None,
            fingerprint: String::new(),
            library: None,
        };
        let spoken_of = |source: &str| {
            let script = script::parse(source).unwrap();
            let para = script
                .blocks
                .iter()
                .find_map(|b| match b {
                    script::Block::Paragraph(p) => Some(p),
                    _ => None,
                })
                .unwrap();
            spoken(para, 0, para.text.len(), &eleven, &script.meta)
        };
        let german = spoken_of("[lacht] Das war knapp. [Räuspert sich] Also.\n");
        assert_eq!(german, "[laughs] Das war knapp. [clears throat] Also.");
        assert_eq!(
            spoken_of("[laughs] Das war knapp. [clears throat] Also.\n"),
            german
        );
        assert_eq!(
            spoken_of("[strong French accent] Bonjour.\n"),
            "[strong French accent] Bonjour."
        );
    }

    #[test]
    fn lexicon_matches_whole_words_only() {
        let lexicon = vec![
            ("PMS-Team".to_owned(), "P M S Team".to_owned()),
            ("PMS".to_owned(), "P M S".to_owned()),
        ];
        assert_eq!(
            apply_lexicon("Das PMS, das PMS-Team und PMSX.", &lexicon),
            "Das P M S, das P M S Team und PMSX."
        );
    }

    #[test]
    fn sounds_take_their_place_between_paragraphs() {
        let source = "[music: calm piano]\n\n# Prolog\n\nErster Satz.\n\n[sfx: door creaks]\n\nZweiter Satz.\n\n[sfx: knock {take 2} ~]\n\nDritter Satz.\n\n[music: stop]\n";
        let built = plan(source, &Takes::new());
        assert_eq!(built.chapters.len(), 1);
        assert_eq!(
            outline(&built.chapters[0]),
            [
                "<Start 300>",
                "<music calm piano>",
                "Prolog",
                "<Heading 1000>",
                "Erster Satz.",
                "<Paragraph 500>",
                "<sfx door creaks>",
                "<Paragraph 500>",
                "Zweiter Satz.",
                "<Paragraph 500>",
                "<sfx knock>",
                "Dritter Satz.",
                "<Paragraph 500>",
                "<music >",
                "<End 800>",
            ]
        );
        let cues: Vec<&Cue> = built.cues().collect();
        assert_eq!(
            cues.iter().map(|c| c.index).collect::<Vec<_>>(),
            [1, 2, 3, 4]
        );
        assert!(cues[0].make_seconds > BED_SECONDS);
        assert!(cues[1].waits() && !cues[2].waits());
        assert_eq!(cues[1].seconds, SFX_SECONDS);
        assert!(cues[3].stop && cues[3].key.is_empty());
        // Another take is another clip; the same mark is the same clip.
        let again = plan(source, &Takes::new());
        assert_eq!(again.cues().nth(1).unwrap().key, cues[1].key);
        let first = plan(&source.replace(" {take 2}", ""), &Takes::new());
        assert_ne!(first.cues().nth(2).unwrap().key, cues[2].key);
        // Sound marks change no key of the speech.
        let speech = plan(
            "# Prolog\n\nErster Satz.\n\nZweiter Satz.\n\nDritter Satz.\n",
            &Takes::new(),
        );
        let keys = |p: &Plan| p.segments().map(|s| s.key.clone()).collect::<Vec<_>>();
        assert_eq!(keys(&speech), keys(&built));
        assert!(built.has_sounds() && !speech.has_sounds());
    }
}
