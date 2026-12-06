//! Targeted edits of a script: one pause, one emphasis, one direction, one sound mark.
//!
//! Every function takes the source and returns the new source. Only the bytes
//! that belong to the edit change, so a script stays the author's file with
//! the author's line breaks. Editors (the app, an agent) address things the
//! way the plan numbers them: segment 12, word 3.

use crate::plan::{Item, Pause, PauseKind, Plan, Segment};
use crate::script::{Block, Emphasis, MarkKind, Paragraph, Script, SoundMark, Span};
use crate::{Error, Result};

fn edit_error(message: impl Into<String>) -> Error {
    Error::Edit(message.into())
}

fn segment(plan: &Plan, index: usize) -> Result<&Segment> {
    plan.segments().find(|s| s.index == index).ok_or_else(|| {
        edit_error(format!(
            "there is no segment {index} (the script has {})",
            plan.segments().count()
        ))
    })
}

fn paragraph(script: &Script, span: Span) -> Result<&Paragraph> {
    script
        .blocks
        .iter()
        .filter_map(|block| match block {
            Block::Paragraph(para) | Block::Heading { para, .. } => Some(para),
            _ => None,
        })
        .find(|para| para.span.start <= span.start && span.end <= para.span.end)
        .ok_or_else(|| {
            edit_error("segment not found in the script; was the file changed in between?")
        })
}

/// Applies replacements given as (range, new text). Ranges must not overlap.
fn splice(source: &str, mut edits: Vec<(Span, String)>) -> String {
    edits.sort_by_key(|(span, _)| std::cmp::Reverse(span.start));
    let mut out = source.to_owned();
    for (span, text) in edits {
        out.replace_range(span.start..span.end, &text);
    }
    out
}

fn pause_mark(ms: u32) -> String {
    if ms >= 1000 && ms.is_multiple_of(100) {
        let seconds = f64::from(ms) / 1000.0;
        format!("[{seconds}s]")
    } else {
        format!("[{ms}ms]")
    }
}

/// The pause that follows a segment in its chapter.
fn pause_after(plan: &Plan, index: usize) -> Result<&Pause> {
    for chapter in &plan.chapters {
        let mut items = chapter.items.iter();
        while let Some(item) = items.next() {
            if matches!(item, Item::Segment(s) if s.index == index) {
                return match items.next() {
                    Some(Item::Pause(pause)) => Ok(pause),
                    _ => Err(edit_error("no pause follows this segment")),
                };
            }
        }
    }
    Err(edit_error(format!("there is no segment {index}")))
}

/// Sets the pause after a segment, or with `None` puts the default back.
///
/// # Errors
/// Returns an error when the segment does not exist or the pause is the fixed
/// end of a chapter.
pub fn set_pause(
    source: &str,
    plan: &Plan,
    after_segment: usize,
    ms: Option<u32>,
) -> Result<String> {
    let pause = pause_after(plan, after_segment)?;
    if pause.kind == PauseKind::End {
        return Err(edit_error(
            "the silence at the end of a chapter is set with `pause: {end: …}` in the front matter",
        ));
    }
    match (pause.mark, ms) {
        (Some(mark), Some(ms)) => Ok(splice(source, vec![(mark, pause_mark(ms))])),
        (Some(mark), None) => {
            // Take the blank before the mark along, so no double blank stays behind.
            let start = if source[..mark.start].ends_with(' ') {
                mark.start - 1
            } else {
                mark.start
            };
            Ok(splice(
                source,
                vec![(Span::new(start, mark.end), String::new())],
            ))
        }
        (None, Some(ms)) => {
            let anchor = pause
                .anchor
                .ok_or_else(|| edit_error("this pause has no place in the script"))?;
            // Stay outside emphasis markers that close right after the sentence.
            let skip = source[anchor..]
                .bytes()
                .take_while(|b| matches!(b, b'*' | b'_'))
                .count();
            let at = anchor + skip;
            Ok(splice(
                source,
                vec![(Span::new(at, at), format!(" {}", pause_mark(ms)))],
            ))
        }
        (None, None) => Ok(source.to_owned()),
    }
}

/// Sets the emphasis of one word of a segment (`word` counts from 1). A word
/// inside an emphasised stretch changes the whole stretch.
///
/// # Errors
/// Returns an error when the word does not exist or has no letters.
pub fn set_emphasis(
    source: &str,
    script: &Script,
    plan: &Plan,
    segment_index: usize,
    word: usize,
    level: Emphasis,
) -> Result<String> {
    let segment = segment(plan, segment_index)?;
    let token = word
        .checked_sub(1)
        .and_then(|i| segment.tokens.get(i))
        .ok_or_else(|| {
            edit_error(format!(
                "segment {segment_index} has {} words",
                segment.tokens.len()
            ))
        })?;
    let span = token
        .word
        .ok_or_else(|| edit_error(format!("\"{}\" has no letters to stress", token.text)))?;
    let para = paragraph(script, segment.span)?;
    let marker = match level {
        Emphasis::None => "",
        Emphasis::Moderate => "*",
        Emphasis::Strong => "**",
    };
    let run = para
        .emphasis
        .iter()
        .find(|run| run.open.end <= span.start && span.end <= run.close.start);
    Ok(match run {
        Some(run) => splice(
            source,
            vec![
                (run.open, marker.to_owned()),
                (run.close, marker.to_owned()),
            ],
        ),
        None if level == Emphasis::None => source.to_owned(),
        None => splice(
            source,
            vec![
                (Span::new(span.start, span.start), marker.to_owned()),
                (Span::new(span.end, span.end), marker.to_owned()),
            ],
        ),
    })
}

/// Sets the direction that starts at a segment, or with `None` ends the
/// direction that was in effect. A direction lasts to the end of its paragraph.
///
/// # Errors
/// Returns an error when the segment does not exist or the text holds a brace.
pub fn set_style(
    source: &str,
    script: &Script,
    plan: &Plan,
    segment_index: usize,
    style: Option<&str>,
) -> Result<String> {
    let segment = segment(plan, segment_index)?;
    let para = paragraph(script, segment.span)?;
    let style = style.map(str::trim).filter(|s| !s.is_empty());
    if style.is_some_and(|s| s.contains(['{', '}', '\n', '\r'])) {
        return Err(edit_error(
            "a direction cannot contain braces or line breaks",
        ));
    }
    let at_start = para.source_span(0, 1).start == segment.span.start;
    // A direction mark that stands directly before this segment.
    let own = para.marks.iter().find(|mark| {
        matches!(mark.kind, MarkKind::Direction(_))
            && mark.span.end <= segment.span.start
            && source[mark.span.end..segment.span.start]
                .chars()
                .all(|c| c == ' ' || c == '*' || c == '_')
    });
    if let Some(mark) = own {
        let inherited = para
            .marks
            .iter()
            .filter(|m| m.span.end <= mark.span.start)
            .filter_map(|m| match &m.kind {
                MarkKind::Direction(text) => Some(!text.is_empty()),
                _ => None,
            })
            .next_back()
            .unwrap_or_else(|| para.speaker.as_ref().is_some_and(|s| s.style.is_some()));
        return Ok(match style {
            Some(style) => splice(source, vec![(mark.span, format!("{{{style}}}"))]),
            None if inherited => splice(source, vec![(mark.span, "{}".to_owned())]),
            None => {
                let end = if source[mark.span.end..].starts_with(' ') {
                    mark.span.end + 1
                } else {
                    mark.span.end
                };
                splice(
                    source,
                    vec![(Span::new(mark.span.start, end), String::new())],
                )
            }
        });
    }
    if let (Some(speaker), true) = (&para.speaker, at_start) {
        let name = source[speaker.span.start + 1..]
            .chars()
            .take_while(|c| c.is_alphanumeric() || *c == '_' || *c == '-')
            .collect::<String>();
        let prefix = match style {
            Some(style) => format!("@{name} {{{style}}}: "),
            None => format!("@{name}: "),
        };
        return Ok(splice(source, vec![(speaker.span, prefix)]));
    }
    // Insert before emphasis markers that open the sentence.
    let back = source[..segment.span.start]
        .bytes()
        .rev()
        .take_while(|b| matches!(b, b'*' | b'_'))
        .count();
    let at = segment.span.start - back;
    let mark = match style {
        Some(style) => format!("{{{style}}} "),
        None if segment.style.is_some() => "{} ".to_owned(),
        None => return Ok(source.to_owned()),
    };
    Ok(splice(source, vec![(Span::new(at, at), mark)]))
}

/// Replaces the text of a segment.
///
/// # Errors
/// Returns an error when the segment does not exist or the text is empty.
pub fn set_text(source: &str, plan: &Plan, segment_index: usize, text: &str) -> Result<String> {
    let segment = segment(plan, segment_index)?;
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.is_empty() {
        return Err(edit_error(
            "the new text is empty; delete the sentence in the script instead",
        ));
    }
    Ok(splice(source, vec![(segment.span, text)]))
}

/// Sets who speaks the paragraph a segment belongs to. `None` hands it back
/// to the default voice.
///
/// # Errors
/// Returns an error when the segment does not exist or the name is not valid.
pub fn set_speaker(
    source: &str,
    script: &Script,
    plan: &Plan,
    segment_index: usize,
    speaker: Option<&str>,
) -> Result<String> {
    let segment = segment(plan, segment_index)?;
    let para = paragraph(script, segment.span)?;
    if let Some(name) = speaker
        && (name.is_empty()
            || !name
                .chars()
                .all(|c| c.is_alphanumeric() || c == '_' || c == '-'))
    {
        return Err(edit_error("speaker names use letters, digits, - and _"));
    }
    let style = para.speaker.as_ref().and_then(|s| s.style.clone());
    let prefix = match (speaker, style) {
        (Some(name), Some(style)) => format!("@{name} {{{style}}}: "),
        (Some(name), None) => format!("@{name}: "),
        (None, Some(style)) => format!("{{{style}}} "),
        (None, None) => String::new(),
    };
    let span = para
        .speaker
        .as_ref()
        .map_or(Span::new(para.span.start, para.span.start), |s| s.span);
    Ok(splice(source, vec![(span, prefix)]))
}

/// Keys of the head that [`set_head`] may write: plain one-line values.
pub const HEAD_KEYS: [&str; 2] = ["cover", "narrator"];

/// Sets a one-line key of the head (`cover:`, `narrator:`), or with `None` removes it. The rest
/// of the head stays as written; a script without a head gets one.
///
/// # Errors
/// Returns an error for a key other than [`HEAD_KEYS`] or a value with a line break.
pub fn set_head(source: &str, key: &str, value: Option<&str>) -> Result<String> {
    if !HEAD_KEYS.contains(&key) {
        return Err(edit_error(format!(
            "only {} can be set this way",
            HEAD_KEYS.join(" and ")
        )));
    }
    let value = value.map(str::trim).filter(|v| !v.is_empty());
    if value.is_some_and(|v| v.contains(['\n', '\r'])) {
        return Err(edit_error(format!("{key} is one line")));
    }
    let line = value.map(|v| format!("{key}: {}\n", yaml_scalar(v)));
    let (yaml, _) = crate::script::split_front_matter(source);
    let Some(yaml) = yaml else {
        return Ok(match line {
            Some(line) => format!("---\n{line}---\n\n{source}"),
            None => source.to_owned(),
        });
    };
    let base = yaml.as_ptr() as usize - source.as_ptr() as usize;
    let mut offset = base;
    for existing in yaml.split_inclusive('\n') {
        let start = offset;
        offset += existing.len();
        let is_key = existing
            .strip_prefix(key)
            .is_some_and(|rest| rest.starts_with(':'));
        if is_key {
            return Ok(splice(
                source,
                vec![(Span::new(start, offset), line.unwrap_or_default())],
            ));
        }
    }
    let end = base + yaml.len();
    Ok(splice(
        source,
        vec![(Span::new(end, end), line.unwrap_or_default())],
    ))
}

/// A value as YAML reads it back unchanged: plain when that is safe, else double-quoted.
fn yaml_scalar(value: &str) -> String {
    let plain = !value.contains(": ")
        && !value.contains(" #")
        && !value.ends_with(':')
        && !value.starts_with(|c: char| "-?:,[]{}#&*!|>'\"%@`".contains(c))
        && !matches!(
            value.to_ascii_lowercase().as_str(),
            "true" | "false" | "yes" | "no" | "on" | "off" | "null" | "~"
        )
        && value.parse::<f64>().is_err();
    if plain {
        value.to_owned()
    } else {
        format!("\"{}\"", value.replace('\\', "\\\\").replace('"', "\\\""))
    }
}

/// Names a voice for a speaker in the head of the script (`voices:`), or with
/// `None` removes the entry so the name refers to the library voice of that
/// name again. The rest of the head stays as written.
///
/// # Errors
/// Returns an error when a name is not valid or the speaker has a voice
/// defined inline in the head, which is edited by hand.
pub fn set_cast(source: &str, speaker: &str, voice: Option<&str>) -> Result<String> {
    let valid = |name: &str| {
        !name.is_empty()
            && name
                .chars()
                .all(|c| c.is_alphanumeric() || c == '_' || c == '-')
    };
    if !valid(speaker) || voice.is_some_and(|v| !valid(v)) {
        return Err(edit_error(
            "speaker and voice names use letters, digits, - and _",
        ));
    }
    let entry = voice.map(|voice| format!("  {speaker}: {voice}\n"));
    let (yaml, _) = crate::script::split_front_matter(source);
    let Some(yaml) = yaml else {
        return Ok(match entry {
            Some(entry) => format!("---\nvoices:\n{entry}---\n\n{source}"),
            None => source.to_owned(),
        });
    };
    let base = yaml.as_ptr() as usize - source.as_ptr() as usize;
    let mut lines = Vec::new();
    let mut offset = base;
    for line in yaml.split_inclusive('\n') {
        lines.push((offset, line));
        offset += line.len();
    }
    let at = |i: usize| lines.get(i).map_or(base + yaml.len(), |l| l.0);
    let Some(head) = lines
        .iter()
        .position(|(_, l)| l.trim_end() == "voices:" || l.trim_end() == "voices: {}")
    else {
        if lines.iter().any(|(_, l)| l.starts_with("voices:")) {
            return Err(edit_error(
                "the voices of this script are written inline; edit them by hand",
            ));
        }
        let end = base + yaml.len();
        let block = entry
            .map(|entry| format!("voices:\n{entry}"))
            .unwrap_or_default();
        return Ok(splice(source, vec![(Span::new(end, end), block)]));
    };
    let mut edits = Vec::new();
    if lines[head].1.trim_end() == "voices: {}" {
        edits.push((
            Span::new(lines[head].0, at(head + 1)),
            "voices:\n".to_owned(),
        ));
    }
    let block_end = (head + 1..lines.len())
        .find(|&i| !lines[i].1.starts_with([' ', '\t']) && !lines[i].1.trim().is_empty())
        .unwrap_or(lines.len());
    let found = (head + 1..block_end).find(|&i| {
        lines[i]
            .1
            .trim_start()
            .split_once(':')
            .is_some_and(|(name, _)| name.trim().eq_ignore_ascii_case(speaker))
    });
    match found {
        Some(i) => {
            let value = lines[i].1.split_once(':').map_or("", |(_, v)| v.trim());
            if value.is_empty() {
                return Err(edit_error(format!(
                    "the voice of {speaker} is defined in the head; edit it by hand"
                )));
            }
            edits.push((Span::new(lines[i].0, at(i + 1)), entry.unwrap_or_default()));
        }
        None => {
            if let Some(entry) = entry {
                edits.push((Span::new(at(block_end), at(block_end)), entry));
            }
        }
    }
    Ok(splice(source, edits))
}

/// The sound mark with this number, as the plan counts them.
fn sound_mark(script: &Script, plan: &Plan, index: usize) -> Result<SoundMark> {
    let cue = plan.cues().find(|c| c.index == index).ok_or_else(|| {
        edit_error(format!(
            "there is no sound mark {index} (the script has {})",
            plan.cues().count()
        ))
    })?;
    script
        .blocks
        .iter()
        .find_map(|block| match block {
            Block::Sound(mark) if mark.span == cue.span => Some(mark.clone()),
            _ => None,
        })
        .ok_or_else(|| {
            edit_error("sound mark not found in the script; was the file changed in between?")
        })
}

/// What to change in a sound mark. `None` leaves a field as it is; for `seconds`, `gain_db`
/// and `take`, `Some(None)` goes back to the default.
#[derive(Clone, Debug, Default)]
pub struct SoundChange {
    pub description: Option<String>,
    pub seconds: Option<Option<f32>>,
    pub gain_db: Option<Option<f32>>,
    pub take: Option<Option<u32>>,
    pub under: Option<bool>,
    pub remove: bool,
}

/// Changes one sound mark, or removes it with its line.
///
/// # Errors
/// Returns an error when the mark does not exist or the result is not a valid mark.
pub fn set_sound(
    source: &str,
    script: &Script,
    plan: &Plan,
    index: usize,
    change: &SoundChange,
) -> Result<String> {
    let mut mark = sound_mark(script, plan, index)?;
    if change.remove {
        let line_start = source[..mark.span.start].rfind('\n').map_or(0, |i| i + 1);
        let mut end = mark.span.end;
        // The line and the blank line after it.
        for _ in 0..2 {
            if source[end..].starts_with("\r\n") {
                end += 2;
            } else if source[end..].starts_with('\n') {
                end += 1;
            }
        }
        return Ok(splice(
            source,
            vec![(Span::new(line_start, end), String::new())],
        ));
    }
    if let Some(description) = &change.description {
        let description = description.trim();
        if description.is_empty() || description.contains(['[', ']', '{', '}', '\n', '\r']) {
            return Err(edit_error(
                "a description cannot be empty or hold brackets, braces or line breaks",
            ));
        }
        mark.stop = description.eq_ignore_ascii_case("stop");
        mark.description = if mark.stop {
            String::new()
        } else {
            description.to_owned()
        };
    }
    if let Some(seconds) = change.seconds {
        mark.seconds = seconds;
    }
    if let Some(gain) = change.gain_db {
        mark.gain_db = gain;
    }
    if let Some(take) = change.take {
        mark.take = take;
    }
    if let Some(under) = change.under {
        mark.under = under;
    }
    let text = mark.to_text();
    // The new text must read back as the same kind of mark.
    match crate::script::parse_sound(&text[1..text.len() - 1], mark.span) {
        Some(Ok(_)) => Ok(splice(source, vec![(mark.span, text)])),
        Some(Err(message)) => Err(edit_error(message)),
        None => Err(edit_error("not a sound mark")),
    }
}

/// Puts a new sound mark on a line of its own before the paragraph of a segment, or at the
/// end of the script when `before_segment` is `None`.
///
/// # Errors
/// Returns an error when the segment does not exist or the mark is not valid.
pub fn add_sound(
    source: &str,
    script: &Script,
    plan: &Plan,
    before_segment: Option<usize>,
    mark: &SoundMark,
) -> Result<String> {
    let text = mark.to_text();
    match crate::script::parse_sound(&text[1..text.len() - 1], mark.span) {
        Some(Ok(_)) => {}
        Some(Err(message)) => return Err(edit_error(message)),
        None => return Err(edit_error("not a sound mark")),
    }
    let Some(index) = before_segment else {
        let mut out = source.trim_end().to_owned();
        out.push_str(&format!("\n\n{text}\n"));
        return Ok(out);
    };
    let segment = segment(plan, index)?;
    let para = paragraph(script, segment.span)?;
    let at = source[..para.span.start].rfind('\n').map_or(0, |i| i + 1);
    // A heading's `#` stands before its text span; the mark goes before the line.
    Ok(splice(
        source,
        vec![(Span::new(at, at), format!("{text}\n\n"))],
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use crate::plan::Takes;
    use crate::script::SoundLayer;
    use crate::voice::VoiceBook;

    #[test]
    fn head_keys_are_set_replaced_and_removed_without_touching_the_rest() {
        let source = "---\ntitle: Der Bootsmann\nvoices:\n  anna: mira\n---\nText.\n";
        let with = set_head(source, "cover", Some("bilder/umschlag.png")).unwrap();
        assert_eq!(
            with,
            "---\ntitle: Der Bootsmann\nvoices:\n  anna: mira\ncover: bilder/umschlag.png\n---\nText.\n"
        );
        let narrated = set_head(&with, "narrator", Some("Anna: die Erzählerin")).unwrap();
        let meta = crate::script::parse(&narrated).unwrap().meta;
        assert_eq!(meta.cover.as_deref(), Some("bilder/umschlag.png"));
        assert_eq!(meta.narrator.as_deref(), Some("Anna: die Erzählerin"));
        let replaced = set_head(&narrated, "cover", Some("neu.jpg")).unwrap();
        assert!(replaced.contains("cover: neu.jpg\n") && !replaced.contains("umschlag"));
        let removed = set_head(
            &set_head(&replaced, "cover", None).unwrap(),
            "narrator",
            Some(" "),
        )
        .unwrap();
        assert_eq!(removed, source);
        assert!(set_head(source, "title", Some("x")).is_err());
    }

    #[test]
    fn a_script_without_a_head_gets_one_for_a_cover() {
        let with = set_head("Text.\n", "cover", Some("umschlag.png")).unwrap();
        assert_eq!(with, "---\ncover: umschlag.png\n---\n\nText.\n");
        assert_eq!(set_head("Text.\n", "cover", None).unwrap(), "Text.\n");
    }

    fn load(source: &str) -> (Script, Plan) {
        let tmp = tempfile::tempdir().unwrap();
        let voices = tmp.path().join("voices");
        for name in ["yan", "anna"] {
            std::fs::create_dir_all(voices.join(name)).unwrap();
            std::fs::write(voices.join(name).join("referenz.wav"), name).unwrap();
            std::fs::write(
                voices.join(name).join("voice.toml"),
                "ref = \"referenz.wav\"\n",
            )
            .unwrap();
        }
        let script = crate::script::parse(source).unwrap();
        let config = Config::default();
        let takes = Takes::new();
        let plan = {
            let mut book = VoiceBook::new(&script.meta.voices, tmp.path(), &voices, &config);
            crate::plan::build(&script, &mut book, Some("yan"), &takes).unwrap()
        };
        (script, plan)
    }

    const SOURCE: &str = "# Prolog\n\nErster Satz. Zweiter **Satz**. [900ms] Dritter Satz.\n\n@anna {leise}: „Wirklich?“ Sie ging.\n";

    #[test]
    fn pauses_are_set_changed_and_reset_in_place() {
        let (_, plan) = load(SOURCE);
        // After segment 2 ("Erster Satz."): default pause, so a mark is inserted.
        let edited = set_pause(SOURCE, &plan, 2, Some(450)).unwrap();
        assert_eq!(
            edited,
            SOURCE.replace("Erster Satz. ", "Erster Satz. [450ms] ")
        );
        // After segment 3 the mark exists and is replaced; the mark stays outside the emphasis.
        let edited = set_pause(SOURCE, &plan, 3, Some(1500)).unwrap();
        assert_eq!(edited, SOURCE.replace("[900ms]", "[1.5s]"));
        let edited = set_pause(SOURCE, &plan, 3, None).unwrap();
        assert_eq!(edited, SOURCE.replace(" [900ms]", ""));
        // After the heading and at a paragraph end.
        let edited = set_pause(SOURCE, &plan, 1, Some(2000)).unwrap();
        assert!(edited.starts_with("# Prolog [2s]\n"));
        let edited = set_pause(SOURCE, &plan, 4, Some(800)).unwrap();
        assert!(edited.contains("Dritter Satz. [800ms]\n\n@anna"));
        let (_, replanned) = load(&edited);
        assert_eq!(pause_after(&replanned, 4).unwrap().ms, 800);
        assert_eq!(replanned.segments().count(), plan.segments().count());
        assert!(
            set_pause(SOURCE, &plan, 6, Some(100))
                .unwrap_err()
                .to_string()
                .contains("front matter")
        );
        assert!(set_pause(SOURCE, &plan, 99, Some(100)).is_err());
    }

    #[test]
    fn a_new_pause_goes_behind_closing_emphasis() {
        let source = "Das war **genug.** Dann Ruhe.\n";
        let (_, plan) = load(source);
        assert_eq!(
            set_pause(source, &plan, 1, Some(300)).unwrap(),
            "Das war **genug.** [300ms] Dann Ruhe.\n"
        );
    }

    #[test]
    fn emphasis_is_added_changed_and_removed() {
        let (script, plan) = load(SOURCE);
        let edited = set_emphasis(SOURCE, &script, &plan, 2, 1, Emphasis::Strong).unwrap();
        assert!(edited.contains("**Erster** Satz. Zweiter"));
        let edited = set_emphasis(SOURCE, &script, &plan, 3, 2, Emphasis::Moderate).unwrap();
        assert!(edited.contains("Zweiter *Satz*. [900ms]"));
        let edited = set_emphasis(SOURCE, &script, &plan, 3, 2, Emphasis::None).unwrap();
        assert!(edited.contains("Zweiter Satz. [900ms]"));
        assert_eq!(
            set_emphasis(SOURCE, &script, &plan, 3, 1, Emphasis::None).unwrap(),
            SOURCE
        );
        assert!(set_emphasis(SOURCE, &script, &plan, 3, 9, Emphasis::Strong).is_err());
    }

    #[test]
    fn directions_follow_the_three_places_they_can_stand() {
        let (script, plan) = load(SOURCE);
        // Mid paragraph: a mark before the sentence.
        let edited = set_style(SOURCE, &script, &plan, 3, Some("zögernd")).unwrap();
        assert!(edited.contains("Erster Satz. {zögernd} Zweiter **Satz**."));
        let (script2, plan2) = load(&edited);
        assert_eq!(
            plan2.segments().nth(2).unwrap().style.as_deref(),
            Some("zögernd")
        );
        // Changing and removing that mark.
        let changed = set_style(&edited, &script2, &plan2, 3, Some("fest")).unwrap();
        assert!(changed.contains("{fest} Zweiter"));
        assert_eq!(
            set_style(&edited, &script2, &plan2, 3, None).unwrap(),
            SOURCE
        );
        // Ending an inherited direction needs a reset mark.
        let reset = set_style(&edited, &script2, &plan2, 4, None).unwrap();
        assert!(reset.contains("[900ms] {} Dritter Satz."));
        // At the speaker prefix.
        let edited = set_style(SOURCE, &script, &plan, 5, Some("laut")).unwrap();
        assert!(edited.contains("@anna {laut}: „Wirklich?“"));
        let edited = set_style(SOURCE, &script, &plan, 5, None).unwrap();
        assert!(edited.contains("\n@anna: „Wirklich?“"));
        // Clearing a direction that overrides an earlier one in the same paragraph must reset it
        // with `{}` instead of silently falling back to the earlier direction.
        let nested = "{leise} Erster Satz. {laut} Zweiter Satz.\n";
        let (ns, np) = load(nested);
        let cleared = set_style(nested, &ns, &np, 2, None).unwrap();
        assert_eq!(cleared, "{leise} Erster Satz. {} Zweiter Satz.\n");
        let (cs, cp) = load(&cleared);
        assert_eq!(cp.segments().nth(1).unwrap().style, None);
        // Clearing an already-reset segment is idempotent and must not remove `{}`.
        let cleared_again = set_style(&cleared, &cs, &cp, 2, None).unwrap();
        assert_eq!(cleared_again, cleared);
    }

    #[test]
    fn text_and_speaker() {
        let (script, plan) = load(SOURCE);
        let edited = set_text(SOURCE, &plan, 3, "  Ein ganz\nneuer Satz. ").unwrap();
        assert!(edited.contains("Erster Satz. Ein ganz neuer Satz. [900ms] Dritter"));
        let edited = set_speaker(SOURCE, &script, &plan, 2, Some("anna")).unwrap();
        assert!(edited.contains("\n@anna: Erster Satz."));
        let edited = set_speaker(SOURCE, &script, &plan, 5, None).unwrap();
        assert!(edited.contains("\n{leise} „Wirklich?“"));
        assert!(set_speaker(SOURCE, &script, &plan, 2, Some("a b")).is_err());
    }

    #[test]
    fn a_speaker_gets_a_voice_in_the_head_and_loses_it_again() {
        let source = "---\ntitle: Buch\nvoices:\n  anna: mira\nvoice: yan\n---\n\n@ben: Hallo.\n";
        let added = set_cast(source, "ben", Some("yan")).unwrap();
        assert_eq!(
            added,
            "---\ntitle: Buch\nvoices:\n  anna: mira\n  ben: yan\nvoice: yan\n---\n\n@ben: Hallo.\n"
        );
        let changed = set_cast(&added, "Anna", Some("yan")).unwrap();
        assert!(changed.contains("  Anna: yan\n") && !changed.contains("mira"));
        let removed = set_cast(&changed, "ben", None).unwrap();
        assert!(!removed.contains("ben: yan"));
        assert!(crate::script::parse(&removed).is_ok());
        // No voices yet, and no head at all.
        assert_eq!(
            set_cast("---\ntitle: B\n---\n\nText.\n", "anna", Some("mira")).unwrap(),
            "---\ntitle: B\nvoices:\n  anna: mira\n---\n\nText.\n"
        );
        assert_eq!(
            set_cast("Text.\n", "anna", Some("mira")).unwrap(),
            "---\nvoices:\n  anna: mira\n---\n\nText.\n"
        );
        assert!(set_cast(source, "an na", Some("yan")).is_err());
        let inline = "---\nvoices:\n  anna:\n    ref: a.wav\n---\n\nText.\n";
        assert!(set_cast(inline, "anna", Some("yan")).is_err());
    }

    #[test]
    fn sound_marks_are_changed_added_and_removed_in_place() {
        let source = "# Prolog\n\n[music: calm piano]\n\nErster Satz.\n\nZweiter Satz.\n";
        let (script, plan) = load(source);
        let change = SoundChange {
            seconds: Some(Some(60.0)),
            gain_db: Some(Some(-6.0)),
            ..SoundChange::default()
        };
        let edited = set_sound(source, &script, &plan, 1, &change).unwrap();
        assert_eq!(
            edited,
            source.replace("[music: calm piano]", "[music: calm piano {60s, -6dB}]")
        );
        let (script2, plan2) = load(&edited);
        let back = SoundChange {
            gain_db: Some(None),
            description: Some("soft strings".to_owned()),
            ..SoundChange::default()
        };
        assert_eq!(
            set_sound(&edited, &script2, &plan2, 1, &back).unwrap(),
            source.replace("[music: calm piano]", "[music: soft strings {60s}]")
        );
        // A sound effect before the paragraph of segment 3 ("Zweiter Satz.").
        let door = SoundMark {
            layer: SoundLayer::Sfx,
            description: "door creaks".to_owned(),
            stop: false,
            under: false,
            seconds: None,
            gain_db: None,
            take: Some(2),
            span: Span::new(0, 0),
        };
        let added = add_sound(source, &script, &plan, Some(3), &door).unwrap();
        assert_eq!(
            added,
            source.replace("Zweiter", "[sfx: door creaks {take 2}]\n\nZweiter")
        );
        // Removing takes the line and the blank line after it.
        let removed = set_sound(
            source,
            &script,
            &plan,
            1,
            &SoundChange {
                remove: true,
                ..SoundChange::default()
            },
        )
        .unwrap();
        assert_eq!(removed, "# Prolog\n\nErster Satz.\n\nZweiter Satz.\n");
        assert!(set_sound(source, &script, &plan, 9, &SoundChange::default()).is_err());
        let bad = SoundChange {
            under: Some(true),
            ..SoundChange::default()
        };
        assert!(set_sound(source, &script, &plan, 1, &bad).is_err());
    }
}
