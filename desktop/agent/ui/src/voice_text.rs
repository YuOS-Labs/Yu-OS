//! Streamed reply text → speakable sentences.
//!
//! Port of Pipecat's `SimpleTextAggregator` + `match_endofsentence`
//! (pipecat/utils/text/simple_text_aggregator.py, pipecat/utils/string.py),
//! using the same sentencex segmenter Pipecat uses.

const LANGUAGE: &str = "en";

const SENTENCE_ENDING_PUNCTUATION: &[char] = &[
    '.', '!', '?', ';', '…', '。', '？', '！', '；', '．', '｡', '।', '॥', '؟', '؛', '۔', '؏', '၊',
    '။', '។', '៕', '།', '༎', '։', '።', '፧', '፨',
];
const LATIN_SENTENCE_ENDING_PUNCTUATION: &[char] = &['.', '!', '?', ';', '…'];
const OPENING_QUOTES: &[char] = &['"', '\'', '“', '‘', '«', '‹', '„', '‟', '「', '『'];

fn is_sentence_end(ch: char) -> bool {
    SENTENCE_ENDING_PUNCTUATION.contains(&ch)
}

fn is_unambiguous_sentence_end(ch: char) -> bool {
    is_sentence_end(ch) && !LATIN_SENTENCE_ENDING_PUNCTUATION.contains(&ch)
}

fn is_word(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Lookahead {
    Idle,
    AwaitingCharacter,
    AwaitingWord,
    InWord,
}

pub struct SentenceAggregator {
    text: String,
    lookahead: Lookahead,
}

impl Default for SentenceAggregator {
    fn default() -> Self {
        Self {
            text: String::new(),
            lookahead: Lookahead::Idle,
        }
    }
}

impl SentenceAggregator {
    pub fn push(&mut self, delta: &str) -> Vec<String> {
        let mut sentences = Vec::new();
        for ch in delta.chars() {
            self.text.push(ch);
            if let Some(sentence) = self.check_sentence_with_lookahead(ch) {
                sentences.push(sentence);
            }
        }
        sentences
    }

    pub fn flush(&mut self) -> Option<String> {
        let text = std::mem::take(&mut self.text);
        self.lookahead = Lookahead::Idle;
        (!text.is_empty()).then(|| text.trim_matches(' ').to_string())
    }

    pub fn reset(&mut self) {
        self.text.clear();
        self.lookahead = Lookahead::Idle;
    }

    fn check_sentence_with_lookahead(&mut self, ch: char) -> Option<String> {
        let is_punctuation = is_sentence_end(ch);
        let mut result = None;
        if self.advance_lookahead(ch, is_punctuation) {
            let candidate = if is_punctuation {
                &self.text[..self.text.len() - ch.len_utf8()]
            } else {
                &self.text[..]
            };
            let end = match_endofsentence(candidate);
            if end > 0 {
                result = Some(self.text[..end].trim_matches(' ').to_string());
                self.text.drain(..end);
                self.lookahead = Lookahead::Idle;
            }
        }
        if is_punctuation {
            self.lookahead = Lookahead::AwaitingCharacter;
        }
        result
    }

    fn advance_lookahead(&mut self, ch: char, is_punctuation: bool) -> bool {
        match self.lookahead {
            Lookahead::Idle => false,
            Lookahead::AwaitingCharacter => {
                if ch.is_whitespace() || is_punctuation {
                    return false;
                }
                let before_marker = &self.text[..self.text.len() - ch.len_utf8()];
                if matches!(ch, '*' | '_')
                    && !before_marker.chars().next_back().is_some_and(char::is_whitespace)
                    && !open_emphasis_runs(before_marker).is_empty()
                {
                    return false;
                }
                self.lookahead = if ch.is_alphanumeric() {
                    Lookahead::InWord
                } else {
                    Lookahead::AwaitingWord
                };
                true
            }
            Lookahead::AwaitingWord => {
                if ch.is_alphanumeric() {
                    self.lookahead = Lookahead::InWord;
                }
                false
            }
            Lookahead::InWord => {
                if ch.is_whitespace() || is_punctuation {
                    self.lookahead = Lookahead::Idle;
                    return true;
                }
                false
            }
        }
    }
}

/// Sentencex spans, with whitespace before a sentence moved onto the next one
/// and trailing whitespace dropped (Pipecat's `_sent_tokenizer`). Returns byte
/// lengths so offsets keep referring to the input.
fn sentence_lengths(text: &str) -> Vec<usize> {
    let mut lengths = Vec::new();
    let mut pending_start = 0;
    let mut offset = 0;
    for span in sentencex::segment(LANGUAGE, text) {
        offset += span.len();
        if !span.trim().is_empty() {
            let sentence = text[pending_start..offset].trim_end();
            lengths.push(sentence.len());
            pending_start += sentence.len();
        }
    }
    lengths
}

/// Blank numbered-list markers ("1. ") so sentencex keeps them with their item.
fn blank_list_markers(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for line in text.split_inclusive('\n') {
        let indent = line.len() - line.trim_start_matches([' ', '\t']).len();
        let rest = &line[indent..];
        let digits = rest.len() - rest.trim_start_matches(|c: char| c.is_ascii_digit()).len();
        let marker = digits > 0
            && rest[digits..].starts_with('.')
            && rest[digits + 1..].starts_with([' ', '\t']);
        if marker {
            out.push_str(&line[..indent]);
            out.extend(std::iter::repeat_n(' ', digits + 1));
            out.push_str(&rest[digits + 1..]);
        } else {
            out.push_str(line);
        }
    }
    out
}

/// Opening-quote run of `(?<!\w)(["'“‘«‹„‟「『]+)[\w.]+\.$` in `sentence`.
fn quoted_word_end(sentence: &str) -> Option<(usize, usize)> {
    let body = sentence.strip_suffix('.')?;
    let word_start = body
        .char_indices()
        .rev()
        .take_while(|(_, c)| is_word(*c) || *c == '.')
        .last()
        .map(|(index, _)| index)?;
    let mut quote_start = body[..word_start]
        .char_indices()
        .rev()
        .take_while(|(_, c)| OPENING_QUOTES.contains(c))
        .last()
        .map(|(index, _)| index)?;
    if body[..quote_start].chars().next_back().is_some_and(is_word) {
        quote_start += body[quote_start..].chars().next()?.len_utf8();
    }
    (quote_start < word_start).then_some((quote_start, word_start))
}

/// Pipecat's `match_endofsentence`: byte offset just past the first complete
/// sentence, or 0.
fn match_endofsentence(text: &str) -> usize {
    let text = text.trim_end();
    if text.is_empty() {
        return 0;
    }
    let mut tokenizer_text = blank_list_markers(text);
    let mut sentences = sentence_lengths(&tokenizer_text);
    if sentences.is_empty() {
        return 0;
    }
    if sentences.len() > 1
        && let Some((start, end)) = quoted_word_end(&tokenizer_text[..sentences[0]])
    {
        tokenizer_text.replace_range(start..end, &" ".repeat(end - start));
        sentences = sentence_lengths(&tokenizer_text);
    }
    if sentences.len() == 1 && sentences[0] == tokenizer_text.len() {
        if text.ends_with(is_sentence_end) {
            return text.len();
        }
        return text
            .char_indices()
            .find(|(_, c)| is_unambiguous_sentence_end(*c))
            .map_or(0, |(index, c)| index + c.len_utf8());
    }
    if sentences.len() > 1 {
        let end = sentences[0];
        if let Some((marker_end, closer_end)) = emphasis_closer(text, end)
            && open_emphasis_runs(&text[..marker_end]).len()
                < open_emphasis_runs(&text[..end]).len()
        {
            return closer_end;
        }
        return end;
    }
    0
}

/// `([*_]+)[punctuation]*(?=\s)` anchored at `start`: (end of markers, end of match).
fn emphasis_closer(text: &str, start: usize) -> Option<(usize, usize)> {
    let rest = &text[start..];
    let markers = rest.len() - rest.trim_start_matches(['*', '_']).len();
    if markers == 0 {
        return None;
    }
    let after = &rest[markers..];
    let punctuation = after.len() - after.trim_start_matches(is_sentence_end).len();
    let end = start + markers + punctuation;
    text[end..]
        .chars()
        .next()
        .is_some_and(char::is_whitespace)
        .then_some((start + markers, end))
}

/// Markdown emphasis runs the text opens and leaves open, outermost first.
fn open_emphasis_runs(text: &str) -> Vec<String> {
    let mut runs: Vec<String> = Vec::new();
    let mut index = 0;
    while index < text.len() {
        let Some(marker) = text[index..].chars().next() else {
            break;
        };
        if !matches!(marker, '*' | '_') {
            index += marker.len_utf8();
            continue;
        }
        let run_len = text[index..].len() - text[index..].trim_start_matches(marker).len();
        let end = index + run_len;
        let before = text[..index].chars().next_back();
        let after = text[end..].chars().next();
        let mut run = &text[index..end];
        if before.is_some_and(|c| !c.is_whitespace()) && !after.is_some_and(char::is_alphanumeric) {
            while let Some(open) = runs.last()
                && run.starts_with(open.as_str())
            {
                run = &run[open.len()..];
                runs.pop();
            }
        }
        if !run.is_empty()
            && after.is_some_and(|c| !c.is_whitespace())
            && !before.is_some_and(char::is_alphanumeric)
        {
            runs.push(run.to_string());
        }
        index = end;
    }
    runs
}
