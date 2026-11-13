//! Targeted edits of a script: one pause, one emphasis, one direction.
//!
//! Every function takes the source and returns the new source. Only the bytes
//! that belong to the edit change, so a script stays the author's file with
//! the author's line breaks. Editors (the app, an agent) address things the
//! way the plan numbers them: segment 12, word 3.

use crate::plan::{Item, Pause, PauseKind, Plan, Segment};
use crate::script::{Block, Emphasis, MarkKind, Paragraph, Script, Span};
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
    if style.is_some_and(|s| s.contains(['{', '}', '\n'])) {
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
        return Ok(match style {
            Some(style) => splice(source, vec![(mark.span, format!("{{{style}}}"))]),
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use crate::plan::Takes;
    use crate::voice::VoiceBook;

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
}
