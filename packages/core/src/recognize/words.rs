//! Ordered recognition words, evaluated without Python.
use super::offset::Offset;
use crate::{models::*, AppError, Engine, Result};
use fancy_regex::{Regex, RegexBuilder};
use sha2::{Digest, Sha256};

const VERSION: u32 = 1;
const MAX_TEXT: usize = 32768;
fn invalid() -> AppError {
    AppError::new("recognition_words", "Check recognition words: at most 128 lines, 4000 UTF-8 bytes per line and 64 KiB total; use masking, pattern => replacement, or before <> after >> offset.")
}
fn limit() -> AppError {
    AppError::new("recognition_limit", "Recognition exceeds 32768 UTF-8 bytes, 1024 matches per rule or its regular-expression execution limit. Simplify the words or input.")
}
fn regex(pattern: &str) -> Result<Regex> {
    if pattern.len() > 4000 {
        return Err(invalid());
    }
    RegexBuilder::new(pattern)
        .backtrack_limit(100_000)
        .delegate_size_limit(2 * 1024 * 1024)
        .delegate_dfa_size_limit(2 * 1024 * 1024)
        .build()
        .map_err(|_| invalid())
}
enum Part {
    Text(String),
    Index(usize),
}
fn replacement(text: &str, pattern: &Regex) -> Result<Vec<Part>> {
    let mut chars = text.chars().peekable();
    let names: Vec<_> = pattern.capture_names().collect();
    let mut parts = Vec::new();
    let mut literal = String::new();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            literal.push(ch);
            continue;
        }
        let escaped = chars.next().ok_or_else(invalid)?;
        let index = if escaped == 'g' {
            if chars.next() != Some('<') {
                return Err(invalid());
            }
            let mut name = String::new();
            loop {
                match chars.next() {
                    Some('>') => break,
                    Some(v) => name.push(v),
                    None => return Err(invalid()),
                }
            }
            Some(
                name.parse::<usize>()
                    .ok()
                    .or_else(|| names.iter().position(|v| *v == Some(name.as_str())))
                    .ok_or_else(invalid)?,
            )
        } else if ('1'..='9').contains(&escaped) {
            let mut n = escaped.to_string();
            if let Some(digit) = chars.next_if(char::is_ascii_digit) {
                n.push(digit);
            }
            Some(n.parse().map_err(|_| invalid())?)
        } else {
            match escaped {
                '\\' => literal.push('\\'),
                'n' => literal.push('\n'),
                'r' => literal.push('\r'),
                't' => literal.push('\t'),
                v if !v.is_ascii_alphabetic() && !v.is_ascii_digit() => {
                    literal.push('\\');
                    literal.push(v);
                }
                _ => return Err(invalid()),
            }
            None
        };
        if let Some(index) = index {
            if index >= names.len() {
                return Err(invalid());
            }
            if !literal.is_empty() {
                parts.push(Part::Text(std::mem::take(&mut literal)));
            }
            parts.push(Part::Index(index));
        }
    }
    if !literal.is_empty() {
        parts.push(Part::Text(literal));
    }
    Ok(parts)
}
struct Replace {
    pattern: Regex,
    parts: Vec<Part>,
}
impl Replace {
    fn new(pattern: &str, text: &str) -> Result<Self> {
        let pattern = regex(pattern)?;
        let parts = replacement(text, &pattern)?;
        Ok(Self { pattern, parts })
    }
    fn apply(&self, text: &str) -> Result<(String, bool)> {
        let mut result = String::new();
        let mut end = 0;
        let mut matched = false;
        for (i, captures) in self.pattern.captures_iter(text).enumerate() {
            if i >= 1024 {
                return Err(limit());
            }
            let captures = captures.map_err(|_| limit())?;
            let found = captures.get(0).ok_or_else(limit)?;
            result.push_str(&text[end..found.start()]);
            for part in &self.parts {
                match part {
                    Part::Text(v) => result.push_str(v),
                    Part::Index(index) => {
                        if let Some(value) = captures.get(*index) {
                            result.push_str(value.as_str());
                        }
                    }
                }
                if result.len() > MAX_TEXT {
                    return Err(limit());
                }
            }
            end = found.end();
            matched = true;
        }
        result.push_str(&text[end..]);
        if result.len() > MAX_TEXT {
            return Err(limit());
        }
        Ok((result, matched))
    }
}
struct Shift {
    before: Regex,
    after: Regex,
    numbers: Regex,
    offset: Offset,
}
pub(crate) fn chinese_format(number: u32) -> String {
    let digits = ['零', '一', '二', '三', '四', '五', '六', '七', '八', '九'];
    let mut result = String::new();
    if number >= 100 {
        result.push(digits[(number / 100) as usize]);
        result.push('百');
    }
    let (tens, ones) = ((number % 100) / 10, number % 10);
    if number >= 100 && tens == 0 && ones > 0 {
        result.push('零');
    }
    if tens > 0 {
        if tens > 1 || number >= 100 {
            result.push(digits[tens as usize]);
        }
        result.push('十');
    }
    if ones > 0 {
        result.push(digits[ones as usize]);
    }
    result
}
impl Shift {
    fn cross_field(&self, title: &str, description: &str) -> Result<(String, bool)> {
        let combined = format!("{title} {description}");
        if !self.before.is_match(&combined).map_err(|_| limit())?
            || !self.after.is_match(&combined).map_err(|_| limit())?
        {
            return Ok((description.to_owned(), false));
        }
        let mut result = String::new();
        let mut end = 0;
        let mut matched = false;
        for (i, (span, number)) in super::subtitle::tokens(description).into_iter().enumerate() {
            if i >= 1024 {
                return Err(limit());
            }
            let original = &description[span.clone()];
            let shifted = self.offset.evaluate(number)?;
            let replacement = if original.bytes().all(|v| v.is_ascii_digit()) {
                format!(
                    "{shifted:0width$}",
                    width = if original.starts_with('0') {
                        original.len()
                    } else {
                        0
                    }
                )
            } else {
                chinese_format(shifted)
            };
            result.push_str(&description[end..span.start]);
            result.push_str(&replacement);
            end = span.end;
            matched = true;
            if result.len() > MAX_TEXT {
                return Err(limit());
            }
        }
        result.push_str(&description[end..]);
        Ok((result, matched))
    }
    fn new(text: &str) -> Result<Self> {
        let (before, rest) = text.split_once(" <> ").ok_or_else(invalid)?;
        let (after, offset) = rest.split_once(" >> ").ok_or_else(invalid)?;
        Ok(Self {
            before: regex(before.trim())?,
            after: regex(after.trim())?,
            numbers: regex(r"[0-9一二三四五六七八九十百两零〇]+")?,
            offset: Offset::new(offset.trim())?,
        })
    }
    fn apply(&self, text: &str) -> Result<(String, bool)> {
        let mut result = String::new();
        let mut end = 0;
        let mut changed = false;
        for (i, found) in self.numbers.find_iter(text).enumerate() {
            if i >= 1024 {
                return Err(limit());
            }
            let found = found.map_err(|_| limit())?;
            if !self
                .before
                .is_match(&text[..found.start()])
                .map_err(|_| limit())?
                || !self
                    .after
                    .is_match(&text[found.end()..])
                    .map_err(|_| limit())?
            {
                continue;
            }
            let number = super::number(found.as_str()).ok_or_else(invalid)?;
            let shifted = self.offset.evaluate(number)?;
            let replacement = if found.as_str().bytes().all(|v| v.is_ascii_digit()) {
                format!(
                    "{shifted:0width$}",
                    width = if found.as_str().starts_with('0') {
                        found.as_str().len()
                    } else {
                        0
                    }
                )
            } else {
                chinese_format(shifted)
            };
            result.push_str(&text[end..found.start()]);
            result.push_str(&replacement);
            end = found.end();
            changed = true;
            if result.len() > MAX_TEXT {
                return Err(limit());
            }
        }
        result.push_str(&text[end..]);
        if result.len() > MAX_TEXT {
            return Err(limit());
        }
        Ok((result, changed))
    }
}
struct Word {
    line: u32,
    replace: Option<Replace>,
    shift: Option<Shift>,
}
pub struct Words {
    words: Vec<Word>,
    snapshot: RecognitionSnapshot,
    release_groups: Option<super::groups::CustomGroups>,
}
impl Words {
    pub fn new(lines: &[String]) -> Result<Self> {
        Self::with_release_groups(lines, &[])
    }

    pub(crate) fn with_release_groups(lines: &[String], release_groups: &[String]) -> Result<Self> {
        let matcher = super::groups::CustomGroups::compile(release_groups)?;
        if lines.len() > 128 || lines.iter().map(String::len).sum::<usize>() > 65536 {
            return Err(invalid());
        }
        let mut words = Vec::new();
        for (i, line) in lines.iter().enumerate() {
            if line.len() > 4000 || line.contains(['\r', '\n', '\0']) {
                return Err(invalid());
            }
            let text = line.as_str();
            if text.trim().is_empty() || text.trim_start().starts_with('#') {
                continue;
            }
            let parsed = (|| -> Result<Word> {
                let (replace, shift) = if let Some((replace, shift)) = text.split_once(" && ") {
                    let (pattern, replacement) = replace.split_once(" => ").ok_or_else(invalid)?;
                    (
                        Some(Replace::new(pattern.trim(), replacement.trim())?),
                        Some(Shift::new(shift)?),
                    )
                } else if let Some((pattern, replacement)) = text.split_once(" => ") {
                    (Some(Replace::new(pattern, replacement)?), None)
                } else if text.contains(" <> ") && text.contains(" >> ") {
                    (None, Some(Shift::new(text)?))
                } else {
                    (Some(Replace::new(text, "")?), None)
                };
                Ok(Word {
                    line: i as u32 + 1,
                    replace,
                    shift,
                })
            })()
            .map_err(|error| {
                AppError::new(
                    &error.code,
                    format!("Recognition word line {}: {}", i + 1, error.message),
                )
            })?;
            words.push(parsed);
        }
        Ok(Self {
            words,
            release_groups: matcher,
            snapshot: RecognitionSnapshot {
                version: VERSION,
                words: lines.to_vec(),
                release_groups: release_groups.to_vec(),
            },
        })
    }
    pub fn from_snapshot(snapshot: &RecognitionSnapshot) -> Result<Self> {
        if snapshot.version != VERSION {
            return Err(AppError::new(
                "recognition_changed",
                "Recognition rule version changed. Review this task or start a new workflow run.",
            ));
        }
        Self::with_release_groups(&snapshot.words, &snapshot.release_groups)
    }
    pub fn snapshot(&self) -> RecognitionSnapshot {
        self.snapshot.clone()
    }
    pub fn fingerprint(&self) -> Result<String> {
        Ok(hex::encode(Sha256::digest(serde_json::to_vec(
            &self.snapshot,
        )?)))
    }
    pub fn preview(&self, title: &str, description: &str) -> Result<RecognitionPreview> {
        if title.len() + description.len() > MAX_TEXT {
            return Err(limit());
        }
        let mut title = title.to_owned();
        let mut description = description.to_owned();
        let mut applied_lines = Vec::new();
        for word in &self.words {
            let mut applied = false;
            if let Some(replace) = &word.replace {
                (title, applied) = replace.apply(&title)?;
            }
            if let Some(shift) = &word.shift {
                if word.replace.is_none() || applied {
                    let (shifted, matched) = shift.apply(&title)?;
                    title = shifted;
                    if !matched {
                        let (shifted, matched) = shift.apply(&description)?;
                        description = shifted;
                        applied |= matched;
                        if !matched {
                            let (shifted, matched) = shift.cross_field(&title, &description)?;
                            description = shifted;
                            applied |= matched;
                        }
                    } else {
                        applied = true;
                    }
                }
            }
            if title.len() + description.len() > MAX_TEXT {
                return Err(limit());
            }
            if applied {
                applied_lines.push(word.line);
            }
        }
        let mut recognition = super::recognize_with_groups(&title, self.release_groups.as_ref())?;
        if recognition.season_conflict != Some(true)
            && recognition.episodes.is_empty()
            && !description.is_empty()
        {
            let description = super::subtitle::remove_exclusions(&description);
            let subtitle = super::recognize(&description);
            if subtitle.season_conflict == Some(true)
                || matches!((recognition.season, subtitle.season), (Some(title), Some(subtitle)) if title != subtitle)
            {
                recognition.season_conflict = Some(true);
                recognition.season = None;
            } else {
                recognition.season = recognition.season.or(subtitle.season);
                if !subtitle.episodes.is_empty() {
                    recognition.episodes = subtitle.episodes;
                } else if let Some((0, episodes)) =
                    super::chinese_episodes(description.trim_start())
                {
                    recognition.episodes = episodes;
                } else if recognition.season.is_some() {
                    recognition.episodes = super::subtitle::episodes(&description);
                }
            }
        }
        Ok(RecognitionPreview {
            title,
            description,
            applied_lines,
            recognition,
        })
    }
    pub fn recognize(&self, title: &str) -> Result<ReleaseRecognition> {
        Ok(self.preview(title, "")?.recognition)
    }
    pub(crate) fn recognize_release(&self, release: &Release) -> Result<ReleaseRecognition> {
        let mut recognition = self
            .preview(&release.title, &release.description)?
            .recognition;
        recognition.imdb_id = release
            .attributes
            .imdb_id
            .as_ref()
            .filter(|id| crate::search::valid_imdb_id(id))
            .cloned();
        Ok(recognition)
    }
}
impl Engine {
    pub(crate) fn replace_recognition_words(
        &self,
        words: &[String],
        expected: Option<&[String]>,
    ) -> Result<()> {
        Words::new(words)?;
        let _gate = crate::service::lock(&self.intake_config_gate)?;
        self.db.write_once(|tx| {
            let mut settings = tx
                .get::<crate::models::Settings>("settings", "main")?
                .unwrap_or_else(crate::models::Settings::initial);
            if expected.is_some_and(|expected| expected != settings.recognition_words) {
                return Err(AppError::new(
                    "recognition_changed",
                    "Recognition words changed. Reload them before saving.",
                ));
            }
            settings.recognition_words = words.to_vec();
            tx.put("settings", "main", &settings)
        })?;
        self.emit("settings", "Settings saved");
        Ok(())
    }

    pub(crate) fn check_recognition_words(
        &self,
        snapshot: &RecognitionSnapshot,
        custom: &[String],
    ) -> Result<()> {
        if self.recognition_words(custom)?.snapshot() != *snapshot {
            return Err(AppError::new("recognition_changed", "Recognition words changed before submission. Search again or start a new workflow run."));
        }
        Ok(())
    }
    pub(crate) fn pin_workflow_recognition(&self, run: &str) -> Result<Words> {
        let words = self.recognition_words(&[])?;
        let snapshot = words.snapshot();
        self.db.write_once(|tx| {
            if let Some(previous) =
                tx.get::<RecognitionSnapshot>("workflow_recognition_rules", run)?
            {
                if previous != snapshot {
                    return Err(AppError::new(
                        "recognition_changed",
                        "Recognition words changed during this workflow. Start a new run.",
                    ));
                }
            }
            crate::db::write_document(tx, "workflow_recognition_rules", run, &snapshot)?;
            Ok(())
        })?;
        Ok(words)
    }
    pub(crate) fn recognition_words(&self, custom: &[String]) -> Result<Words> {
        let settings = self.settings()?;
        let lines = if custom.is_empty() {
            &settings.recognition_words
        } else {
            custom
        };
        Words::with_release_groups(lines, &settings.custom_release_groups)
    }

    pub(crate) fn save_custom_release_groups(
        &self,
        patterns: &[String],
        expected_revision: Option<&str>,
    ) -> Result<Vec<String>> {
        super::groups::CustomGroups::compile(patterns)?;
        let _gate = crate::service::lock(&self.intake_config_gate)?;
        let previous = self.db.write(|tx| {
            let mut settings = tx
                .get::<Settings>("settings", "main")?
                .unwrap_or_else(Settings::initial);
            crate::db::check_setting_revision(&settings.custom_release_groups, expected_revision)?;
            let previous =
                std::mem::replace(&mut settings.custom_release_groups, patterns.to_vec());
            tx.put("settings", "main", &settings)?;
            Ok(previous)
        })?;
        self.emit("settings", "Settings saved");
        Ok(previous)
    }

    pub fn preview_recognition(
        &self,
        request: &RecognitionPreviewRequest,
    ) -> Result<RecognitionPreview> {
        let settings = self.settings()?;
        let lines = if request.inherit && request.words.is_empty() {
            &settings.recognition_words
        } else {
            &request.words
        };
        let groups = request
            .release_groups
            .as_deref()
            .unwrap_or(&settings.custom_release_groups);
        let words = Words::with_release_groups(lines, groups)?;
        words.preview(&request.title, &request.description)
    }
}
