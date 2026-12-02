//! Speech script (`.voice.md`) parser.
//!
//! A speech script is ordinary Markdown prose plus four kinds of marks that
//! change how it is spoken. Plain text without any mark is a valid script.
//!
//! ```text
//! @anna {leise}: „Wir brauchen einen Plan.“     speaker and direction
//! Das war **genau** das Problem. [600ms]        emphasis and pause
//! [sfx: heavy door creaks open {4s}]            a sound, on a line of its own
//! ```
//!
//! Every parsed piece remembers its byte position in the source, so an editor
//! can change one pause or one emphasis without rewriting the file.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use yaml_rust2::{Yaml, YamlLoader};

use crate::voice::VoiceSpec;
use crate::{Error, Result};

/// Byte range in the script source.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Span {
    pub start: usize,
    pub end: usize,
}

impl Span {
    #[must_use]
    pub const fn new(start: usize, end: usize) -> Self {
        Self { start, end }
    }
}

#[derive(Clone, Debug)]
pub struct Script {
    pub meta: Meta,
    pub blocks: Vec<Block>,
    pub warnings: Vec<Warning>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Warning {
    pub line: usize,
    pub message: String,
}

#[derive(Clone, Debug)]
pub enum Block {
    Heading {
        level: u8,
        para: Paragraph,
    },
    Paragraph(Paragraph),
    /// A pause on a line of its own. It replaces the default pause at this place.
    Pause {
        ms: u32,
        span: Span,
    },
    /// Thematic break (`***`): a scene change.
    SceneBreak {
        span: Span,
    },
    /// Music, ambience or a sound effect, on a line of its own.
    Sound(SoundMark),
}

/// What a sound mark asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SoundLayer {
    /// A bed under the speech until the next music mark or the end of the chapter.
    Music,
    /// A second bed (rain, a hall, a crowd) that can run together with music.
    Ambience,
    /// A sound at one place.
    Sfx,
}

impl SoundLayer {
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Self::Music => "music",
            Self::Ambience => "ambience",
            Self::Sfx => "sfx",
        }
    }

    #[must_use]
    pub fn from_word(word: &str) -> Option<Self> {
        match word.trim().to_lowercase().as_str() {
            "music" => Some(Self::Music),
            "ambience" => Some(Self::Ambience),
            "sfx" => Some(Self::Sfx),
            _ => None,
        }
    }

    #[must_use]
    pub const fn is_bed(self) -> bool {
        !matches!(self, Self::Sfx)
    }
}

/// `[music: calm piano {60s, -6dB}]`, `[sfx: door creaks ~]`, `[music: stop]`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SoundMark {
    pub layer: SoundLayer,
    /// What it should sound like; empty for `stop`.
    pub description: String,
    /// `[music: stop]` ends the bed of its layer.
    pub stop: bool,
    /// `~`: a sound effect that lies under the next sentence instead of being waited for.
    pub under: bool,
    /// Length of the clip (for a bed: of the loop), in seconds.
    pub seconds: Option<f32>,
    /// Level relative to the usual level of the layer, in dB.
    pub gain_db: Option<f32>,
    /// Version of the sound, 1 for the first.
    pub take: Option<u32>,
    /// The whole mark, brackets included.
    pub span: Span,
}

impl SoundMark {
    /// The mark as it is written in a script.
    #[must_use]
    pub fn to_text(&self) -> String {
        if self.stop {
            return format!("[{}: stop]", self.layer.word());
        }
        let mut settings = Vec::new();
        if let Some(seconds) = self.seconds {
            settings.push(format!("{}s", trim_number(seconds)));
        }
        if let Some(gain) = self.gain_db {
            let sign = if gain > 0.0 { "+" } else { "" };
            settings.push(format!("{sign}{}dB", trim_number(gain)));
        }
        if let Some(take) = self.take.filter(|&t| t > 1) {
            settings.push(format!("take {take}"));
        }
        let mut text = format!("[{}: {}", self.layer.word(), self.description.trim());
        if !settings.is_empty() {
            text.push_str(&format!(" {{{}}}", settings.join(", ")));
        }
        if self.under {
            text.push_str(" ~");
        }
        text.push(']');
        text
    }
}

fn trim_number(value: f32) -> String {
    let text = format!("{value:.2}");
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

/// Reads the inside of a bracket as a sound mark. `None` when it does not start with
/// `music:`, `ambience:` or `sfx:`; `Err` with a message when it does but is not valid.
pub fn parse_sound(inner: &str, span: Span) -> Option<std::result::Result<SoundMark, String>> {
    let (word, rest) = inner.split_once(':')?;
    let layer = SoundLayer::from_word(word)?;
    let mut rest = rest.trim().to_owned();
    let mut under = false;
    let mut settings = None;
    // `~` and `{…}` close the mark, in either order.
    for _ in 0..2 {
        if let Some(stripped) = rest.strip_suffix('~') {
            under = true;
            rest = stripped.trim_end().to_owned();
        }
        if rest.ends_with('}')
            && let Some(open) = rest.rfind('{')
        {
            settings = Some(rest[open + 1..rest.len() - 1].to_owned());
            rest = rest[..open].trim_end().to_owned();
        }
    }
    let mut mark = SoundMark {
        layer,
        description: rest.clone(),
        stop: rest.eq_ignore_ascii_case("stop"),
        under,
        seconds: None,
        gain_db: None,
        take: None,
        span,
    };
    if mark.stop {
        mark.description.clear();
        if !layer.is_bed() {
            return Some(Err("only music and ambience can stop".to_owned()));
        }
        return Some(Ok(mark));
    }
    if mark.description.is_empty() {
        return Some(Err(format!("[{}: …] needs a description", layer.word())));
    }
    if under && layer.is_bed() {
        return Some(Err(
            "~ is for sound effects; music and ambience always lie under the speech".to_owned(),
        ));
    }
    for item in settings
        .iter()
        .flat_map(|s| s.split(','))
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let lower = item.to_lowercase().replace(' ', "");
        if let Some(number) = lower.strip_suffix("db") {
            match number.replace(',', ".").parse::<f32>() {
                Ok(gain) if (-60.0..=20.0).contains(&gain) => mark.gain_db = Some(gain),
                _ => {
                    return Some(Err(format!(
                        "level '{item}' is not between -60dB and +20dB"
                    )));
                }
            }
        } else if let Some(number) = lower.strip_prefix("take") {
            match number.parse::<u32>() {
                Ok(take) if (1..=99).contains(&take) => mark.take = Some(take),
                _ => return Some(Err(format!("'{item}' is not a take between 1 and 99"))),
            }
        } else if let Some(ms) = parse_duration(item) {
            if !(500..=384_000).contains(&ms) {
                return Some(Err(format!(
                    "length '{item}' is not between 0.5 s and 384 s"
                )));
            }
            mark.seconds = Some(ms as f32 / 1000.0);
        } else {
            return Some(Err(format!(
                "unknown setting '{item}' (a length such as 4s, a level such as -6dB, or take 2)"
            )));
        }
    }
    Some(Ok(mark))
}

/// Default pauses in milliseconds. Sentence and paragraph follow the settings
/// that were approved by ear for German narration (0.2 s and 0.5 s).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Pauses {
    pub sentence: u32,
    pub paragraph: u32,
    /// After a heading, before the text below it.
    pub heading: u32,
    /// Before a chapter heading that is not the first thing in the mix.
    pub chapter: u32,
    pub scene: u32,
    /// Between the parts of a sentence that had to be cut because of its length.
    pub clause: u32,
    /// Silence at the very start and end of a rendered chapter.
    pub start: u32,
    pub end: u32,
}

impl Default for Pauses {
    fn default() -> Self {
        Self {
            sentence: 200,
            paragraph: 500,
            heading: 1000,
            chapter: 1500,
            scene: 1500,
            clause: 120,
            start: 300,
            end: 800,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Meta {
    pub title: Option<String>,
    pub author: Option<String>,
    /// Cover image for exports, relative to the script. It does not affect the audio.
    pub cover: Option<String>,
    /// Narrator written as album artist and composer in exports. It does not affect the audio.
    pub narrator: Option<String>,
    /// `de` or `en`. Drives sentence splitting hints and the engine language.
    pub language: String,
    /// Key of the voice that reads everything without a speaker mark.
    pub voice: Option<String>,
    pub voices: BTreeMap<String, VoiceSpec>,
    pub pauses: Pauses,
    /// Spoken replacements for whole words, applied before synthesis only.
    pub lexicon: Vec<(String, String)>,
    pub speak_headings: bool,
    /// Longest text handed to the engine in one piece.
    pub max_chars: usize,
    /// Cut silence at the edges of every clip, so pauses are exactly as written.
    pub trim: bool,
}

impl Default for Meta {
    fn default() -> Self {
        Self {
            title: None,
            author: None,
            cover: None,
            narrator: None,
            language: "de".to_owned(),
            voice: None,
            voices: BTreeMap::new(),
            pauses: Pauses::default(),
            lexicon: Vec::new(),
            speak_headings: true,
            max_chars: 400,
            trim: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Emphasis {
    None,
    Moderate,
    Strong,
}

/// One emphasised stretch of text with the position of its two markers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EmRun {
    pub level: Emphasis,
    /// Byte range in [`Paragraph::text`].
    pub start: usize,
    pub end: usize,
    pub open: Span,
    pub close: Span,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MarkKind {
    Pause(u32),
    /// Stage direction. Empty text resets to the speaker's default.
    Direction(String),
    /// Audio tag as written, e.g. `[laughs]` or its German name `[lacht]`.
    Tag(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mark {
    /// Byte position in [`Paragraph::text`] the mark stands before.
    pub at: usize,
    pub kind: MarkKind,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Speaker {
    pub name: String,
    pub style: Option<String>,
    /// The whole prefix including the colon and the blanks after it.
    pub span: Span,
}

#[derive(Clone, Debug)]
pub struct Paragraph {
    pub speaker: Option<Speaker>,
    /// Text as it is shown and spoken: marks removed, whitespace collapsed.
    pub text: String,
    /// Source start of the character each text byte belongs to.
    pub src_start: Vec<usize>,
    /// Source end of the character each text byte belongs to.
    pub src_end: Vec<usize>,
    pub emphasis: Vec<EmRun>,
    pub marks: Vec<Mark>,
    pub span: Span,
}

impl Paragraph {
    /// Source range of a non-empty byte range of [`Self::text`].
    #[must_use]
    pub fn source_span(&self, start: usize, end: usize) -> Span {
        debug_assert!(start < end && end <= self.text.len());
        Span::new(self.src_start[start], self.src_end[end - 1])
    }
}

// ---------------------------------------------------------------- front matter

#[derive(Deserialize)]
#[serde(untagged)]
enum DurationRaw {
    Ms(u32),
    Text(String),
}

impl DurationRaw {
    fn ms(&self) -> std::result::Result<u32, String> {
        match self {
            Self::Ms(ms) => Ok(*ms),
            Self::Text(text) => parse_duration(text)
                .ok_or_else(|| format!("'{text}' is not a duration like 300ms or 1.5s")),
        }
    }
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct PausesRaw {
    sentence: Option<DurationRaw>,
    paragraph: Option<DurationRaw>,
    heading: Option<DurationRaw>,
    chapter: Option<DurationRaw>,
    scene: Option<DurationRaw>,
    clause: Option<DurationRaw>,
    start: Option<DurationRaw>,
    end: Option<DurationRaw>,
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct MetaRaw {
    title: Option<String>,
    author: Option<String>,
    cover: Option<String>,
    narrator: Option<String>,
    language: Option<String>,
    voice: Option<String>,
    #[serde(default)]
    voices: BTreeMap<String, VoiceSpec>,
    #[serde(default, alias = "pauses")]
    pause: PausesRaw,
    #[serde(default)]
    lexicon: BTreeMap<String, String>,
    speak_headings: Option<bool>,
    max_chars: Option<usize>,
    trim: Option<bool>,
}

fn yaml_to_json(yaml: &Yaml) -> std::result::Result<serde_json::Value, String> {
    use serde_json::Value;
    Ok(match yaml {
        Yaml::Null => Value::Null,
        Yaml::Boolean(value) => Value::Bool(*value),
        Yaml::Integer(value) => Value::from(*value),
        Yaml::Real(text) => text
            .parse::<f64>()
            .ok()
            .and_then(serde_json::Number::from_f64)
            .map_or_else(|| Value::String(text.clone()), Value::Number),
        Yaml::String(text) => Value::String(text.clone()),
        Yaml::Array(items) => Value::Array(
            items
                .iter()
                .map(yaml_to_json)
                .collect::<std::result::Result<_, _>>()?,
        ),
        Yaml::Hash(map) => {
            let mut object = serde_json::Map::new();
            for (key, value) in map {
                let key = match key {
                    Yaml::String(text) => text.clone(),
                    Yaml::Integer(number) => number.to_string(),
                    Yaml::Real(text) => text.clone(),
                    Yaml::Boolean(flag) => flag.to_string(),
                    other => return Err(format!("unsupported key {other:?}")),
                };
                object.insert(key, yaml_to_json(value)?);
            }
            Value::Object(object)
        }
        Yaml::Alias(_) => return Err("YAML aliases are not supported".to_owned()),
        Yaml::BadValue => return Err("invalid value".to_owned()),
    })
}

fn parse_meta(yaml: &str) -> Result<Meta> {
    let docs = YamlLoader::load_from_str(yaml).map_err(|e| Error::FrontMatter(e.to_string()))?;
    let Some(doc) = docs.first() else {
        return Ok(Meta::default());
    };
    if matches!(doc, Yaml::Null) {
        return Ok(Meta::default());
    }
    let json = yaml_to_json(doc).map_err(Error::FrontMatter)?;
    let raw: MetaRaw =
        serde_json::from_value(json).map_err(|e| Error::FrontMatter(e.to_string()))?;
    let mut meta = Meta {
        title: raw.title,
        author: raw.author,
        cover: raw.cover,
        narrator: raw.narrator,
        voice: raw.voice,
        voices: raw.voices,
        ..Meta::default()
    };
    if let Some(language) = raw.language {
        meta.language = normalize_language(&language)
            .ok_or_else(|| {
                Error::FrontMatter(format!(
                    "language '{language}' is not supported, use de or en"
                ))
            })?
            .to_owned();
    }
    let pause = |field: Option<DurationRaw>, default: u32, name: &str| -> Result<u32> {
        field.map_or(Ok(default), |raw| {
            raw.ms()
                .map_err(|e| Error::FrontMatter(format!("pause.{name}: {e}")))
        })
    };
    let defaults = Pauses::default();
    meta.pauses = Pauses {
        sentence: pause(raw.pause.sentence, defaults.sentence, "sentence")?,
        paragraph: pause(raw.pause.paragraph, defaults.paragraph, "paragraph")?,
        heading: pause(raw.pause.heading, defaults.heading, "heading")?,
        chapter: pause(raw.pause.chapter, defaults.chapter, "chapter")?,
        scene: pause(raw.pause.scene, defaults.scene, "scene")?,
        clause: pause(raw.pause.clause, defaults.clause, "clause")?,
        start: pause(raw.pause.start, defaults.start, "start")?,
        end: pause(raw.pause.end, defaults.end, "end")?,
    };
    // Longer entries first, so "PMS-Team" wins over "PMS".
    meta.lexicon = raw
        .lexicon
        .into_iter()
        .filter(|(from, _)| !from.is_empty())
        .collect();
    meta.lexicon
        .sort_by(|a, b| b.0.len().cmp(&a.0.len()).then_with(|| a.0.cmp(&b.0)));
    if let Some(value) = raw.speak_headings {
        meta.speak_headings = value;
    }
    if let Some(value) = raw.max_chars {
        if !(80..=2000).contains(&value) {
            return Err(Error::FrontMatter(
                "max_chars must be between 80 and 2000".to_owned(),
            ));
        }
        meta.max_chars = value;
    }
    if let Some(value) = raw.trim {
        meta.trim = value;
    }
    Ok(meta)
}

/// Maps the language names people write to the two supported codes.
#[must_use]
pub fn normalize_language(input: &str) -> Option<&'static str> {
    match input.trim().to_lowercase().as_str() {
        "de" | "deu" | "ger" | "german" | "deutsch" | "de-de" | "de-at" | "de-ch" => Some("de"),
        "en" | "eng" | "english" | "englisch" | "en-us" | "en-gb" => Some("en"),
        _ => None,
    }
}

/// Parses `300ms`, `1.5s`, `1,5 s` or `pause 2s`. Capped at ten minutes.
#[must_use]
pub fn parse_duration(input: &str) -> Option<u32> {
    let lower = input.trim().to_lowercase();
    let rest = lower
        .strip_prefix("pause")
        .map_or(lower.as_str(), str::trim_start);
    let (number, factor) = if let Some(number) = rest.strip_suffix("ms") {
        (number, 1.0)
    } else {
        let number = rest.strip_suffix('s')?;
        (number, 1000.0)
    };
    let number = number.trim_end().replace(',', ".");
    if number.is_empty() || !number.chars().all(|c| c.is_ascii_digit() || c == '.') {
        return None;
    }
    let value: f64 = number.parse().ok()?;
    let ms = (value * factor).round();
    (0.0..=600_000.0).contains(&ms).then_some(ms as u32)
}

// ------------------------------------------------------------------- body

/// One character of a paragraph with the source bytes it stands for.
#[derive(Clone, Copy)]
struct Ch {
    c: char,
    off: usize,
    len: usize,
}

fn line_of(source: &str, offset: usize) -> usize {
    source.as_bytes()[..offset.min(source.len())]
        .iter()
        .filter(|b| **b == b'\n')
        .count()
        + 1
}

/// Splits the front matter off. Returns the YAML text and the body offset.
pub fn split_front_matter(source: &str) -> (Option<&str>, usize) {
    let bom = if source.starts_with('\u{feff}') { 3 } else { 0 };
    let rest = &source[bom..];
    let Some(after_open) = rest
        .strip_prefix("---\n")
        .or_else(|| rest.strip_prefix("---\r\n"))
    else {
        return (None, bom);
    };
    let open_len = rest.len() - after_open.len();
    let mut offset = 0;
    for line in after_open.split_inclusive('\n') {
        if line.trim_end_matches(['\n', '\r']) == "---" {
            let yaml = &after_open[..offset];
            return (Some(yaml), bom + open_len + offset + line.len());
        }
        offset += line.len();
    }
    (None, bom)
}

struct Parser<'a> {
    source: &'a str,
    blocks: Vec<Block>,
    warnings: Vec<Warning>,
    /// Source ranges of the lines of the paragraph being collected.
    lines: Vec<(usize, usize)>,
}

impl<'a> Parser<'a> {
    fn warn(&mut self, offset: usize, message: impl Into<String>) {
        self.warnings.push(Warning {
            line: line_of(self.source, offset),
            message: message.into(),
        });
    }

    fn buffer(&self, lines: &[(usize, usize)]) -> Vec<Ch> {
        let mut buf = Vec::new();
        for (index, &(start, end)) in lines.iter().enumerate() {
            if index > 0 {
                let prev_end = lines[index - 1].1;
                buf.push(Ch {
                    c: ' ',
                    off: prev_end,
                    len: start - prev_end,
                });
            }
            for (pos, c) in self.source[start..end].char_indices() {
                buf.push(Ch {
                    c,
                    off: start + pos,
                    len: c.len_utf8(),
                });
            }
        }
        buf
    }

    fn flush(&mut self) {
        if self.lines.is_empty() {
            return;
        }
        let lines = std::mem::take(&mut self.lines);
        let buf = self.buffer(&lines);
        let span = Span::new(lines[0].0, lines[lines.len() - 1].1);
        let para = self.inline(&buf, span, true);
        if para.text.is_empty() {
            if para
                .marks
                .iter()
                .any(|m| matches!(m.kind, MarkKind::Direction(_)))
            {
                self.warn(span.start, "direction without text has no effect");
            }
            // A paragraph that only holds pauses still counts as a pause.
            for mark in &para.marks {
                if let MarkKind::Pause(ms) = mark.kind {
                    self.blocks.push(Block::Pause {
                        ms,
                        span: mark.span,
                    });
                }
            }
            return;
        }
        self.blocks.push(Block::Paragraph(para));
    }

    fn heading(&mut self, level: u8, start: usize, end: usize) {
        let buf = self.buffer(&[(start, end)]);
        let para = self.inline(&buf, Span::new(start, end), false);
        if para.text.is_empty() {
            self.warn(start, "empty heading skipped");
            return;
        }
        self.blocks.push(Block::Heading { level, para });
    }

    #[allow(clippy::too_many_lines)]
    fn inline(&mut self, buf: &[Ch], span: Span, allow_speaker: bool) -> Paragraph {
        let mut out = Out::default();
        let mut i = 0;

        let speaker = if allow_speaker {
            parse_speaker(buf, &mut i)
        } else {
            None
        };

        // Open emphasis: (marker char, marker length, index of the closing marker, run index).
        let mut open: Option<(char, usize, usize, usize)> = None;
        // Link text in progress: index of `]` and index after `)`.
        let mut link: Option<(usize, usize)> = None;

        while i < buf.len() {
            let ch = buf[i];
            if let Some((close, after)) = link
                && i == close
            {
                link = None;
                i = after;
                continue;
            }
            if let Some((marker, len, close_at, run)) = open {
                if i == close_at {
                    let close_end = buf[i + len - 1].off + buf[i + len - 1].len;
                    out.emphasis[run].end = out.text.len();
                    out.emphasis[run].close = Span::new(ch.off, close_end);
                    open = None;
                    i += len;
                    continue;
                }
                if ch.c == '*' || ch.c == '_' && marker == '_' {
                    // No nesting: stray markers inside a run are dropped.
                    i += 1;
                    continue;
                }
            }
            match ch.c {
                '\\' if i + 1 < buf.len() && buf[i + 1].c.is_ascii_punctuation() => {
                    out.push(buf[i + 1].c, buf[i + 1].off, buf[i + 1].len);
                    i += 2;
                }
                '<' => {
                    if let Some(end) = skip_markup(buf, i) {
                        i = end;
                    } else {
                        out.push(ch.c, ch.off, ch.len);
                        i += 1;
                    }
                }
                '!' if i + 1 < buf.len() && buf[i + 1].c == '[' => {
                    if let Some((_, Some(after))) = bracket(buf, i + 1) {
                        i = after;
                    } else {
                        out.push(ch.c, ch.off, ch.len);
                        i += 1;
                    }
                }
                '[' => match bracket(buf, i) {
                    Some((close, Some(after))) => {
                        link = Some((close, after));
                        i += 1;
                    }
                    Some((close, None)) => {
                        let inner: String = buf[i + 1..close].iter().map(|c| c.c).collect();
                        let mark_span = Span::new(ch.off, buf[close].off + buf[close].len);
                        if let Some(ms) = parse_duration(&inner) {
                            out.mark(MarkKind::Pause(ms), mark_span);
                            i = close + 1;
                        } else if inner.starts_with('^') {
                            i = close + 1;
                        } else if parse_sound(&inner, mark_span).is_some() {
                            self.warn(
                                ch.off,
                                "a sound mark goes on a line of its own; this one is left out",
                            );
                            i = close + 1;
                        } else if is_tag(&inner) {
                            if crate::tags::canonical(&inner).is_none() {
                                self.warn(
                                    ch.off,
                                    format!(
                                        "audio tag [{}] is not in the tag list; voices that take tags get it as written, and engines with a fixed list leave it out",
                                        inner.trim()
                                    ),
                                );
                            }
                            out.mark(MarkKind::Tag(inner.trim().to_owned()), mark_span);
                            i = close + 1;
                        } else {
                            out.push(ch.c, ch.off, ch.len);
                            i += 1;
                        }
                    }
                    None => {
                        out.push(ch.c, ch.off, ch.len);
                        i += 1;
                    }
                },
                '{' => {
                    let close = buf[i + 1..]
                        .iter()
                        .take(160)
                        .position(|c| c.c == '}' || c.c == '{');
                    match close.map(|p| i + 1 + p) {
                        Some(close) if buf[close].c == '}' => {
                            let inner: String = buf[i + 1..close].iter().map(|c| c.c).collect();
                            let mark_span = Span::new(ch.off, buf[close].off + buf[close].len);
                            out.mark(MarkKind::Direction(inner.trim().to_owned()), mark_span);
                            i = close + 1;
                        }
                        _ => {
                            out.push(ch.c, ch.off, ch.len);
                            i += 1;
                        }
                    }
                }
                '*' | '_' if open.is_none() => {
                    if let Some((len, consumed, close_at)) = emphasis_open(buf, i) {
                        let open_end = buf[i + consumed - 1].off + buf[i + consumed - 1].len;
                        out.emphasis.push(EmRun {
                            level: if len >= 2 {
                                Emphasis::Strong
                            } else {
                                Emphasis::Moderate
                            },
                            start: out.pending_start(),
                            end: 0,
                            open: Span::new(ch.off, open_end),
                            close: Span::new(0, 0),
                        });
                        open = Some((ch.c, len, close_at, out.emphasis.len() - 1));
                        i += consumed;
                    } else {
                        out.push(ch.c, ch.off, ch.len);
                        i += 1;
                    }
                }
                '`' => i += 1,
                _ => {
                    out.push(ch.c, ch.off, ch.len);
                    i += 1;
                }
            }
        }
        out.finish();
        if let Some(speaker) = &speaker
            && out.text.is_empty()
        {
            self.warn(
                speaker.span.start,
                format!("speaker @{} without text", speaker.name),
            );
        }
        Paragraph {
            speaker,
            text: out.text,
            src_start: out.src_start,
            src_end: out.src_end,
            emphasis: out
                .emphasis
                .into_iter()
                .filter(|run| run.start < run.end)
                .collect(),
            marks: out.marks,
            span,
        }
    }
}

#[derive(Default)]
struct Out {
    text: String,
    src_start: Vec<usize>,
    src_end: Vec<usize>,
    emphasis: Vec<EmRun>,
    marks: Vec<Mark>,
}

impl Out {
    fn push(&mut self, c: char, off: usize, len: usize) {
        let c = match c {
            // Soft hyphen and zero-width characters carry no speech.
            '\u{ad}' | '\u{200b}' | '\u{200c}' | '\u{200d}' | '\u{feff}' => return,
            c if c.is_whitespace() => ' ',
            c => c,
        };
        if c == ' ' && (self.text.is_empty() || self.text.ends_with(' ')) {
            return;
        }
        self.text.push(c);
        for _ in 0..c.len_utf8() {
            self.src_start.push(off);
            self.src_end.push(off + len);
        }
    }

    /// Text position the next visible character will get.
    fn pending_start(&self) -> usize {
        self.text.len()
    }

    fn mark(&mut self, kind: MarkKind, span: Span) {
        self.marks.push(Mark {
            at: self.text.len(),
            kind,
            span,
        });
    }

    fn finish(&mut self) {
        if self.text.ends_with(' ') {
            self.text.pop();
            self.src_start.pop();
            self.src_end.pop();
        }
        let len = self.text.len();
        for mark in &mut self.marks {
            mark.at = mark.at.min(len);
        }
        for run in &mut self.emphasis {
            run.end = run.end.min(len);
            // A run that opened before a blank starts at the first letter.
            while run.start < run.end && self.text.as_bytes()[run.start] == b' ' {
                run.start += 1;
            }
            while run.end > run.start && self.text.as_bytes()[run.end - 1] == b' ' {
                run.end -= 1;
            }
        }
    }
}

/// `@name:` or `@name {direction}:` at the start of a paragraph.
fn parse_speaker(buf: &[Ch], i: &mut usize) -> Option<Speaker> {
    if buf.first()?.c != '@' {
        return None;
    }
    let mut j = 1;
    while j < buf.len() && (buf[j].c.is_alphanumeric() || buf[j].c == '_' || buf[j].c == '-') {
        j += 1;
    }
    if j == 1 {
        return None;
    }
    let name: String = buf[1..j].iter().map(|c| c.c).collect();
    while j < buf.len() && buf[j].c == ' ' {
        j += 1;
    }
    let mut style = None;
    if j < buf.len() && buf[j].c == '{' {
        let close = buf[j + 1..].iter().take(160).position(|c| c.c == '}')? + j + 1;
        let inner: String = buf[j + 1..close].iter().map(|c| c.c).collect();
        let inner = inner.trim();
        if !inner.is_empty() {
            style = Some(inner.to_owned());
        }
        j = close + 1;
        while j < buf.len() && buf[j].c == ' ' {
            j += 1;
        }
    }
    if j >= buf.len() || buf[j].c != ':' {
        return None;
    }
    j += 1;
    while j < buf.len() && buf[j].c == ' ' {
        j += 1;
    }
    let end = if j < buf.len() {
        buf[j].off
    } else {
        buf[j - 1].off + buf[j - 1].len
    };
    *i = j;
    Some(Speaker {
        name: name.to_lowercase(),
        style,
        span: Span::new(buf[0].off, end),
    })
}

/// For `[` at `open`: index of the matching `]` and, for a Markdown link or
/// image, the index after its `(target)`.
fn bracket(buf: &[Ch], open: usize) -> Option<(usize, Option<usize>)> {
    let close = buf[open + 1..]
        .iter()
        .take(300)
        .position(|c| c.c == ']' || c.c == '[')
        .map(|p| open + 1 + p)?;
    if buf[close].c != ']' {
        return None;
    }
    if close + 1 < buf.len()
        && buf[close + 1].c == '('
        && let Some(end) = buf[close + 2..].iter().take(2000).position(|c| c.c == ')')
    {
        return Some((close, Some(close + 2 + end + 1)));
    }
    Some((close, None))
}

/// An audio tag is a short phrase of letters, e.g. `[lacht leise]`.
fn is_tag(inner: &str) -> bool {
    let inner = inner.trim();
    let count = inner.chars().count();
    (2..=40).contains(&count)
        && inner.chars().next().is_some_and(char::is_alphabetic)
        && inner
            .chars()
            .all(|c| c.is_alphabetic() || c == ' ' || c == '-')
}

/// Skips an HTML comment or tag starting at `<`. Returns the index after it.
fn skip_markup(buf: &[Ch], at: usize) -> Option<usize> {
    let starts = |text: &str| {
        text.chars()
            .enumerate()
            .all(|(k, c)| buf.get(at + k).is_some_and(|b| b.c == c))
    };
    if starts("<!--") {
        let mut j = at + 4;
        while j + 2 < buf.len() {
            if buf[j].c == '-' && buf[j + 1].c == '-' && buf[j + 2].c == '>' {
                return Some(j + 3);
            }
            j += 1;
        }
        return Some(buf.len());
    }
    let next = buf.get(at + 1)?.c;
    if !(next.is_ascii_alphabetic() || next == '/') {
        return None;
    }
    let close = buf[at + 1..]
        .iter()
        .take(300)
        .position(|c| c.c == '>' || c.c == '<')?
        + at
        + 1;
    (buf[close].c == '>').then_some(close + 1)
}

/// Tries to open emphasis at `at`. Returns the marker length (1 or 2), the
/// number of marker characters to consume and the index of the closing marker.
fn emphasis_open(buf: &[Ch], at: usize) -> Option<(usize, usize, usize)> {
    let marker = buf[at].c;
    let run = buf[at..].iter().take_while(|c| c.c == marker).count();
    if run > 3 {
        return None;
    }
    let len = run.min(2);
    let first = buf.get(at + run)?;
    if first.c.is_whitespace() {
        return None;
    }
    if marker == '_' && at > 0 && buf[at - 1].c.is_alphanumeric() {
        return None;
    }
    let mut j = at + run + 1;
    while j < buf.len() {
        if buf[j].c == marker {
            let closing = buf[j..].iter().take_while(|c| c.c == marker).count();
            let after = buf.get(j + closing);
            let boundary = marker != '_' || after.is_none_or(|c| !c.c.is_alphanumeric());
            if closing >= len && closing == run && !buf[j - 1].c.is_whitespace() && boundary {
                return Some((run, run, j));
            }
            j += closing;
        } else {
            j += 1;
        }
    }
    None
}

fn is_scene_break(trimmed: &str) -> bool {
    let mut marker = None;
    let mut count = 0;
    for c in trimmed.chars() {
        match c {
            ' ' => {}
            '-' | '*' | '_' if marker.is_none_or(|m| m == c) => {
                marker = Some(c);
                count += 1;
            }
            _ => return false,
        }
    }
    count >= 3
}

/// Parses a speech script.
///
/// # Errors
/// Returns an error when the front matter is not valid.
pub fn parse(source: &str) -> Result<Script> {
    let (yaml, body_start) = split_front_matter(source);
    let meta = match yaml {
        Some(yaml) => parse_meta(yaml)?,
        None => Meta::default(),
    };
    let mut parser = Parser {
        source,
        blocks: Vec::new(),
        warnings: Vec::new(),
        lines: Vec::new(),
    };
    let mut in_fence = false;
    let mut in_comment = false;
    let mut offset = body_start;
    for line in source[body_start..].split_inclusive('\n') {
        let line_start = offset;
        offset += line.len();
        let content = line.trim_end_matches(['\n', '\r']);
        let trimmed = content.trim();
        let lead = content.len() - content.trim_start().len();
        let start = line_start + lead;
        let end = start + trimmed.len();

        if in_comment {
            in_comment = !trimmed.contains("-->");
            continue;
        }
        if in_fence {
            in_fence = !(trimmed.starts_with("```") || trimmed.starts_with("~~~"));
            continue;
        }
        if trimmed.is_empty() {
            parser.flush();
            continue;
        }
        if trimmed.starts_with("<!--") && parser.lines.is_empty() {
            in_comment = !trimmed.contains("-->");
            continue;
        }
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            parser.flush();
            parser.warn(start, "code block is not spoken");
            in_fence = true;
            continue;
        }
        let hashes = trimmed.bytes().take_while(|b| *b == b'#').count();
        if (1..=6).contains(&hashes) && trimmed.as_bytes().get(hashes) == Some(&b' ') {
            parser.flush();
            let text = trimmed[hashes..].trim_start();
            let text_start = end - text.len();
            let text = text.trim_end_matches('#').trim_end();
            parser.heading(hashes as u8, text_start, text_start + text.len());
            continue;
        }
        if trimmed.starts_with('[')
            && trimmed.ends_with(']')
            && let Some(ms) = parse_duration(&trimmed[1..trimmed.len() - 1])
        {
            parser.flush();
            parser.blocks.push(Block::Pause {
                ms,
                span: Span::new(start, end),
            });
            continue;
        }
        if trimmed.starts_with('[')
            && trimmed.ends_with(']')
            && !trimmed[1..trimmed.len() - 1].contains(['[', ']'])
            && let Some(result) = parse_sound(&trimmed[1..trimmed.len() - 1], Span::new(start, end))
        {
            parser.flush();
            match result {
                Ok(mark) => parser.blocks.push(Block::Sound(mark)),
                Err(message) => parser.warn(start, format!("{message}; the mark is left out")),
            }
            continue;
        }
        if is_scene_break(trimmed) {
            parser.flush();
            parser.blocks.push(Block::SceneBreak {
                span: Span::new(start, end),
            });
            continue;
        }
        if trimmed.bytes().all(|b| b == b'=') {
            continue;
        }

        // Quote markers and bullets are layout, not speech.
        let mut rest = trimmed;
        while let Some(inner) = rest.strip_prefix('>') {
            rest = inner.trim_start();
        }
        let bullet = ["- ", "* ", "+ "].iter().any(|b| rest.starts_with(b));
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        let numbered = (1..=3).contains(&digits)
            && matches!(rest.as_bytes().get(digits), Some(b'.' | b')'))
            && rest.as_bytes().get(digits + 1) == Some(&b' ');
        if bullet || numbered {
            parser.flush();
        }
        if bullet {
            rest = rest[2..].trim_start();
        }
        if rest.is_empty() {
            continue;
        }
        parser.lines.push((end - rest.len(), end));
    }
    parser.flush();
    Ok(Script {
        meta,
        blocks: parser.blocks,
        warnings: parser.warnings,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paragraphs(script: &Script) -> Vec<&Paragraph> {
        script
            .blocks
            .iter()
            .filter_map(|b| match b {
                Block::Paragraph(p) => Some(p),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn plain_prose_is_a_script() {
        let script = parse("Erster Absatz,\nzweite Zeile.\n\nZweiter Absatz.\n").unwrap();
        let paras = paragraphs(&script);
        assert_eq!(paras.len(), 2);
        assert_eq!(paras[0].text, "Erster Absatz, zweite Zeile.");
        assert_eq!(paras[1].text, "Zweiter Absatz.");
        assert!(script.warnings.is_empty());
    }

    #[test]
    fn front_matter_sets_pauses_and_lexicon() {
        let source = "---\ntitle: Test\nlanguage: Deutsch\npause:\n  sentence: 250ms\n  paragraph: 0.8s\nlexicon:\n  PMS: P M S\n  PMS-Team: P M S Team\n---\nText.\n";
        let script = parse(source).unwrap();
        assert_eq!(script.meta.title.as_deref(), Some("Test"));
        assert_eq!(script.meta.language, "de");
        assert_eq!(script.meta.pauses.sentence, 250);
        assert_eq!(script.meta.pauses.paragraph, 800);
        assert_eq!(script.meta.pauses.heading, 1000);
        assert_eq!(script.meta.lexicon[0].0, "PMS-Team");
        assert_eq!(paragraphs(&script)[0].text, "Text.");
    }

    #[test]
    fn front_matter_accepts_cover_and_narrator() {
        let source = "---\ncover: bilder/umschlag.png\nnarrator: Erzählerin\n---\nText.\n";
        let script = parse(source).unwrap();
        assert_eq!(script.meta.cover.as_deref(), Some("bilder/umschlag.png"));
        assert_eq!(script.meta.narrator.as_deref(), Some("Erzählerin"));
    }

    #[test]
    fn unknown_front_matter_key_is_an_error() {
        let err = parse("---\npausen: 3\n---\nText.\n").unwrap_err();
        assert!(err.to_string().contains("pausen"), "{err}");
    }

    #[test]
    fn speaker_direction_pause_and_emphasis() {
        let source =
            "@Anna {leise, besorgt}: „Wir brauchen **einen** Plan.“ [600ms] Sie *schwieg*.\n";
        let script = parse(source).unwrap();
        let para = paragraphs(&script)[0];
        let speaker = para.speaker.as_ref().unwrap();
        assert_eq!(speaker.name, "anna");
        assert_eq!(speaker.style.as_deref(), Some("leise, besorgt"));
        assert_eq!(para.text, "„Wir brauchen einen Plan.“ Sie schwieg.");
        assert_eq!(para.emphasis.len(), 2);
        let strong = &para.emphasis[0];
        assert_eq!(strong.level, Emphasis::Strong);
        assert_eq!(&para.text[strong.start..strong.end], "einen");
        assert_eq!(&source[strong.open.start..strong.open.end], "**");
        assert_eq!(&source[strong.close.start..strong.close.end], "**");
        let moderate = &para.emphasis[1];
        assert_eq!(moderate.level, Emphasis::Moderate);
        assert_eq!(&para.text[moderate.start..moderate.end], "schwieg");
        assert_eq!(para.marks.len(), 1);
        assert_eq!(para.marks[0].kind, MarkKind::Pause(600));
        assert_eq!(
            &source[para.marks[0].span.start..para.marks[0].span.end],
            "[600ms]"
        );
        assert_eq!(
            &para.text[..para.marks[0].at],
            "„Wir brauchen einen Plan.“ "
        );
    }

    #[test]
    fn source_spans_point_at_the_words() {
        let source = "Das war **genau** das\nProblem.\n";
        let script = parse(source).unwrap();
        let para = paragraphs(&script)[0];
        assert_eq!(para.text, "Das war genau das Problem.");
        let at = para.text.find("genau").unwrap();
        let span = para.source_span(at, at + 5);
        assert_eq!(&source[span.start..span.end], "genau");
        let at = para.text.find("Problem").unwrap();
        let span = para.source_span(at, at + 7);
        assert_eq!(&source[span.start..span.end], "Problem");
    }

    #[test]
    fn headings_pauses_and_scene_breaks_are_blocks() {
        let source = "# Prolog\n\nText eins.\n\n[2s]\n\n***\n\n## Abschnitt\n\nText zwei.\n";
        let script = parse(source).unwrap();
        let kinds: Vec<&str> = script
            .blocks
            .iter()
            .map(|b| match b {
                Block::Heading { level: 1, .. } => "h1",
                Block::Heading { .. } => "h",
                Block::Paragraph(_) => "p",
                Block::Pause { .. } => "pause",
                Block::SceneBreak { .. } => "scene",
                Block::Sound(_) => "sound",
            })
            .collect();
        assert_eq!(kinds, ["h1", "p", "pause", "scene", "h", "p"]);
        assert!(matches!(script.blocks[2], Block::Pause { ms: 2000, .. }));
    }

    #[test]
    fn markdown_layout_is_not_spoken() {
        let source = "> Ein [Link](https://example.org) und `Code`.<br>\n\n- Punkt eins\n- Punkt zwei\n\n<!-- Notiz -->\n\n```\nlet x = 1;\n```\n\nBild ![Alt](a.png) weg, Fußnote[^1] weg.\n";
        let script = parse(source).unwrap();
        let texts: Vec<&str> = paragraphs(&script)
            .iter()
            .map(|p| p.text.as_str())
            .collect();
        assert_eq!(
            texts,
            [
                "Ein Link und Code.",
                "Punkt eins",
                "Punkt zwei",
                "Bild weg, Fußnote weg."
            ]
        );
        assert_eq!(script.warnings.len(), 1);
        assert!(script.warnings[0].message.contains("code block"));
    }

    #[test]
    fn literal_marks_survive() {
        let source = "5 * 3 = 15 und a_b_c, Preis \\[brutto\\] {offen, Quelle [12].\n";
        let script = parse(source).unwrap();
        let para = paragraphs(&script)[0];
        assert_eq!(
            para.text,
            "5 * 3 = 15 und a_b_c, Preis [brutto] {offen, Quelle [12]."
        );
        assert!(para.emphasis.is_empty());
        assert!(para.marks.is_empty());
    }

    #[test]
    fn tags_and_direction_reset() {
        let source = "{flüsternd} Leise. {} Normal [lacht] weiter.\n";
        let script = parse(source).unwrap();
        let para = paragraphs(&script)[0];
        assert_eq!(para.text, "Leise. Normal weiter.");
        assert_eq!(
            para.marks[0].kind,
            MarkKind::Direction("flüsternd".to_owned())
        );
        assert_eq!(para.marks[0].at, 0);
        assert_eq!(para.marks[1].kind, MarkKind::Direction(String::new()));
        assert_eq!(para.marks[2].kind, MarkKind::Tag("lacht".to_owned()));
    }

    #[test]
    fn unknown_tags_are_kept_with_a_warning() {
        let script = parse("[lacht] Gut. [laughs] Gut.\n\n[sic] So.\n").unwrap();
        assert_eq!(script.warnings.len(), 1, "{:?}", script.warnings);
        assert_eq!(script.warnings[0].line, 3);
        assert!(script.warnings[0].message.contains("[sic]"));
        assert_eq!(
            paragraphs(&script)[1].marks[0].kind,
            MarkKind::Tag("sic".to_owned())
        );
    }

    #[test]
    fn durations() {
        assert_eq!(parse_duration("600ms"), Some(600));
        assert_eq!(parse_duration("1.5s"), Some(1500));
        assert_eq!(parse_duration("1,5 s"), Some(1500));
        assert_eq!(parse_duration("Pause 2s"), Some(2000));
        assert_eq!(parse_duration("sic"), None);
        assert_eq!(parse_duration("12"), None);
        assert_eq!(parse_duration("s"), None);
    }

    #[test]
    fn sound_marks_on_their_own_line() {
        let source = "[music: calm piano, warm strings {60s, -6dB}]\n\nText hier.\n\n[sfx: door creaks ~ {take 2}]\n[music: stop]\n\nMehr Text [sfx: knock] hier.\n\n[sfx: {4s}]\n";
        let script = parse(source).unwrap();
        let marks: Vec<&SoundMark> = script
            .blocks
            .iter()
            .filter_map(|b| match b {
                Block::Sound(mark) => Some(mark),
                _ => None,
            })
            .collect();
        assert_eq!(marks.len(), 3);
        assert_eq!(marks[0].layer, SoundLayer::Music);
        assert_eq!(marks[0].description, "calm piano, warm strings");
        assert_eq!(marks[0].seconds, Some(60.0));
        assert_eq!(marks[0].gain_db, Some(-6.0));
        assert_eq!(
            &source[marks[0].span.start..marks[0].span.end],
            "[music: calm piano, warm strings {60s, -6dB}]"
        );
        assert!(marks[1].under);
        assert_eq!(marks[1].take, Some(2));
        assert!(marks[2].stop);
        // Inside a paragraph the mark is not spoken and not used, and that is said.
        let text: Vec<&str> = paragraphs(&script)
            .iter()
            .map(|p| p.text.as_str())
            .collect();
        assert_eq!(text, ["Text hier.", "Mehr Text hier."]);
        assert!(
            script
                .warnings
                .iter()
                .any(|w| w.message.contains("line of its own"))
        );
        assert!(
            script
                .warnings
                .iter()
                .any(|w| w.message.contains("needs a description"))
        );
    }

    #[test]
    fn sound_marks_are_written_back_as_read() {
        for text in [
            "[music: calm piano {60s, -6dB}]",
            "[sfx: door creaks {take 2} ~]",
            "[ambience: rain on a window {+3dB}]",
            "[music: stop]",
        ] {
            let mark = parse_sound(&text[1..text.len() - 1], Span::new(0, 0))
                .unwrap()
                .unwrap();
            assert_eq!(mark.to_text(), text);
        }
        assert!(parse_sound("music: x ~", Span::new(0, 0)).unwrap().is_err());
        assert!(parse_sound("sfx: stop", Span::new(0, 0)).unwrap().is_err());
        assert!(
            parse_sound("sfx: x {loud}", Span::new(0, 0))
                .unwrap()
                .is_err()
        );
        assert!(parse_sound("lacht", Span::new(0, 0)).is_none());
    }
}
