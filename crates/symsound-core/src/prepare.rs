//! Lets a language model make a script easier to speak, under supervision.
//!
//! Two jobs, both optional and both checked by code rather than trusted:
//!
//! * **Expand** writes out what a voice stumbles over: numbers, dates,
//!   abbreviations, symbols. Every other word must come back unchanged.
//! * **Direct** adds directions, emphasis and pauses. Not one word may change.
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
        Mode::Direct => {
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
    let mut result = paragraphs.clone();
    let mut rejected = Vec::new();
    let mut changed = 0;
    // Groups of paragraphs up to about 1500 characters keep context together and answers short.
    let mut groups: Vec<Vec<usize>> = Vec::new();
    let mut size = 0;
    for &i in &targets {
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
        let mut answers = split_paragraphs(&clean_answer(&chat.chat(system, &user)?));
        if answers.len() != group.len() {
            // The model merged or split paragraphs: ask again, one at a time.
            answers.clear();
            for &i in &group {
                answers.push(clean_answer(&chat.chat(system, &paragraphs[i])?));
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
            match accept(mode, &paragraphs[i], &answer) {
                Ok(()) => {
                    result[i] = answer;
                    changed += 1;
                }
                Err(reason) => rejected.push(Rejected {
                    line: lines[i],
                    reason,
                }),
            }
        }
    }
    let mut text = front.to_owned();
    if !front.is_empty() && !front.ends_with("\n\n") {
        text.push('\n');
    }
    text.push_str(&result.join("\n\n"));
    text.push('\n');
    Ok(Outcome {
        text,
        paragraphs: targets.len(),
        changed,
        rejected,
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
}
