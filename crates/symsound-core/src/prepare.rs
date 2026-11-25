//! Lets a language model make a script easier to speak, under supervision.
//!
//! Two jobs, both optional and both checked by code rather than trusted:
//!
//! * **Expand** writes out what a voice stumbles over: numbers, dates,
//!   abbreviations, symbols. Every other word must come back unchanged.
//! * **Direct** adds directions, emphasis and pauses. Not one word may change.
//! * **Cast** adds `@name:` to pure dialogue. Not one word may change.
//!
//! A paragraph that fails its check is kept as it was and reported. The model
//! is local (Ollama) unless the configuration names another provider.

use crate::config::LlmConfig;
use crate::script::{self, Block};
use crate::verify;
use crate::{Error, Result};

pub trait Chat {
    /// One exchange with the model: instructions and text in, text out.
    ///
    /// # Errors
    /// Returns an error when the model cannot be reached.
    fn chat(&mut self, system: &str, user: &str) -> Result<String>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Expand,
    Direct,
    Cast,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Rejected {
    pub line: usize,
    pub reason: String,
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct Outcome {
    pub text: String,
    pub paragraphs: usize,
    pub changed: usize,
    pub rejected: Vec<Rejected>,
    /// Canonical speaker names found in the prepared text (cast only).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub names: Vec<String>,
    /// Lines of paragraphs that have no speaker mark in the result (cast only).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unattributed: Vec<usize>,
}

/// Chat through the shared Symaira provider registry.
pub struct LlmChat {
    client: symaira_core_llm::Client,
    model: String,
}

impl LlmChat {
    /// # Errors
    /// Returns an error when the provider is unknown or its key cannot be resolved.
    pub fn new(config: &LlmConfig, provider: Option<&str>, model: Option<&str>) -> Result<Self> {
        let provider = provider.or(config.provider.as_deref()).unwrap_or("ollama");
        let descriptor = symaira_core_llm::lookup(provider).ok_or_else(|| {
            let known: Vec<&str> = symaira_core_llm::providers()
                .iter()
                .map(|p| p.id.as_str())
                .collect();
            Error::Config(format!(
                "unknown LLM provider '{provider}'. Known: {}",
                known.join(", ")
            ))
        })?;
        let model = model
            .or(config.model.as_deref())
            .map(str::to_owned)
            .ok_or_else(|| {
                Error::Config(format!(
                    "no model set for {provider}. Pass --model or set [llm] model."
                ))
            })?;
        let mut builder = symaira_core_llm::ClientBuilder::new(
            descriptor.clone(),
            config.api_key.clone().unwrap_or_default(),
        )
        .timeout(std::time::Duration::from_secs(600));
        if let Some(base_url) = &config.base_url {
            builder = builder.base_url(base_url.clone());
        }
        let client = builder
            .build()
            .map_err(|e| Error::Config(format!("LLM provider {provider}: {e}")))?;
        Ok(Self { client, model })
    }
}

impl Chat for LlmChat {
    fn chat(&mut self, system: &str, user: &str) -> Result<String> {
        let options = symaira_core_llm::ChatOptions {
            temperature: Some(0.2),
            max_tokens: 4096,
            system: system.to_owned(),
            ..symaira_core_llm::ChatOptions::default()
        };
        let messages = [symaira_core_llm::Message {
            role: "user".to_owned(),
            content: user.to_owned(),
        }];
        self.client
            .chat(&self.model, &messages, Some(&options))
            .map(|choice| choice.content)
            .map_err(|e| Error::Other(format!("language model: {e}")))
    }
}

fn instructions(mode: Mode, language: &str) -> &'static str {
    match (mode, language) {
        (Mode::Expand, "en") => {
            "You prepare text for a speech synthesiser. Rewrite each paragraph so it can be read aloud, without changing its wording:\n\
             - Write numbers, dates, times, currencies, measures and ordinals as words.\n\
             - Write abbreviations in full (e.g. becomes for example).\n\
             - Write symbols as words (% becomes percent, & becomes and).\n\
             - Change nothing else: do not add, drop, reorder or correct words. Marks such as @name:, {…}, [600ms] and **…** stay exactly as they are.\n\
             Return only the paragraphs, in the same order, separated by one empty line, without comments."
        }
        (Mode::Expand, _) => {
            "Du bereitest Text für eine Sprachausgabe vor. Schreibe jeden Absatz so um, dass er sich vorlesen lässt, ohne den Wortlaut zu ändern:\n\
             - Zahlen, Datumsangaben, Uhrzeiten, Währungen, Maße und Ordnungszahlen als Wörter ausschreiben, grammatisch passend (am 3. Oktober wird zu am dritten Oktober).\n\
             - Abkürzungen ausschreiben (z. B. wird zu zum Beispiel, bzw. wird zu beziehungsweise).\n\
             - Sonderzeichen ausschreiben (% wird zu Prozent, & wird zu und, § wird zu Paragraf).\n\
             - Sonst nichts ändern: keine Wörter ergänzen, streichen, umstellen oder korrigieren. Markierungen wie @name:, {…}, [600ms] und **…** bleiben exakt erhalten.\n\
             Gib nur die Absätze zurück, in derselben Reihenfolge, getrennt durch eine Leerzeile, ohne Kommentar."
        }
        (Mode::Direct, "en") => {
            "You direct the reading of an audiobook. Add marks to the text without changing a single word or punctuation mark:\n\
             - {direction} before a sentence when mood, pace or volume clearly follow from the text, e.g. {whispering} or {angry, faster}. At most one per paragraph. {} ends a direction.\n\
             - **word** for a word that clearly needs stress. Rarely.\n\
             - [800ms] after a sentence for a deliberate pause. Rarely.\n\
             Most paragraphs need no mark at all. Return only the paragraphs, in the same order, separated by one empty line, without comments."
        }
        (Mode::Direct, _) => {
            "Du führst Sprechregie für ein Hörbuch. Ergänze Markierungen im Text, ohne ein einziges Wort oder Satzzeichen zu ändern:\n\
             - {Anweisung} vor einem Satz, wenn Stimmung, Tempo oder Lautstärke klar aus dem Text hervorgehen, etwa {flüsternd} oder {aufgebracht, schneller}. Höchstens eine pro Absatz. {} beendet eine Anweisung.\n\
             - **Wort** für ein Wort, das deutlich betont werden muss. Selten.\n\
             - [800ms] nach einem Satz für eine bewusste Pause. Selten.\n\
             Die meisten Absätze brauchen gar keine Markierung. Gib nur die Absätze zurück, in derselben Reihenfolge, getrennt durch eine Leerzeile, ohne Kommentar."
        }
        (Mode::Cast, "en") => {
            "You attribute dialogue in an audiobook script. Add `@name:` at the start of a paragraph only when the whole paragraph is speech by one person:\n\
             - Use a short name of the speaker, letters, digits, - and _ only.\n\
             - Do not mark a paragraph that also contains narration or an attribution such as `she said`; leave it exactly as it is.\n\
             - Leave paragraphs that already have a speaker mark as they are.\n\
             - Change no other word, punctuation or mark. Do not add directions, emphasis or pauses.\n\
             Return only the paragraphs, in the same order, separated by one empty line, without comments."
        }
        (Mode::Cast, _) => {
            "Du ordnest die Rede in einem Hörbuch-Skript zu. Ergänze `@name:` nur am Anfang eines Absatzes, wenn der ganze Absatz aus Rede einer Person besteht:\n\
             - Verwende einen kurzen Namen der sprechenden Person, nur Buchstaben, Ziffern, - und _.\n\
             - Markiere keinen Absatz, der auch Erzählung oder eine Einleitung wie `sagte sie` enthält; lass ihn unverändert.\n\
             - Lass Absätze mit vorhandener Sprechermarkierung unverändert.\n\
             - Ändere sonst kein Wort, kein Satzzeichen und keine Markierung. Ergänze keine Anweisungen, Betonungen oder Pausen.\n\
             Gib nur die Absätze zurück, in derselben Reihenfolge, getrennt durch eine Leerzeile, ohne Kommentar."
        }
    }
}

/// Spoken text of a paragraph of script source.
fn plain(paragraph: &str) -> String {
    script::parse(paragraph).map_or_else(
        |_| paragraph.to_owned(),
        |parsed| {
            parsed
                .blocks
                .iter()
                .filter_map(|block| match block {
                    Block::Paragraph(p) | Block::Heading { para: p, .. } => Some(p.text.as_str()),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join(" ")
        },
    )
}

fn squeeze(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Checks one rewritten paragraph against its original.
fn accept(mode: Mode, original: &str, rewritten: &str) -> std::result::Result<(), String> {
    let before = plain(original);
    let after = plain(rewritten);
    match mode {
        Mode::Direct | Mode::Cast => {
            if squeeze(&before) == squeeze(&after) {
                Ok(())
            } else {
                Err("the wording changed".to_owned())
            }
        }
        Mode::Expand => {
            let check = verify::compare(&before, &after);
            if let Some(word) = check.missing.iter().find(|word| !verify::expandable(word)) {
                return Err(format!("the word \"{word}\" was changed or dropped"));
            }
            let symbols = before
                .chars()
                .filter(|c| "%&§€$£°+=/×".contains(*c))
                .count();
            let room = (check.missing.len() + symbols) * 8;
            if check.extra.len() > room {
                return Err(format!(
                    "{} word(s) were added without a reason",
                    check.extra.len() - room
                ));
            }
            // The marks of the script must survive.
            for mark in ["@", "{", "[", "**"] {
                if original.matches(mark).count() != rewritten.matches(mark).count() {
                    return Err(format!("a `{mark}` mark was changed"));
                }
            }
            Ok(())
        }
    }
}

/// Honorifics a model may write before a name; they are not part of the speaker key.
const HONORIFICS: &[&str] = &[
    "mr",
    "mrs",
    "ms",
    "miss",
    "dr",
    "prof",
    "herr",
    "frau",
    "fräulein",
];

/// Key of a speaker name: lowercase, without honorifics or punctuation.
fn canonical_name(raw: &str) -> Option<String> {
    let lowered = raw.to_lowercase();
    let mut parts: Vec<&str> = lowered
        .split(|c: char| !c.is_alphanumeric())
        .filter(|part| !part.is_empty())
        .collect();
    while parts.first().is_some_and(|part| HONORIFICS.contains(part)) {
        parts.remove(0);
    }
    if parts.is_empty() {
        return None;
    }
    Some(parts.join("-"))
}

/// Leading `@name:` of a paragraph, with the text after the colon.
fn speaker_prefix(paragraph: &str) -> Option<(String, &str)> {
    let rest = paragraph.trim_start().strip_prefix('@')?;
    let colon = rest.find(':')?;
    let head = &rest[..colon];
    if head.is_empty()
        || head
            .chars()
            .any(|c| matches!(c, '"' | '„' | '“' | '«' | '»' | '\n'))
    {
        return None;
    }
    let name = match head.find('{') {
        Some(open) if head.ends_with('}') => head[..open].trim(),
        Some(_) => return None,
        None => head.trim(),
    };
    if name.is_empty() {
        return None;
    }
    Some((name.to_owned(), rest[colon + 1..].trim_start()))
}

fn push_unique(names: &mut Vec<String>, name: String) {
    if !names.contains(&name) {
        names.push(name);
    }
}

/// Maps a name the model returned onto the roster seen so far in this run.
fn roster_name(roster: &mut Vec<String>, name: String) -> String {
    push_unique(roster, name.clone());
    roster
        .iter()
        .find(|known| **known == name)
        .cloned()
        .unwrap_or(name)
}

/// True when a paragraph is not just one person's speech: there is text outside
/// quotes (an attribution or narration). Such a paragraph stays with the narrator.
fn is_mixed(paragraph: &str) -> bool {
    let text = speaker_prefix(paragraph).map_or(paragraph.trim_start(), |(_, rest)| rest);
    let chars: Vec<char> = text.chars().collect();
    let mut quoted = false;
    let mut skipped = false;
    for &c in &chars {
        if skipped {
            if c == '}' || c == ']' {
                skipped = false;
            }
            continue;
        }
        match c {
            '{' | '[' => skipped = true,
            '„' | '«' | '“' | '‘' | '"' if !quoted => quoted = true,
            '“' | '»' | '’' | '"' if quoted => quoted = false,
            c if !quoted && c.is_alphabetic() => return true,
            _ => {}
        }
    }
    false
}

/// Accepts an answer only when it adds a plain `@name:` and nothing else.
fn cast_answer(
    original: &str,
    answer: &str,
    roster: &mut Vec<String>,
) -> std::result::Result<Option<String>, String> {
    let answer_start = answer.trim_start();
    if answer_start.starts_with('@')
        && answer_start
            .find(':')
            .is_some_and(|colon| answer_start[..colon].contains('{'))
    {
        return Err("only @name: may be added".to_owned());
    }
    let Some((raw, spoken)) = speaker_prefix(answer) else {
        // No mark added. A changed wording is still reported.
        accept(Mode::Direct, original, answer)?;
        return Ok(None);
    };
    let before = speaker_prefix(original).map_or(original, |(_, rest)| rest);
    // The direct wording check, on the text without the new mark. The mark
    // itself may contain a form (Mr. Holmes) that is not a script name yet.
    accept(Mode::Direct, before, spoken)?;
    let Some(name) = canonical_name(&raw) else {
        return Err("the speaker name is not usable".to_owned());
    };
    let name = roster_name(roster, name);
    if let Some((old, _)) = speaker_prefix(original)
        && canonical_name(&old).as_deref() == Some(name.as_str())
    {
        // Already attributed: keep the paragraph as it is, direction included.
        return Ok(None);
    }
    if spoken.trim() != before.trim() {
        return Err("only @name: may be added".to_owned());
    }
    Ok(Some(format!("@{name}: {spoken}")))
}

/// Removes what models add around the answer: reasoning blocks and code fences.
fn clean_answer(answer: &str) -> String {
    let mut text = answer.to_owned();
    while let (Some(start), Some(end)) = (text.find("<think>"), text.find("</think>")) {
        if end < start {
            break;
        }
        text.replace_range(start..end + "</think>".len(), "");
    }
    let lines: Vec<&str> = text
        .lines()
        .filter(|line| !line.trim_start().starts_with("```"))
        .collect();
    lines.join("\n").trim().to_owned()
}

fn split_paragraphs(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current: Vec<&str> = Vec::new();
    for line in text.lines() {
        if line.trim().is_empty() {
            if !current.is_empty() {
                out.push(current.join("\n"));
                current.clear();
            }
        } else {
            current.push(line);
        }
    }
    if !current.is_empty() {
        out.push(current.join("\n"));
    }
    out
}

/// A paragraph the model should not see: layout, not prose.
fn passes_through(paragraph: &str) -> bool {
    let first = paragraph.trim_start();
    first.starts_with('#')
        || first.starts_with("```")
        || first.starts_with("<!--")
        || (first.starts_with('[')
            && first.ends_with(']')
            && script::parse_duration(&first[1..first.len() - 1]).is_some())
        || first.chars().all(|c| matches!(c, '*' | '-' | '_' | ' '))
}

/// Runs one preparation pass over a script.
///
/// # Errors
/// Returns an error when the model cannot be reached. Paragraphs the model
/// handles badly are not errors; they are kept and listed in the outcome.
pub fn prepare(
    source: &str,
    mode: Mode,
    chat: &mut dyn Chat,
    on_progress: &mut dyn FnMut(usize, usize),
) -> Result<Outcome> {
    let parsed = script::parse(source)?;
    let language = parsed.meta.language.clone();
    let system = instructions(mode, &language);
    let mut roster: Vec<String> = Vec::new();
    if mode == Mode::Cast {
        // Names already in the script are part of the roster from the start.
        for block in &parsed.blocks {
            if let Block::Paragraph(para) | Block::Heading { para, .. } = block
                && let Some(speaker) = &para.speaker
                && let Some(name) = canonical_name(&speaker.name)
            {
                push_unique(&mut roster, name);
            }
        }
    }
    // Front matter stays untouched.
    let (front, body) = source.split_at(script::split_front_matter(source).1);
    let paragraphs = split_paragraphs(body);
    let mut line = front.lines().count() + 1;
    let mut lines = Vec::with_capacity(paragraphs.len());
    {
        // Line of each paragraph, for messages.
        let mut cursor = body;
        for paragraph in &paragraphs {
            let at = cursor.find(paragraph.as_str()).unwrap_or(0);
            line += cursor[..at].matches('\n').count();
            lines.push(line);
            line += paragraph.matches('\n').count();
            cursor = &cursor[at + paragraph.len()..];
        }
    }
    let targets: Vec<usize> = (0..paragraphs.len())
        .filter(|&i| !passes_through(&paragraphs[i]))
        .collect();
    // Mixed narration and speech stays with the narrator and is not sent to the model.
    let mixed: Vec<usize> = if mode == Mode::Cast {
        targets
            .iter()
            .copied()
            .filter(|&i| is_mixed(&paragraphs[i]))
            .collect()
    } else {
        Vec::new()
    };
    let eligible: Vec<usize> = targets
        .iter()
        .copied()
        .filter(|i| !mixed.contains(i))
        .collect();
    let mut result = paragraphs.clone();
    let mut rejected = Vec::new();
    let mut changed = 0;
    // Groups of paragraphs up to about 1500 characters keep context together and answers short.
    let mut groups: Vec<Vec<usize>> = Vec::new();
    let mut size = 0;
    for &i in &eligible {
        let length = paragraphs[i].len();
        if groups.is_empty() || size + length > 1500 {
            groups.push(Vec::new());
            size = 0;
        }
        groups.last_mut().expect("group exists").push(i);
        size += length;
    }
    let mut done = 0;
    for group in groups {
        let user = group
            .iter()
            .map(|&i| paragraphs[i].as_str())
            .collect::<Vec<_>>()
            .join("\n\n");
        let group_system = if mode == Mode::Cast {
            let known = if roster.is_empty() {
                "none yet".to_owned()
            } else {
                roster.join(", ")
            };
            format!(
                "{system}\n\nSpeakers seen so far: {known}. Use one of these names when it fits."
            )
        } else {
            system.to_owned()
        };
        let mut answers = split_paragraphs(&clean_answer(&chat.chat(&group_system, &user)?));
        if answers.len() != group.len() {
            // The model merged or split paragraphs: ask again, one at a time.
            answers.clear();
            for &i in &group {
                answers.push(clean_answer(&chat.chat(&group_system, &paragraphs[i])?));
            }
        }
        for (&i, answer) in group.iter().zip(answers) {
            done += 1;
            on_progress(done, targets.len());
            let answer = answer.trim().to_owned();
            if squeeze(&answer) == squeeze(&paragraphs[i]) {
                continue;
            }
            if answer.is_empty() || split_paragraphs(&answer).len() != 1 {
                rejected.push(Rejected {
                    line: lines[i],
                    reason: "the answer was not one paragraph".to_owned(),
                });
                continue;
            }
            let accepted = if mode == Mode::Cast {
                match cast_answer(&paragraphs[i], &answer, &mut roster) {
                    Ok(Some(mapped)) => {
                        result[i] = mapped;
                        changed += 1;
                        continue;
                    }
                    Ok(None) => continue,
                    Err(reason) => reason,
                }
            } else {
                match accept(mode, &paragraphs[i], &answer) {
                    Ok(()) => {
                        result[i] = answer;
                        changed += 1;
                        continue;
                    }
                    Err(reason) => reason,
                }
            };
            rejected.push(Rejected {
                line: lines[i],
                reason: accepted,
            });
        }
    }
    let mut text = front.to_owned();
    if !front.is_empty() && !front.ends_with("\n\n") {
        text.push('\n');
    }
    text.push_str(&result.join("\n\n"));
    text.push('\n');
    let (mut names, mut unattributed) = (Vec::new(), Vec::new());
    if mode == Mode::Cast {
        for &i in &targets {
            match speaker_prefix(&result[i]) {
                Some((raw, _)) => {
                    if let Some(name) = canonical_name(&raw) {
                        push_unique(&mut names, name);
                    }
                }
                None => unattributed.push(lines[i]),
            }
        }
    }
    Ok(Outcome {
        text,
        paragraphs: targets.len(),
        changed,
        rejected,
        names,
        unattributed,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A model that answers from a table and records what it was asked.
    struct Scripted {
        answers: Vec<String>,
        asked: Vec<String>,
    }

    impl Chat for Scripted {
        fn chat(&mut self, _system: &str, user: &str) -> Result<String> {
            self.asked.push(user.to_owned());
            Ok(self.answers.remove(0))
        }
    }

    const SOURCE: &str = "---\ntitle: Test\n---\n\n# Kapitel\n\nAm 3. Oktober kamen ca. 25 % der Gäste.\n\n[2s]\n\nDas war nicht geplant.\n";

    #[test]
    fn expansion_is_accepted_and_changed_wording_is_not() {
        let mut model = Scripted {
            answers: vec![
                "<think>kurz nachdenken</think>\n```\nAm dritten Oktober kamen circa fünfundzwanzig Prozent der Gäste.\n\nDas war so geplant.\n```".to_owned(),
            ],
            asked: Vec::new(),
        };
        let outcome = prepare(SOURCE, Mode::Expand, &mut model, &mut |_, _| {}).unwrap();
        // Heading and pause line never reach the model.
        assert_eq!(
            model.asked,
            ["Am 3. Oktober kamen ca. 25 % der Gäste.\n\nDas war nicht geplant."]
        );
        assert_eq!(outcome.paragraphs, 2);
        assert_eq!(outcome.changed, 1);
        assert_eq!(
            outcome.text,
            "---\ntitle: Test\n---\n\n# Kapitel\n\nAm dritten Oktober kamen circa fünfundzwanzig Prozent der Gäste.\n\n[2s]\n\nDas war nicht geplant.\n"
        );
        assert_eq!(outcome.rejected.len(), 1);
        assert_eq!(outcome.rejected[0].line, 11);
        assert!(
            outcome.rejected[0].reason.contains("nicht"),
            "{:?}",
            outcome.rejected
        );
    }

    #[test]
    fn direction_marks_are_accepted_only_when_no_word_changes() {
        let mut model = Scripted {
            answers: vec!["Am 3. Oktober kamen ca. 25 % der Gäste.\n\n{erschrocken} Das war **nicht** geplant. [800ms]".to_owned()],
            asked: Vec::new(),
        };
        let outcome = prepare(SOURCE, Mode::Direct, &mut model, &mut |_, _| {}).unwrap();
        assert_eq!(outcome.changed, 1);
        assert!(outcome.rejected.is_empty());
        assert!(
            outcome
                .text
                .ends_with("{erschrocken} Das war **nicht** geplant. [800ms]\n")
        );

        let mut model = Scripted {
            answers: vec!["Am 3. Oktober kamen ca. 25 % der Gäste.\n\n{erschrocken} Das war wirklich nicht geplant.".to_owned()],
            asked: Vec::new(),
        };
        let outcome = prepare(SOURCE, Mode::Direct, &mut model, &mut |_, _| {}).unwrap();
        assert_eq!(outcome.changed, 0);
        assert_eq!(outcome.rejected.len(), 1);
        assert_eq!(outcome.text, SOURCE);
    }

    #[test]
    fn merged_paragraphs_are_asked_again_one_by_one() {
        let mut model = Scripted {
            answers: vec![
                "Alles in einem Absatz.".to_owned(),
                "Am dritten Oktober kamen circa fünfundzwanzig Prozent der Gäste.".to_owned(),
                "Das war nicht geplant.".to_owned(),
            ],
            asked: Vec::new(),
        };
        let outcome = prepare(SOURCE, Mode::Expand, &mut model, &mut |_, _| {}).unwrap();
        assert_eq!(model.asked.len(), 3);
        assert_eq!(outcome.changed, 1);
        assert!(outcome.rejected.is_empty());
    }

    /// Stand-in model with queued answers; records the instructions it received.
    struct CastModel {
        answers: Vec<String>,
        asked: Vec<String>,
        systems: Vec<String>,
    }

    impl Chat for CastModel {
        fn chat(&mut self, system: &str, user: &str) -> Result<String> {
            self.systems.push(system.to_owned());
            self.asked.push(user.to_owned());
            Ok(self.answers.remove(0))
        }
    }

    /// Hands each request back exactly as it came in.
    struct Echo {
        systems: Vec<String>,
    }

    impl Chat for Echo {
        fn chat(&mut self, system: &str, user: &str) -> Result<String> {
            self.systems.push(system.to_owned());
            Ok(user.to_owned())
        }
    }

    const CAST_SOURCE: &str = "---\ntitle: Test\nlanguage: de\n---\n\n# Kapitel\n\n„Komm her!“\n\n„Ich bin da“, sagte Anna.\n\n„Geh jetzt!“\n";

    #[test]
    fn cast_marks_dialogue_and_reports_mixed_paragraphs() {
        let mut model = CastModel {
            answers: vec!["@Mr. Holmes: „Komm her!“\n\n@HOLMES: „Geh jetzt!“".to_owned()],
            asked: Vec::new(),
            systems: Vec::new(),
        };
        let outcome = prepare(CAST_SOURCE, Mode::Cast, &mut model, &mut |_, _| {}).unwrap();
        // The mixed paragraph never reaches the model.
        assert_eq!(model.asked, ["„Komm her!“\n\n„Geh jetzt!“"]);
        assert_eq!(outcome.changed, 2);
        assert!(outcome.rejected.is_empty());
        assert_eq!(outcome.names, ["holmes"]);
        assert_eq!(outcome.unattributed, [10]);
        assert!(outcome.text.contains("@holmes: „Komm her!“"));
        assert!(outcome.text.contains("@holmes: „Geh jetzt!“"));
        assert!(outcome.text.contains("„Ich bin da“, sagte Anna."));
        assert!(!outcome.text.contains("@anna"));
    }

    #[test]
    fn cast_rejects_a_changed_word_and_keeps_the_original() {
        let mut model = CastModel {
            answers: vec!["@holmes: „Komm jetzt!“\n\n„Geh jetzt!“".to_owned()],
            asked: Vec::new(),
            systems: Vec::new(),
        };
        let outcome = prepare(CAST_SOURCE, Mode::Cast, &mut model, &mut |_, _| {}).unwrap();
        assert_eq!(outcome.changed, 0);
        assert_eq!(outcome.text, CAST_SOURCE);
        assert_eq!(outcome.rejected.len(), 1);
        assert_eq!(outcome.rejected[0].line, 8);
        assert!(outcome.rejected[0].reason.contains("wording"));
    }

    #[test]
    fn cast_on_its_own_output_changes_nothing() {
        let mut model = CastModel {
            answers: vec!["@Mr. Holmes: „Komm her!“\n\n@HOLMES: „Geh jetzt!“".to_owned()],
            asked: Vec::new(),
            systems: Vec::new(),
        };
        let first = prepare(CAST_SOURCE, Mode::Cast, &mut model, &mut |_, _| {}).unwrap();
        let mut echo = Echo {
            systems: Vec::new(),
        };
        let second = prepare(&first.text, Mode::Cast, &mut echo, &mut |_, _| {}).unwrap();
        assert_eq!(second.text, first.text);
        assert_eq!(second.changed, 0);
        assert_eq!(second.names, first.names);
        assert_eq!(second.unattributed, first.unattributed);
        // The marks of the first pass seed the roster of the second.
        assert!(echo.systems[0].contains("Speakers seen so far: holmes"));
    }

    #[test]
    fn cast_carries_the_roster_into_later_chunks() {
        let paragraph = format!("„{}“", "Wort ".repeat(320));
        let source = format!("{paragraph}\n\n{paragraph}\n");
        let mut model = CastModel {
            answers: vec![
                format!("@Mr. Holmes: {paragraph}"),
                format!("@HOLMES: {paragraph}"),
            ],
            asked: Vec::new(),
            systems: Vec::new(),
        };
        let outcome = prepare(&source, Mode::Cast, &mut model, &mut |_, _| {}).unwrap();
        assert_eq!(model.systems.len(), 2);
        assert!(
            model.systems[1].contains("Speakers seen so far: holmes"),
            "{:?}",
            model.systems
        );
        assert_eq!(outcome.changed, 2);
        assert_eq!(outcome.names, ["holmes"]);
        assert_eq!(outcome.text.matches("@holmes:").count(), 2);
    }
}
