use std::ffi::OsStr;

use text_policy::{Class, Classes, Counts};

use super::{Check, Detail, Finding, Span, Stage, Status};

fn whitespace(c: char) -> bool {
    Classes::of(c).contains(Class::WhiteSpace)
}

pub(super) const DATE: &str = "2026-12-10";

pub(super) const RULES_VERSION: u32 = 2;

macro_rules! evidence {
    ($($claim:ident => $id:literal),+ $(,)?) => {
        #[derive(Clone, Copy, PartialEq, Eq)]
        pub(super) enum Evidence {
            $($claim),+
        }

        impl Evidence {
            pub(super) fn reference(self) -> &'static str {
                match self {
                    $(Self::$claim => concat!("text-policy/docs/consumers/hacker-news.md#", $id)),+
                }
            }
        }

        #[test]
        fn every_evidence_reference_resolves() {
            let claims = include_str!("../../../docs/consumers/hacker-news.md");
            for claim in [$(Evidence::$claim),+] {
                let id = claim.reference()
                    .strip_prefix("text-policy/docs/consumers/hacker-news.md#")
                    .unwrap_or_default();
                assert!(!id.is_empty(), "invalid reference {}", claim.reference());
                let anchor = format!("<a name=\"{id}\"></a>");
                assert_eq!(
                    claims.lines().filter(|line| *line == anchor).count(),
                    1,
                    "expected one anchor for {id}"
                );
            }
        }
    };
}

evidence! {
    BlankTitle => "hn-blank-title",
    TitleLimit => "hn-title-limit",
    TitleEdgeWhitespace => "hn-title-edge-whitespace",
    TitleCapitalization => "hn-title-capitalization",
    TitleOpeningWords => "hn-title-opening-words",
    TitleNumbers => "hn-title-numbers",
    TitleExclamation => "hn-title-exclamation",
    TitleEnDash => "hn-title-en-dash",
    TitleLiteralPunctuation => "hn-title-literal-punctuation",
    TitleWording => "hn-title-wording",
    TitleSiteSuffix => "hn-title-site-suffix",
    StoryBodyLimit => "hn-story-body-limit",
    StoryBodyLinks => "hn-story-body-links",
    StoryUrlReplacement => "hn-story-url-replacement",
    StoryUrlDuplicate => "hn-story-url-duplicate",
    TitleInvisibleSurvivors => "hn-title-invisible-survivors",
    CommentSequenceSurvivors => "hn-comment-sequence-survivors",
    ZeroWidthSpace => "hn-zero-width-space",
    CommentNbspUnknown => "hn-comment-nbsp-unknown",
    DecomposedCommentAccents => "hn-decomposed-comment-accents",
    RestoredTitleEmoji => "hn-restored-title-emoji",
    ReportedCharacterRemovals => "hn-reported-character-removals",
    CommentSymbolSurvivors => "hn-comment-symbol-survivors",
    CharacterFilterUnknown => "hn-character-filter-unknown",
    HtmlEscapes => "hn-html-escapes",
    HistoricalCr => "hn-historical-cr",
    ParagraphBreaks => "hn-paragraph-breaks",
    HtmlWhitespaceCollapse => "hn-html-whitespace-collapse",
    BodyTrailingWhitespace => "hn-body-trailing-whitespace",
    ItalicBoundaries => "hn-italic-boundaries",
    CodeBlocks => "hn-code-blocks",
    AsteriskEscape => "hn-asterisk-escape",
    Italics => "hn-italics",
    AboutUrls => "hn-about-urls",
    CommentLinks => "hn-comment-links",
    LinkBoundaries => "hn-link-boundaries",
    LinkLabels => "hn-link-labels",
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Outcome {
    Clear,
    RepresentationOnly,
    Attention,
    Unknown,
}

impl Outcome {
    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Clear => "clear",
            Self::RepresentationOnly => "representation_only",
            Self::Attention => "attention",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Surface {
    Title,
    Show,
    Ask,
    Tell,
    Comment,
    About,
    Url,
}

impl Surface {
    pub fn parse(arg: &OsStr) -> Option<Self> {
        match arg.to_str()? {
            "title" => Some(Self::Title),
            "show-body" => Some(Self::Show),
            "ask-body" => Some(Self::Ask),
            "tell-body" => Some(Self::Tell),
            "comment" => Some(Self::Comment),
            "about" => Some(Self::About),
            "url" => Some(Self::Url),
            _ => None,
        }
    }

    pub(super) fn id(self) -> &'static str {
        match self {
            Self::Title => "hn/title",
            Self::Show => "hn/show-body",
            Self::Ask => "hn/ask-body",
            Self::Tell => "hn/tell-body",
            Self::Comment => "hn/comment",
            Self::About => "hn/about",
            Self::Url => "hn/url",
        }
    }

    fn story_body(self) -> bool {
        matches!(self, Self::Show | Self::Ask | Self::Tell)
    }
}

pub(super) fn check(surface: Surface, text: &str, counts: Counts, cap: usize) -> Check {
    let mut hn = Hn {
        surface,
        check: Check::new(cap),
    };
    hn.whole(text, &counts);
    if surface == Surface::Title {
        hn.title(0, text, true, true);
    } else if surface != Surface::Url {
        hn.body(0, text, true, true);
    }
    if surface != Surface::Url {
        hn.characters(0, text);
    }
    hn.check
}

struct Hn {
    surface: Surface,
    check: Check,
}

impl Hn {
    fn finding(
        &mut self,
        rule: &'static str,
        stage: Stage,
        span: Span,
        outcome: Outcome,
        basis: &'static str,
        evidence: Evidence,
        message: impl Into<String>,
    ) {
        let mut finding = Finding::new(rule, stage, Some(span), message);
        finding.detail = Detail::Hn {
            basis,
            evidence,
            outcome,
        };
        self.check.push(finding);
        match outcome {
            Outcome::Attention => self.check.status = Status::Attention,
            Outcome::Unknown if self.check.status == Status::Clear => {
                self.check.status = Status::Unknown;
            }
            _ => {}
        }
    }

    fn whole(&mut self, text: &str, counts: &Counts) {
        let span = 0..text.len();
        if self.surface == Surface::Title {
            if text.trim_matches(whitespace).is_empty() {
                self.finding(
                    "blank_title",
                    Stage::Submission,
                    span.clone(),
                    Outcome::Attention,
                    "historical",
                    Evidence::BlankTitle,
                    "HN has refused blank titles. This input is empty or consists of whitespace.",
                );
            }
            if counts.scalars > 80 {
                self.finding("title_over_80", Stage::Submission, span, Outcome::Attention, "moderator", Evidence::TitleLimit,
                    "The input exceeds the reported 80-character title limit in both counting units.");
            } else if counts.utf16_units > 80 {
                let mut units = 0;
                let first_over = text
                    .char_indices()
                    .find_map(|(offset, c)| {
                        units += c.len_utf16();
                        (units > 80).then_some(offset)
                    })
                    .unwrap_or(text.len());
                self.finding(
                    "title_count_unit_unknown",
                    Stage::Submission,
                    first_over..text.len(),
                    Outcome::Unknown,
                    "unknown",
                    Evidence::TitleLimit,
                    "Only the UTF-16 count exceeds 80. The site's counting unit is unknown.",
                );
            }
        } else if self.surface.story_body()
            && [counts.bytes, counts.scalars, counts.utf16_units]
                .into_iter()
                .any(|count| count >= 3800)
        {
            self.finding("story_body_near_limit", Stage::Submission, span, Outcome::Attention, "user", Evidence::StoryBodyLimit,
                "At least one count reaches the 3,800 warning margin near the reported 4,000-character limit. The site may count generated HTML.");
        } else if self.surface == Surface::Url {
            self.finding("story_url_replacement", Stage::Stored, span.clone(), Outcome::Unknown, "moderator", Evidence::StoryUrlReplacement,
                "A page's declared canonical URL or a redirect may replace the submitted URL, including its query or fragment.");
            self.finding("story_url_duplicate", Stage::Submission, span, Outcome::Unknown, "moderator", Evidence::StoryUrlDuplicate,
                "A prior submission that received significant attention may cause HN to send you to the existing thread.");
        }
    }

    fn title(&mut self, base: usize, text: &str, left: bool, right: bool) {
        let inner = text.trim_matches(whitespace);
        let start = (inner.as_ptr() as usize).saturating_sub(text.as_ptr() as usize);
        let end = start + inner.len();
        if left && start > 0 {
            self.finding(
                "title_outer_space",
                Stage::Stored,
                base..base + start,
                Outcome::Attention,
                "unknown",
                Evidence::TitleEdgeWhitespace,
                "Remove leading whitespace before submitting the title.",
            );
        }
        if right && end < text.len() {
            self.finding(
                "title_outer_space",
                Stage::Stored,
                base + end..base + text.len(),
                Outcome::Attention,
                "unknown",
                Evidence::TitleEdgeWhitespace,
                "Remove trailing whitespace before submitting the title.",
            );
        }
        let mut prefix_len = 0;
        if left {
            let prefix = ["Show HN:", "Ask HN:", "Tell HN:"]
                .into_iter()
                .find(|prefix| inner.starts_with(prefix));
            prefix_len = prefix.map_or(0, str::len);
            let rest = inner.get(prefix_len..).unwrap_or_default();
            let content = rest.trim_start_matches(whitespace);
            let begin = base + start + prefix_len + rest.len() - content.len();
            if let Some(c) = content.chars().next().filter(|c| c.is_lowercase()) {
                self.rewrite(
                    "title_lowercase_initial",
                    begin..begin + c.len_utf8(),
                    Evidence::TitleCapitalization,
                    "HN may capitalize the initial letter.",
                );
            }
            if let Some(word) = content
                .split(|c: char| !c.is_alphanumeric() && !matches!(c, '\'' | '\u{2019}'))
                .next()
            {
                let offset = begin..begin + word.len();
                if ["how", "why", "this", "these", "here's", "here’s"]
                    .iter()
                    .any(|opening| word.eq_ignore_ascii_case(opening))
                {
                    self.rewrite(
                        "title_opening_word",
                        offset,
                        Evidence::TitleOpeningWords,
                        "HN has rewritten titles beginning with this word.",
                    );
                } else if word.as_bytes().first().is_some_and(u8::is_ascii_digit) {
                    self.rewrite(
                        "title_leading_number",
                        offset,
                        Evidence::TitleNumbers,
                        "HN may rewrite or remove a leading number.",
                    );
                }
            }
        }
        for (i, c) in text.char_indices() {
            let span = base + i..base + i + c.len_utf8();
            match c {
                '!' => self.rewrite(
                    "title_exclamation",
                    span,
                    Evidence::TitleExclamation,
                    "HN may remove this exclamation mark.",
                ),
                '-' if i > 0
                    && text.as_bytes().get(i - 1) == Some(&b' ')
                    && text.as_bytes().get(i + 1) == Some(&b' ') =>
                {
                    self.finding(
                        "title_spaced_hyphen",
                        Stage::Stored,
                        span,
                        Outcome::Attention,
                        "observed",
                        Evidence::TitleEnDash,
                        "Stored titles use both spaced hyphens and en dashes. Check this separator after posting.",
                    );
                }
                '<' | '>' | '&' | '"' | '\'' => self.finding(
                    "title_literal_punctuation",
                    Stage::Stored,
                    span,
                    Outcome::Clear,
                    "observed",
                    Evidence::TitleLiteralPunctuation,
                    "Titles store literal punctuation. The page can escape it when rendering HTML.",
                ),
                _ => {}
            }
        }
        let lower = text.to_ascii_lowercase();
        for phrase in ["the man who", "the woman who"] {
            for (i, _) in lower.match_indices(phrase) {
                self.rewrite(
                    "title_definite_article",
                    base + i..base + i + phrase.len(),
                    Evidence::TitleWording,
                    "HN has rewritten titles containing this wording.",
                );
            }
        }
        for (i, word) in tokens(text, |c| !c.is_alphabetic()) {
            if !(left && (start..start + prefix_len).contains(&i))
                && word.chars().count() >= 2
                && word.chars().all(char::is_uppercase)
            {
                self.rewrite(
                    "title_uppercase_word",
                    base + i..base + i + word.len(),
                    Evidence::TitleCapitalization,
                    "HN may change the casing of this word.",
                );
            }
        }
        for (i, number) in tokens(text, |c| !(c.is_ascii_digit() || c == ',')) {
            if let Some((head, tail)) = number.split_once(',')
                && (1..=3).contains(&head.len())
                && tail.split(',').all(|group| group.len() == 3)
            {
                self.rewrite(
                    "title_comma_number",
                    base + i..base + i + number.len(),
                    Evidence::TitleNumbers,
                    "HN may abbreviate a number written with comma grouping.",
                );
            }
        }
        if right && let Some((i, suffix)) = site_suffix(text) {
            self.rewrite(
                "title_site_suffix",
                base + i..base + i + suffix.len(),
                Evidence::TitleSiteSuffix,
                "This resembles a site-name suffix that HN may remove.",
            );
        }
    }

    fn rewrite(
        &mut self,
        rule: &'static str,
        span: Span,
        evidence: Evidence,
        message: &'static str,
    ) {
        self.finding(
            rule,
            Stage::Stored,
            span,
            Outcome::Attention,
            "moderator",
            evidence,
            message,
        );
    }

    fn characters(&mut self, base: usize, text: &str) {
        let mut previous = None;
        for (i, c) in text.char_indices() {
            let old = previous.replace(c);
            let span = base + i..base + i + c.len_utf8();
            let (rule, outcome, basis, evidence, message) = match c {
                ' '..='~' => continue,
                '\n' | '\r' if self.surface != Surface::Title => continue,
                '\u{00a0}' if self.surface == Surface::Title => (
                    "observed_survivor",
                    Outcome::Clear,
                    "observed",
                    Evidence::TitleInvisibleSurvivors,
                    "A 2026 title kept this nonbreaking space.",
                ),
                '\u{00ad}' | '\u{2011}' | '\u{200e}' if self.surface == Surface::Title => (
                    "observed_survivor",
                    Outcome::Clear,
                    "observed",
                    Evidence::TitleInvisibleSurvivors,
                    "A stored title includes this character.",
                ),
                '\u{2013}' if self.surface == Surface::Title => (
                    "observed_survivor",
                    Outcome::Clear,
                    "observed",
                    Evidence::TitleEnDash,
                    "A stored title includes a spaced en dash.",
                ),
                '\u{0301}' | '\u{0302}'
                    if self.surface == Surface::Comment && old.is_some_and(char::is_alphabetic) =>
                {
                    (
                        "comment_decomposed_accent",
                        Outcome::Clear,
                        "observed",
                        Evidence::DecomposedCommentAccents,
                        "Comments from 2025 and 2026 kept decomposed accents. The stored accent can stay separate from its base letter.",
                    )
                }
                '\u{1f926}' | '\u{1f3fc}' if self.surface == Surface::Title => (
                    "title_reported_removal",
                    Outcome::Attention,
                    "user",
                    Evidence::RestoredTitleEmoji,
                    "A user reported this emoji sequence removed from a title in 2025. Its stored form was restored by a moderator.",
                ),
                '\u{2736}' | '\u{2737}' | '\u{262c}' | '\u{2609}' | '\u{2764}' => (
                    "reported_character_removal",
                    Outcome::Attention,
                    "user",
                    Evidence::ReportedCharacterRemovals,
                    "A user report from 2015 to 2018 named this character as removed by HN. Today's behavior on this surface is unknown.",
                ),
                '\u{200d}' | '\u{fe0f}' | '\u{e0020}'..='\u{e007f}' => (
                    "sequence_survival_unknown",
                    Outcome::Unknown,
                    "observed",
                    Evidence::CommentSequenceSurvivors,
                    "Stored comments contain invisible sequence components. Survival on this surface is unknown.",
                ),
                '\u{200b}' => (
                    "survival_unknown",
                    Outcome::Unknown,
                    "user",
                    Evidence::ZeroWidthSpace,
                    "A 2019 user reported a zero-width space becoming a space. Current survival on this surface is unknown.",
                ),
                '\u{00a0}' if self.surface == Surface::Comment => (
                    "survival_unknown",
                    Outcome::Unknown,
                    "unknown",
                    Evidence::CommentNbspUnknown,
                    "Nonbreaking space survived in a title. Its current treatment in comments is unknown.",
                ),
                _ if comment_survivor(c) && self.surface == Surface::Comment => (
                    "observed_survivor",
                    Outcome::Clear,
                    "observed",
                    Evidence::CommentSymbolSurvivors,
                    "This character was stored in a comment dated 2025-12-25.",
                ),
                _ => (
                    "survival_unknown",
                    Outcome::Unknown,
                    "unknown",
                    Evidence::CharacterFilterUnknown,
                    "Check whether this character appears after posting.",
                ),
            };
            self.finding(rule, Stage::Stored, span, outcome, basis, evidence, message);
        }
    }

    fn body(&mut self, base: usize, text: &str, left: bool, right: bool) {
        for (i, c) in text.char_indices() {
            let escaped = match c {
                '/' => "&#x2F;",
                '\'' => "&#x27;",
                '"' => "&quot;",
                '<' => "&lt;",
                '>' => "&gt;",
                '&' => "&amp;",
                _ => continue,
            };
            self.finding("html_escape", Stage::Stored, base + i..base + i + 1, Outcome::RepresentationOnly, "observed", Evidence::HtmlEscapes,
                format!("Stored HTML can encode this character as {escaped}. The browser can still show the same character."));
        }
        let lines = self.lines(base, text, left);
        let trailing = text.trim_end_matches([' ', '\t', '\r', '\n']).len();
        let trailing_outside =
            right && trailing < text.len() && !lines.last().is_some_and(|line| line.code);
        if trailing_outside {
            let start = lines
                .iter()
                .rev()
                .take_while(|line| !line.code)
                .last()
                .map_or(trailing, |line| trailing.max(line.start));
            self.trailing(base + start..base + text.len());
        }
        let mut italics = None;
        let mut index = 0;
        let mut paragraph_end = 0;
        while let Some(line) = lines.get(index) {
            index += 1;
            self.links(base + line.start, line.content, line.code);
            if line.code {
                italics = None;
                continue;
            }
            let next_blank = lines
                .get(index)
                .is_some_and(|line| line.blank && !line.code);
            for (i, _) in line.content.match_indices('\r') {
                self.finding(
                    "body_cr",
                    Stage::Stored,
                    base + line.start + i..base + line.start + i + 1,
                    if line.lf && i + 1 == line.content.len() {
                        Outcome::RepresentationOnly
                    } else {
                        Outcome::Attention
                    },
                    "historical",
                    Evidence::HistoricalCr,
                    "The historical formatter removed carriage returns before formatting.",
                );
            }
            if line.lf && (next_blank || line.blank) && !(trailing_outside && line.end > trailing) {
                if line.start >= paragraph_end {
                    let start = line.end - 1;
                    paragraph_end = lines
                        .iter()
                        .skip(index)
                        .take_while(|next| next.blank && !next.code)
                        .last()
                        .map_or(line.end, |last| last.end);
                    self.finding("paragraph_break", Stage::Stored, base + start..base + paragraph_end, Outcome::Attention, "documented", Evidence::ParagraphBreaks,
                        "A blank-line run outside code can become one paragraph break in stored HTML.");
                }
                if next_blank && !line.blank {
                    let end_content = line.content.trim_end_matches([' ', '\t', '\r']).len();
                    if end_content < line.content.len() {
                        self.trailing(base + line.start + end_content..base + line.end - 1);
                    }
                }
            } else if line.lf && !line.blank && !(trailing_outside && line.end > trailing) {
                self.finding(
                    "single_lf_rendering",
                    Stage::Rendered,
                    base + line.end - 1..base + line.end,
                    Outcome::Attention,
                    "observed",
                    Evidence::HtmlWhitespaceCollapse,
                    "A single LF can survive storage and display as a space in the browser.",
                );
            }
            for (i, spaces) in tokens(line.content, |c| c != ' ') {
                if spaces.len() >= 2 && !(trailing_outside && line.start + i >= trailing) {
                    self.finding("space_run_rendering", Stage::Rendered, base + line.start + i..base + line.start + i + spaces.len(), Outcome::Attention, "observed", Evidence::HtmlWhitespaceCollapse,
                        "A space run outside code can survive storage and collapse to one space in the browser.");
                }
            }
            self.italics(base + line.start, line.content, &mut italics);
        }
        if let Some(open) = italics {
            self.finding("italic_boundary_unknown", Stage::Rendered, open..open + 1, Outcome::Unknown, "unknown", Evidence::ItalicBoundaries,
                "This asterisk has no clear closing partner in this run. The exact italic parser is unknown.");
        }
    }

    fn lines<'a>(&mut self, base: usize, text: &'a str, left: bool) -> Vec<Line<'a>> {
        let mut start = 0;
        let mut paragraph_start = left;
        let mut code = false;
        text.split_inclusive('\n').map(|raw| {
            let content = raw.strip_suffix('\n').unwrap_or(raw);
            let blank = content.chars().all(|c| matches!(c, ' ' | '\t' | '\r'));
            let indent = content.bytes().take_while(|&b| b == b' ').count();
            code &= blank || indent > 0;
            if !code && paragraph_start && !blank && indent >= 2 {
                code = true;
                self.finding("code_indentation", Stage::Rendered, base + start..base + start + indent, Outcome::Attention, "documented", Evidence::CodeBlocks,
                    "Indentation of two spaces or more can start a code block. Observed blocks preserve indentation, blank lines and trailing spaces.");
            }
            let end = start + raw.len();
            let line = Line { start, end, content, blank, code, lf: raw.ends_with('\n') };
            paragraph_start = blank && !code;
            start = end;
            line
        }).collect()
    }

    fn trailing(&mut self, span: Span) {
        self.finding(
            "body_trailing_whitespace",
            Stage::Stored,
            span,
            Outcome::Attention,
            "observed",
            Evidence::BodyTrailingWhitespace,
            "The formatter can remove trailing whitespace outside code.",
        );
    }

    fn italics(&mut self, base: usize, text: &str, open: &mut Option<usize>) {
        let mut chars = text.char_indices().peekable();
        while let Some((i, c)) = chars.next() {
            if c == '\\' && chars.peek().is_some_and(|&(_, c)| c == '*') {
                let _ = chars.next();
                self.finding(
                    "escaped_asterisk",
                    Stage::Stored,
                    base + i..base + i + 2,
                    Outcome::Attention,
                    "documented",
                    Evidence::AsteriskEscape,
                    "The backslash can be removed, leaving a literal asterisk.",
                );
            } else if c == '*' {
                if chars.peek().is_some_and(|&(_, c)| c == '*') {
                    let _ = chars.next();
                    self.finding("double_asterisk", Stage::Stored, base + i..base + i + 2, Outcome::Unknown, "observed", Evidence::ItalicBoundaries, "Double asterisks have survived literally. The exact parser behavior is unknown.");
                } else if let Some(start) = open.take() {
                    self.finding(
                        "italic_pair",
                        Stage::Rendered,
                        start..base + i + 1,
                        Outcome::Attention,
                        "documented",
                        Evidence::Italics,
                        "The text between these asterisks may render in italics.",
                    );
                } else {
                    *open = Some(base + i);
                }
            }
        }
    }

    fn links(&mut self, base: usize, text: &str, code: bool) {
        let mut consumed = 0;
        for (start, _) in text.match_indices("http") {
            if start < consumed {
                continue;
            }
            let tail = text.get(start..).unwrap_or_default();
            let scheme = if tail.starts_with("https://") {
                8
            } else if tail.starts_with("http://") {
                7
            } else {
                continue;
            };
            let end = tail
                .find(|c| whitespace(c) || matches!(c, '<' | '>' | '*'))
                .unwrap_or(tail.len());
            consumed = start + end;
            let candidate = tail.get(..end).unwrap_or_default();
            let span = base + start..base + consumed;
            let (outcome, basis, evidence, message) = if code {
                (
                    Outcome::Clear,
                    "observed",
                    Evidence::CodeBlocks,
                    "URLs inside observed code blocks stayed plain text.",
                )
            } else {
                match self.surface {
                    Surface::Show | Surface::Ask | Surface::Tell => (
                        Outcome::Unknown,
                        "moderator",
                        Evidence::StoryBodyLinks,
                        "URLs in text submissions start as plain text. Moderators can enable links.",
                    ),
                    Surface::About => (
                        Outcome::Clear,
                        "observed",
                        Evidence::AboutUrls,
                        "The about field leaves URLs as plain text.",
                    ),
                    _ => (
                        Outcome::Attention,
                        "documented",
                        Evidence::CommentLinks,
                        "Comments can turn this URL into a clickable link.",
                    ),
                }
            };
            self.finding(
                "http_url",
                Stage::Rendered,
                span.clone(),
                outcome,
                basis,
                evidence,
                message,
            );
            if !code && self.surface != Surface::About {
                if end <= scheme
                    || candidate.contains(['(', ')', '[', ']', '{', '}', '"', '\'', '&'])
                    || candidate.ends_with(['.', ',', ';', ':', '!', '?'])
                {
                    self.finding("url_boundary_unknown", Stage::Rendered, span.clone(), Outcome::Unknown, "unknown", Evidence::LinkBoundaries,
                        "The exact link boundary is unknown for this candidate. HN documents angle brackets as a boundary hint.");
                }
                if candidate.chars().count() > 60 {
                    self.finding("shortened_link_label", Stage::Rendered, span, Outcome::Attention, "observed", Evidence::LinkLabels,
                        "If linked, observed labels show the first 60 characters plus three dots while the link target keeps the full URL.");
                }
            }
        }
    }
}

struct Line<'a> {
    start: usize,
    end: usize,
    content: &'a str,
    blank: bool,
    code: bool,
    lf: bool,
}

fn tokens(text: &str, delimiter: impl FnMut(char) -> bool) -> impl Iterator<Item = (usize, &str)> {
    text.split(delimiter)
        .filter(|word| !word.is_empty())
        .map(|word| {
            (
                (word.as_ptr() as usize).saturating_sub(text.as_ptr() as usize),
                word,
            )
        })
}

fn site_suffix(text: &str) -> Option<(usize, &str)> {
    let (before, separator, after) = [" - ", " – ", " | "]
        .into_iter()
        .filter_map(|separator| {
            let (before, after) = text.rsplit_once(separator)?;
            Some((before, separator, after))
        })
        .max_by_key(|(before, _, _)| before.len())?;
    let suffix = after.trim_end_matches(whitespace);
    let words = suffix.split_ascii_whitespace();
    if [".com", ".org", ".net"]
        .into_iter()
        .any(|ending| suffix.ends_with(ending))
    {
        return Some((before.len() + separator.len(), suffix));
    }
    (words.clone().count() <= 3
        && !suffix.is_empty()
        && words
            .into_iter()
            .all(|word| word.chars().next().is_some_and(char::is_uppercase)))
    .then_some((before.len() + separator.len(), suffix))
}

fn comment_survivor(c: char) -> bool {
    matches!(c as u32,
        0x00A9 | 0x00AE | 0x203C | 0x2049 | 0x2122 | 0x2139 | 0x2194..=0x2199 | 0x21A9 | 0x21AA |
        0x231A | 0x231B | 0x2328 | 0x23CF | 0x24C2 | 0x25AA | 0x25AB | 0x25B6 | 0x25C0 |
        0x25FB..=0x25FE | 0x265F | 0x2660 | 0x2663 | 0x2665 | 0x2666 | 0x2668 | 0x2934 | 0x2935 |
        0x2B05..=0x2B07 | 0x2B1B | 0x2B1C | 0x2B55 | 0x3030 | 0x303D | 0x3297 | 0x3299 | 0x1F7F0)
}
