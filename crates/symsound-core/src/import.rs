//! Turns common documents into a speech script.
//!
//! Text and Markdown are taken as they are. Word, RTF, OpenDocument and web
//! pages go through the system's `textutil`, EPUB is unpacked and read chapter
//! by chapter, PDF goes through `pdftotext`. The result is a script a person
//! can read and correct before any audio is made.

use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::audio::run;
use crate::{Error, Result};

/// Maximum uncompressed size accepted from an EPUB archive or member (64 MiB).
const MAX_EPUB_BYTES: u64 = 64 * 1024 * 1024;

fn import_error(message: impl Into<String>) -> Error {
    Error::Import(message.into())
}

/// Marks that have a meaning in a script are escaped in imported prose.
fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if matches!(c, '[' | ']' | '{' | '}' | '*' | '_' | '\\' | '`' | '<') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// Escapes a leading character that would turn a line of prose into layout.
fn escape_line_start(line: &str) -> String {
    let lead = line.chars().next();
    let numbered = {
        let digits = line.bytes().take_while(u8::is_ascii_digit).count();
        (1..=3).contains(&digits)
            && matches!(line.as_bytes().get(digits), Some(b'.' | b')'))
            && line.as_bytes().get(digits + 1) == Some(&b' ')
    };
    if matches!(lead, Some('#' | '@' | '>' | '-' | '+' | '=')) && !numbered {
        format!("\\{line}")
    } else {
        line.to_owned()
    }
}

fn decode_entity(name: &str) -> Option<char> {
    if let Some(number) = name.strip_prefix('#') {
        let code = match number.strip_prefix(['x', 'X']) {
            Some(hex) => u32::from_str_radix(hex, 16).ok()?,
            None => number.parse().ok()?,
        };
        return char::from_u32(code);
    }
    Some(match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => ' ',
        "shy" => '\u{ad}',
        "auml" => 'ä',
        "ouml" => 'ö',
        "uuml" => 'ü',
        "Auml" => 'Ä',
        "Ouml" => 'Ö',
        "Uuml" => 'Ü',
        "szlig" => 'ß',
        "eacute" => 'é',
        "egrave" => 'è',
        "agrave" => 'à',
        "ccedil" => 'ç',
        "ndash" => '–',
        "mdash" => '—',
        "hellip" => '…',
        "bdquo" => '„',
        "ldquo" => '“',
        "rdquo" => '”',
        "sbquo" => '‚',
        "lsquo" => '‘',
        "rsquo" => '’',
        "laquo" => '«',
        "raquo" => '»',
        "euro" => '€',
        "copy" => '©',
        "sect" => '§',
        "deg" => '°',
        _ => return None,
    })
}

/// Converts HTML to script text: headings, paragraphs and emphasis survive,
/// everything else is dropped.
#[must_use]
pub fn html_to_script(html: &str) -> String {
    #[derive(Default)]
    struct State {
        blocks: Vec<String>,
        current: String,
        heading: usize,
    }
    impl State {
        fn end_block(&mut self) {
            let text = self
                .current
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            self.current.clear();
            // Strong marks that enclose nothing are noise.
            let text = text.replace("****", "");
            let text = text.trim();
            if text.is_empty() || text.chars().all(|c| c == '*') {
                return;
            }
            if self.heading > 0 {
                self.blocks
                    .push(format!("{} {text}", "#".repeat(self.heading)));
            } else {
                self.blocks.push(escape_line_start(text));
            }
        }
    }
    let mut state = State::default();
    let mut skip_until: Option<String> = None;
    let mut rest = html;
    while !rest.is_empty() {
        if let Some(wanted) = skip_until.take() {
            // Inside script, style and the like nothing is markup until the end tag.
            let end_tag = format!("</{wanted}");
            let Some(at) = rest.to_ascii_lowercase().find(&end_tag) else {
                break;
            };
            rest = rest[at..]
                .find('>')
                .map_or("", |close| &rest[at + close + 1..]);
            continue;
        }
        let Some(open) = rest.find(['<', '&']) else {
            state.current.push_str(&escape(rest));
            break;
        };
        state.current.push_str(&escape(&rest[..open]));
        rest = &rest[open..];
        if rest.starts_with('&') {
            let end = rest[1..]
                .find(|c: char| !(c.is_alphanumeric() || c == '#'))
                .map_or(rest.len(), |i| i + 1);
            let decoded = rest[end..]
                .starts_with(';')
                .then(|| decode_entity(&rest[1..end]))
                .flatten();
            match decoded {
                Some(c) => {
                    state.current.push_str(&escape(c.encode_utf8(&mut [0; 4])));
                    rest = &rest[end + 1..];
                }
                None => {
                    state.current.push('&');
                    rest = &rest[1..];
                }
            }
            continue;
        }
        if rest.starts_with("<!--") {
            rest = rest.find("-->").map_or("", |end| &rest[end + 3..]);
            continue;
        }
        let Some(close) = rest.find('>') else { break };
        let tag = &rest[1..close];
        rest = &rest[close + 1..];
        let closing = tag.starts_with('/');
        let name: String = tag
            .trim_start_matches('/')
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric())
            .collect::<String>()
            .to_lowercase();
        match name.as_str() {
            "script" | "style" | "head" | "nav" | "svg" | "figure" | "table" | "sup" | "aside"
                if !closing =>
            {
                if !tag.ends_with('/') {
                    skip_until = Some(name);
                }
            }
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                state.end_block();
                state.heading = if closing {
                    0
                } else {
                    usize::from(name.as_bytes()[1] - b'0')
                };
            }
            "p" | "div" | "li" | "blockquote" | "section" | "article" | "tr" | "ul" | "ol"
            | "body" | "hr" | "dt" | "dd" | "title" => {
                state.end_block();
            }
            "br" => state.current.push(' '),
            "em" | "i" if state.heading == 0 => state.current.push('*'),
            "strong" | "b" if state.heading == 0 => state.current.push_str("**"),
            _ => {}
        }
    }
    state.end_block();
    state.blocks.join("\n\n")
}

fn attribute(tag: &str, name: &str) -> Option<String> {
    let mut rest = tag;
    while let Some(at) = rest.find(name) {
        let before_ok = rest[..at]
            .chars()
            .next_back()
            .is_none_or(char::is_whitespace);
        let after = rest[at + name.len()..].trim_start();
        if before_ok && after.starts_with('=') {
            let value = after[1..].trim_start();
            let quote = value.chars().next()?;
            if quote == '"' || quote == '\'' {
                let end = value[1..].find(quote)?;
                return Some(value[1..=end].to_owned());
            }
        }
        rest = &rest[at + name.len()..];
    }
    None
}

fn tags<'a>(xml: &'a str, name: &'a str) -> impl Iterator<Item = &'a str> {
    xml.split('<').filter(move |part| {
        let part = part.trim_start();
        let local = part
            .split(|c: char| c.is_whitespace() || c == '>' || c == '/')
            .next()
            .unwrap_or("");
        local == name || local.ends_with(&format!(":{name}"))
    })
}

/// Prevents a relative file name starting with `-` from being parsed as a CLI option.
fn safe_cli_path(path: &Path) -> PathBuf {
    std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf())
}

/// Escapes Info-ZIP glob metacharacters so `unzip -p` matches only one literal member.
fn escape_unzip_pattern(member: &str) -> String {
    let mut out = String::with_capacity(member.len());
    for c in member.chars() {
        match c {
            '*' | '?' | '[' | ']' => {
                out.push('[');
                out.push(c);
                out.push(']');
            }
            _ => out.push(c),
        }
    }
    out
}

fn check_epub_member<'a>(member: &'a str, entries: &HashSet<String>) -> Result<&'a str> {
    let normalized = member.strip_prefix("./").unwrap_or(member);
    if normalized.is_empty()
        || normalized.starts_with(['-', '/'])
        || normalized.contains('\\')
        || normalized.chars().any(char::is_control)
        || Path::new(normalized)
            .components()
            .any(|c| !matches!(c, std::path::Component::Normal(_)))
    {
        return Err(import_error(format!(
            "EPUB references an invalid archive member '{member}'"
        )));
    }
    if !entries.contains(normalized) {
        return Err(import_error(format!(
            "EPUB member '{normalized}' is missing from the archive"
        )));
    }
    Ok(normalized)
}

fn unzip(
    archive: &Path,
    member: &str,
    entries: &HashSet<String>,
    budget: &mut u64,
) -> Result<String> {
    let member = check_epub_member(member, entries)?;
    let pattern = escape_unzip_pattern(member);
    let mut child = Command::new("/usr/bin/unzip")
        .args(["-p".as_ref(), archive.as_os_str(), pattern.as_ref()])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| Error::Tool {
            tool: "/usr/bin/unzip".to_owned(),
            message: e.to_string(),
        })?;
    let limit = (*budget).saturating_add(1);
    let mut bytes = Vec::new();
    if let Some(stdout) = child.stdout.take() {
        stdout
            .take(limit)
            .read_to_end(&mut bytes)
            .map_err(|e| Error::Tool {
                tool: "/usr/bin/unzip".to_owned(),
                message: e.to_string(),
            })?;
    }
    if bytes.len() as u64 > *budget {
        let _ = child.kill();
        let _ = child.wait();
        return Err(import_error(
            "EPUB exceeds the maximum supported uncompressed size (64 MB)",
        ));
    }
    let output = child.wait_with_output().map_err(|e| Error::Tool {
        tool: "/usr/bin/unzip".to_owned(),
        message: e.to_string(),
    })?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(Error::Tool {
            tool: "/usr/bin/unzip".to_owned(),
            message: format!("{} ({})", stderr.trim(), output.status),
        });
    }
    *budget = budget.saturating_sub(bytes.len() as u64);
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok();
            if let Some(value) = hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
                out.push(value);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Reads an EPUB in reading order. Returns the title and the script text.
fn epub(path: &Path) -> Result<(Option<String>, String)> {
    let archive = safe_cli_path(path);
    let totals = String::from_utf8_lossy(&run(
        "/usr/bin/unzip",
        &["-Zt".as_ref(), archive.as_os_str()],
    )?)
    .into_owned();
    let uncompressed = totals
        .split(',')
        .nth(1)
        .and_then(|part| part.split_whitespace().next())
        .and_then(|n| n.parse::<u64>().ok())
        .ok_or_else(|| import_error("cannot read the size of the EPUB archive"))?;
    if uncompressed > MAX_EPUB_BYTES {
        return Err(import_error(
            "EPUB exceeds the maximum supported uncompressed size (64 MB)",
        ));
    }
    let listing = String::from_utf8_lossy(&run(
        "/usr/bin/unzip",
        &["-Z1".as_ref(), archive.as_os_str()],
    )?)
    .into_owned();
    let entries: HashSet<String> = listing
        .lines()
        .filter(|l| !l.is_empty())
        .map(str::to_owned)
        .collect();
    let mut budget = MAX_EPUB_BYTES;
    let container = unzip(&archive, "META-INF/container.xml", &entries, &mut budget)?;
    let opf_path = tags(&container, "rootfile")
        .find_map(|tag| attribute(tag, "full-path"))
        .ok_or_else(|| import_error("EPUB has no package file"))?;
    let opf = unzip(&archive, &opf_path, &entries, &mut budget)?;
    let base = opf_path
        .rsplit_once('/')
        .map_or(String::new(), |(dir, _)| format!("{dir}/"));
    let items: Vec<(String, String)> = tags(&opf, "item")
        .filter_map(|tag| Some((attribute(tag, "id")?, attribute(tag, "href")?)))
        .collect();
    let title = opf
        .split("<dc:title")
        .nth(1)
        .and_then(|rest| rest.split_once('>'))
        .and_then(|(_, rest)| rest.split_once('<'))
        .map(|(title, _)| html_to_script(title).replace('\\', ""))
        .filter(|title| !title.is_empty());
    let mut parts = Vec::new();
    for tag in tags(&opf, "itemref") {
        let Some(idref) = attribute(tag, "idref") else {
            continue;
        };
        let Some((_, href)) = items.iter().find(|(id, _)| *id == idref) else {
            continue;
        };
        let member = format!(
            "{base}{}",
            percent_decode(href.split('#').next().unwrap_or(href))
        );
        let text = html_to_script(&unzip(&archive, &member, &entries, &mut budget)?);
        if !text.trim().is_empty() {
            parts.push(text);
        }
    }
    if parts.is_empty() {
        return Err(import_error(
            "EPUB holds no readable text (is it protected?)",
        ));
    }
    Ok((title, parts.join("\n\n")))
}

/// Digits are the only part of a running title or footer that changes per page.
fn normalise_digits(line: &str) -> String {
    line.chars()
        .map(|c| if c.is_ascii_digit() { '0' } else { c })
        .collect()
}

fn page_number_only(line: &str) -> bool {
    !line.is_empty() && line.chars().all(|c| c.is_ascii_digit())
}

fn ends_sentence(line: &str) -> bool {
    let line = line.trim_end_matches(['"', '”', '’', ')', ']']);
    line.ends_with(['.', '!', '?', ':', ';', '…'])
}

/// Removes lines that repeat at the top or bottom of most pages and joins a
/// paragraph that a page break cut in two.
fn drop_page_furniture(text: &str) -> String {
    let pages: Vec<Vec<&str>> = text
        .split('\x0C')
        .filter_map(|page| {
            let lines: Vec<&str> = page
                .lines()
                .map(str::trim)
                .filter(|line| !line.is_empty())
                .collect();
            (!lines.is_empty()).then_some(lines)
        })
        .collect();
    // On a short book nothing is repeated often enough to be layout.
    let threshold = (pages.len() * 30).div_ceil(100).max(3);
    let mut counts: HashMap<String, usize> = HashMap::new();
    for page in &pages {
        let mut seen = HashSet::new();
        for &line in page.iter().take(2).chain(page.iter().rev().take(2)) {
            let key = normalise_digits(line);
            if seen.insert(key.clone()) {
                *counts.entry(key).or_default() += 1;
            }
        }
    }

    let kept: Vec<Vec<&str>> = pages
        .iter()
        .map(|page| {
            page.iter()
                .copied()
                .filter(|line| {
                    !page_number_only(line)
                        && counts
                            .get(&normalise_digits(line))
                            .is_none_or(|&count| count < threshold)
                })
                .collect()
        })
        .filter(|page: &Vec<&str>| !page.is_empty())
        .collect();

    let mut joined = String::new();
    let mut previous: Option<&str> = None;
    for page in &kept {
        if !joined.is_empty() {
            let continuous = previous.is_some_and(|line| !ends_sentence(line))
                && page
                    .first()
                    .is_some_and(|line| line.chars().next().is_some_and(char::is_lowercase));
            // A blank line ends a paragraph; consecutive lines are joined by reflow().
            if !continuous {
                joined.push('\n');
            }
        }
        for &line in page {
            joined.push_str(line);
            joined.push('\n');
            previous = Some(line);
        }
    }
    reflow(&joined)
}

/// Joins the hard line breaks of extracted PDF text back into paragraphs.
fn reflow(text: &str) -> String {
    let mut paragraphs: Vec<String> = Vec::new();
    let mut current = String::new();
    for line in text.lines().map(str::trim) {
        // A line that is only a page number is layout.
        if line.is_empty() || line.chars().all(|c| c.is_ascii_digit()) {
            if !current.is_empty() {
                paragraphs.push(std::mem::take(&mut current));
            }
            continue;
        }
        if current.is_empty() {
            current.push_str(line);
        } else if current.ends_with('-')
            && line.chars().next().is_some_and(char::is_lowercase)
            && current
                .chars()
                .rev()
                .nth(1)
                .is_some_and(char::is_alphabetic)
        {
            // Word broken at the end of a line.
            current.pop();
            current.push_str(line);
        } else {
            current.push(' ');
            current.push_str(line);
        }
    }
    if !current.is_empty() {
        paragraphs.push(current);
    }
    paragraphs
        .iter()
        .map(|p| escape_line_start(&escape(p)))
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// Guesses German or English from the most common short words.
#[must_use]
pub fn guess_language(text: &str) -> &'static str {
    let sample: String = text.chars().take(20_000).collect::<String>().to_lowercase();
    let count = |words: &[&str]| {
        sample
            .split(|c: char| !c.is_alphabetic())
            .filter(|w| words.contains(w))
            .count()
    };
    let german = count(&[
        "der", "die", "das", "und", "nicht", "ist", "ich", "mit", "ein", "eine", "auf", "für",
        "sich",
    ]);
    let english = count(&[
        "the", "and", "of", "to", "is", "was", "that", "with", "for", "it", "you", "not", "this",
    ]);
    if english > german { "en" } else { "de" }
}

#[derive(Clone, Debug)]
pub struct Imported {
    pub title: String,
    pub language: &'static str,
    /// Script body without front matter.
    pub body: String,
    /// How the text was obtained, for the user.
    pub note: String,
}

impl Imported {
    /// The complete script text with front matter.
    #[must_use]
    pub fn script(&self, voice: Option<&str>) -> String {
        let mut front = format!(
            "---\ntitle: {}\nlanguage: {}\n",
            serde_json::Value::from(self.title.as_str()),
            self.language
        );
        if let Some(voice) = voice {
            front.push_str(&format!("voice: {voice}\n"));
        }
        format!("{front}---\n\n{}\n", self.body.trim())
    }
}

/// Reads a document and returns it as script text.
///
/// # Errors
/// Returns an error when the format is unknown, a helper program is missing
/// or the document holds no text.
pub fn import(path: &Path) -> Result<Imported> {
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("document");
    let extension = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_lowercase();
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Dokument");
    let mut title = stem.trim_end_matches(".voice").replace(['_', '-'], " ");
    if !path.is_file() {
        return Err(import_error(format!("{} not found", path.display())));
    }
    let (body, note) = match extension.as_str() {
        "txt" | "text" | "md" | "markdown" => {
            let bytes = std::fs::read(path).map_err(|e| Error::io(path, e))?;
            let text = String::from_utf8(bytes)
                .unwrap_or_else(|e| e.into_bytes().iter().map(|&b| char::from(b)).collect());
            (text.replace("\r\n", "\n"), "text taken as it is".to_owned())
        }
        "html" | "htm" | "xhtml" => {
            let text = std::fs::read_to_string(path).map_err(|e| Error::io(path, e))?;
            (
                html_to_script(&text),
                "HTML converted, layout dropped".to_owned(),
            )
        }
        "docx" | "doc" | "rtf" | "rtfd" | "odt" | "webarchive" => {
            let safe = safe_cli_path(path);
            let html = run(
                "/usr/bin/textutil",
                &[
                    "-convert".as_ref(),
                    "html".as_ref(),
                    "-stdout".as_ref(),
                    safe.as_os_str(),
                ],
            )?;
            (
                html_to_script(&String::from_utf8_lossy(&html)),
                "converted with textutil; headings may need a `#`".to_owned(),
            )
        }
        "epub" => {
            let (found, text) = epub(path)?;
            if let Some(found) = found {
                title = found;
            }
            (text, "EPUB read in reading order".to_owned())
        }
        "pdf" => {
            let safe = safe_cli_path(path);
            let text = run(
                "pdftotext",
                &[
                    "-enc".as_ref(),
                    "UTF-8".as_ref(),
                    safe.as_os_str(),
                    "-".as_ref(),
                ],
            )
            .map_err(|e| match e {
                Error::Tool { message, .. } if message == "not found" => {
                    import_error("PDF needs pdftotext (brew install poppler)")
                }
                other => other,
            })?;
            (
                reflow(&drop_page_furniture(&String::from_utf8_lossy(&text))),
                "PDF text extracted; check for footnotes and broken lines".to_owned(),
            )
        }
        _ => {
            return Err(import_error(format!(
                "{name}: unknown format. Supported: txt, md, html, docx, doc, rtf, odt, epub, pdf"
            )));
        }
    };
    if body.trim().is_empty() {
        return Err(import_error(format!("{name} holds no text")));
    }
    Ok(Imported {
        title,
        language: guess_language(&body),
        body,
        note,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn html_keeps_structure_and_escapes_marks() {
        let html = "<html><head><title>x</title><style>p{}</style></head><body>\
            <h1>Kapitel&nbsp;1</h1><p>Ein <em>erster</em> Absatz mit <b>Gewicht</b> &amp; [Klammer].</p>\
            <p>Zeile eins<br/>Zeile zwei &#8222;Zitat&#8220; &uuml;ber {x}.</p><script>var a = 1 < 2;</script>\
            <h2>Unter <i>Titel</i></h2><ul><li>Punkt</li><li>- Strich</li></ul></body></html>";
        assert_eq!(
            html_to_script(html),
            "# Kapitel 1\n\nEin *erster* Absatz mit **Gewicht** & \\[Klammer\\].\n\nZeile eins Zeile zwei „Zitat“ über \\{x\\}.\n\n## Unter Titel\n\nPunkt\n\n\\- Strich"
        );
    }

    #[test]
    fn imported_html_parses_back_to_the_same_words() {
        let html = "<p>Preis [brutto] *netto* a_b @x</p><p># kein Titel</p>";
        let script = crate::script::parse(&html_to_script(html)).unwrap();
        let texts: Vec<String> = script
            .blocks
            .iter()
            .map(|b| match b {
                crate::script::Block::Paragraph(p) => p.text.clone(),
                other => format!("{other:?}"),
            })
            .collect();
        assert_eq!(texts, ["Preis [brutto] *netto* a_b @x", "# kein Titel"]);
    }

    #[test]
    fn pdf_text_is_reflowed() {
        let text = "Dies ist ein Ab-\nsatz mit Zeilen-\numbruch und E-Mail-\nAdresse.\n\n12\n\nZweiter Absatz\nhier.\n";
        assert_eq!(
            reflow(text),
            "Dies ist ein Absatz mit Zeilenumbruch und E-Mail- Adresse.\n\nZweiter Absatz hier."
        );
    }

    // Fixture: a four-page PDF built from hand-written text with
    // `cupsfilter -m application/pdf`, then the exact call import() uses,
    // `pdftotext -enc UTF-8 book.pdf -`. Its form feeds are kept in the file.
    #[test]
    fn pdf_running_header_and_page_numbers_are_removed() {
        let text = include_str!("../tests/fixtures/pdf-with-headers.txt");
        assert_eq!(text.matches('\x0C').count(), 4);
        let script = reflow(&drop_page_furniture(text));
        assert!(!script.contains("REISEBUCH"));
        assert!(!script.contains("Seite "));
        assert_eq!(
            script,
            "Kapitel 1: Die Abreise Der Zug fuhr durch die Ebene, und die Felder zogen an den \
             Fenstern vorbei. Die Reisenden saßen schweigend in ihren Abteilen. Niemand sprach, \
             bis der Schaffner die Türen öffnete und nach den Fahrkarten fragte. Der Himmel war \
             grau, und es roch nach Regen. Die Strecke führte durch kleine Dörfer. Im nächsten \
             Ort hielt der Zug, und eine Frau stieg mit einem Korb ein. Und sie setzte sich \
             neben den Fensterplatz, als der Zug wieder anfuhr und der erste Regen begann, als \
             sie neben dem Fensterplatz saß. Der Regen schlug gegen die Scheiben, und die Frau \
             bot dem Jungen gegenüber eine Birne an. Er nahm sie dankbar an und fragte, wie \
             weit es noch bis zum Meer sei. Die Frau lachte und sagte, sie seien noch eine \
             halbe Stunde entfernt. Dann wurde es still im Abteil.\n\n\
             Kapitel 2: Am Hafen Das Meer lag grau und still hinter den Dämmen. Die \
             Fischerboote schwankten leise im Wasser, und die Möwen schrien über den Masten. \
             Die Reisenden stiegen aus und suchten das Gasthaus am Hafen. Der Wirt teilte \
             ihnen ein Zimmer zu, dessen Fenster auf den Hafen ging.\n\n\
             In der Nacht wachte der Junge auf, weil draußen ein Sturm losbrach. Die \
             Dachziegel klapperten, und das Licht der Laterne bewegte sich. Am Morgen war der \
             Himmel klar, und die Boote fuhren hinaus. Die Reise ging weiter, und niemand \
             dachte mehr an den Regen."
        );
    }

    // Fixture: the same tools as above, but a two-page PDF without a running
    // header; a line seen once is not repeated often enough to be removed.
    #[test]
    fn pdf_short_document_keeps_every_line() {
        let text = include_str!("../tests/fixtures/pdf-short.txt");
        assert_eq!(text.matches('\x0C').count(), 2);
        assert_eq!(
            reflow(&drop_page_furniture(text)),
            "EIN KURZER TEXT Die erste Seite enthält nur zwei Sätze. Sie enden hier und sind \
             vollständig.\n\n\
             Die zweite Seite hat ebenfalls kurzen Text. Er endet mit einem Punkt und bleibt \
             stehen."
        );
    }

    #[test]
    fn language_guess_and_front_matter() {
        assert_eq!(
            guess_language("Das ist der Anfang und nicht das Ende."),
            "de"
        );
        assert_eq!(
            guess_language("This is the beginning and not the end of it."),
            "en"
        );
        let imported = Imported {
            title: "Buch: Teil 1".to_owned(),
            language: "de",
            body: "Text.\n".to_owned(),
            note: String::new(),
        };
        let script = crate::script::parse(&imported.script(Some("yan"))).unwrap();
        assert_eq!(script.meta.title.as_deref(), Some("Buch: Teil 1"));
        assert_eq!(script.meta.voice.as_deref(), Some("yan"));
    }

    #[test]
    fn attributes_and_tags() {
        let opf = r#"<package><manifest><item href="a%20b.xhtml" id="c1" media-type="x"/><opf:item id='c2' href='c.xhtml'/></manifest><spine><itemref idref="c2"/><itemref idref="c1"/></spine></package>"#;
        let items: Vec<_> = tags(opf, "item")
            .filter_map(|t| Some((attribute(t, "id")?, attribute(t, "href")?)))
            .collect();
        assert_eq!(
            items,
            [
                ("c1".to_owned(), "a%20b.xhtml".to_owned()),
                ("c2".to_owned(), "c.xhtml".to_owned())
            ]
        );
        let order: Vec<_> = tags(opf, "itemref")
            .filter_map(|t| attribute(t, "idref"))
            .collect();
        assert_eq!(order, ["c2", "c1"]);
        assert_eq!(percent_decode("a%20b.xhtml"), "a b.xhtml");
    }

    #[test]
    fn epub_rejects_wildcards_and_traversal_and_reads_valid_archive() {
        let dir = tempfile::tempdir().unwrap();
        let make_epub = |name: &str, opf: &str| {
            let root = dir.path().join(name);
            std::fs::create_dir_all(root.join("META-INF")).unwrap();
            std::fs::create_dir_all(root.join("OEBPS")).unwrap();
            std::fs::write(
                root.join("META-INF/container.xml"),
                r#"<container><rootfiles><rootfile full-path="OEBPS/content.opf"/></rootfiles></container>"#,
            )
            .unwrap();
            std::fs::write(root.join("OEBPS/content.opf"), opf).unwrap();
            std::fs::write(
                root.join("OEBPS/ch1.xhtml"),
                "<html><body><h1>Kapitel 1</h1><p>Hallo Welt.</p></body></html>",
            )
            .unwrap();
            let epub_path = dir.path().join(format!("{name}.epub"));
            let status = std::process::Command::new("/usr/bin/zip")
                .current_dir(&root)
                .args(["-q", "-r"])
                .arg(&epub_path)
                .args(["META-INF", "OEBPS"])
                .status()
                .unwrap();
            assert!(status.success());
            epub_path
        };

        let valid = make_epub(
            "valid",
            r#"<package><metadata><dc:title>Buch</dc:title></metadata><manifest><item id="c1" href="ch1.xhtml"/></manifest><spine><itemref idref="c1"/></spine></package>"#,
        );
        let imported = import(&valid).unwrap();
        assert_eq!(imported.title, "Buch");
        assert!(imported.body.contains("Hallo Welt."));

        let wildcard = make_epub(
            "wild",
            r#"<package><metadata><dc:title>Wild</dc:title></metadata><manifest><item id="c1" href="*"/></manifest><spine><itemref idref="c1"/></spine></package>"#,
        );
        assert!(import(&wildcard).is_err(), "wildcard href must be rejected");

        let traversal = make_epub(
            "trav",
            r#"<package><metadata><dc:title>Trav</dc:title></metadata><manifest><item id="c1" href="../OEBPS/ch1.xhtml"/></manifest><spine><itemref idref="c1"/></spine></package>"#,
        );
        assert!(
            import(&traversal).is_err(),
            "parent traversal href must be rejected"
        );
    }
}
