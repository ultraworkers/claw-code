use std::borrow::Cow;
use std::cell::RefCell;
use std::fmt::Write as FmtWrite;
use std::io::{self, Write};
use std::rc::Rc;

use crossterm::cursor::{MoveToColumn, RestorePosition, SavePosition};
use crossterm::style::{Color, Print, ResetColor, SetForegroundColor, StyledContent, Stylize};
use crossterm::terminal::{Clear, ClearType};
use crossterm::{execute, queue};
use pulldown_cmark::{
    Alignment, BrokenLink, CodeBlockKind, Event, LinkType, Options, Parser, Tag, TagEnd,
};
use syntect::easy::HighlightLines;
use syntect::highlighting::{Theme, ThemeSet};
use syntect::parsing::SyntaxSet;
use syntect::util::{as_24_bit_terminal_escaped, LinesWithEndings};
use unicode_width::UnicodeWidthStr;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ColorTheme {
    heading: Color,
    emphasis: Color,
    strong: Color,
    inline_code: Color,
    link: Color,
    quote: Color,
    table_border: Color,
    code_block_border: Color,
    spinner_active: Color,
    spinner_done: Color,
    spinner_failed: Color,
}

impl Default for ColorTheme {
    fn default() -> Self {
        Self {
            heading: Color::Cyan,
            emphasis: Color::Magenta,
            strong: Color::Yellow,
            inline_code: Color::Green,
            link: Color::Blue,
            quote: Color::DarkGrey,
            table_border: Color::DarkCyan,
            code_block_border: Color::DarkGrey,
            spinner_active: Color::Blue,
            spinner_done: Color::Green,
            spinner_failed: Color::Red,
        }
    }
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Spinner {
    frame_index: usize,
}

impl Spinner {
    const FRAMES: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn tick(
        &mut self,
        label: &str,
        theme: &ColorTheme,
        out: &mut impl Write,
    ) -> io::Result<()> {
        let frame = Self::FRAMES[self.frame_index % Self::FRAMES.len()];
        self.frame_index += 1;
        queue!(
            out,
            SavePosition,
            MoveToColumn(0),
            Clear(ClearType::CurrentLine),
            SetForegroundColor(theme.spinner_active),
            Print(format!("{frame} {label}")),
            ResetColor,
            RestorePosition
        )?;
        out.flush()
    }

    pub fn finish(
        &mut self,
        label: &str,
        theme: &ColorTheme,
        out: &mut impl Write,
    ) -> io::Result<()> {
        self.frame_index = 0;
        execute!(
            out,
            MoveToColumn(0),
            Clear(ClearType::CurrentLine),
            SetForegroundColor(theme.spinner_done),
            Print(format!("✔ {label}\n")),
            ResetColor
        )?;
        out.flush()
    }

    pub fn fail(
        &mut self,
        label: &str,
        theme: &ColorTheme,
        out: &mut impl Write,
    ) -> io::Result<()> {
        self.frame_index = 0;
        execute!(
            out,
            MoveToColumn(0),
            Clear(ClearType::CurrentLine),
            SetForegroundColor(theme.spinner_failed),
            Print(format!("✘ {label}\n")),
            ResetColor
        )?;
        out.flush()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ListKind {
    Unordered,
    Ordered { next_index: u64 },
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ListState {
    kind: ListKind,
    quote_depth: usize,
    loose: bool,
}

#[derive(Debug, Default, Clone, PartialEq)]
struct TableState {
    alignments: Vec<Alignment>,
    headers: Vec<String>,
    rows: Vec<Vec<String>>,
    current_row: Vec<String>,
    current_cell: String,
    in_head: bool,
}

impl TableState {
    fn push_cell(&mut self) {
        // Terminal tab stops depend on the cursor column, unlike our fixed cell widths.
        let cell = self.current_cell.trim().replace('\t', " ");
        self.current_row.push(cell);
        self.current_cell.clear();
    }

    fn finish_row(&mut self) {
        if self.current_row.is_empty() {
            return;
        }
        let row = std::mem::take(&mut self.current_row);
        if self.in_head {
            self.headers = row;
        } else {
            self.rows.push(row);
        }
    }
}

#[derive(Debug, Default, Clone, PartialEq)]
struct RenderState {
    emphasis: usize,
    strong: usize,
    strikethrough: usize,
    heading_level: Option<u8>,
    quote: usize,
    image_depth: usize,
    list_stack: Vec<ListState>,
    link_stack: Vec<LinkState>,
    table: Option<TableState>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct LinkState {
    destination: String,
    pieces: Vec<LinkPiece>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct LinkPiece {
    text: String,
    style: Option<InlineSpanStyle>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct InlineSpanStyle {
    strong: bool,
    emphasis: bool,
    strikethrough: bool,
    heading_level: Option<u8>,
    inline_code: bool,
}

impl RenderState {
    fn inline_style<'a>(&self, text: &'a str) -> StyledContent<&'a str> {
        let mut style = text.stylize();

        if self.strong > 0 {
            style = style.bold();
        }
        if self.emphasis > 0 {
            style = style.italic();
        }
        if self.strikethrough > 0 {
            style = style.crossed_out();
        }
        style
    }

    fn style_text(&self, text: &str, theme: &ColorTheme) -> String {
        let mut style = self.inline_style(text);
        if let Some(level) = self.heading_level {
            style = match level {
                1 => style.bold().with(theme.heading),
                2 => style.bold().white(),
                3 => style.with(Color::Blue),
                _ => style.with(Color::Grey),
            };
        } else if self.strong > 0 {
            style = style.with(theme.strong);
        } else if self.emphasis > 0 {
            style = style.with(theme.emphasis);
        }

        if self.quote > 0 {
            style = style.with(theme.quote);
        }

        format!("{style}")
    }

    fn inline_span_style(&self, inline_code: bool) -> InlineSpanStyle {
        InlineSpanStyle {
            strong: self.strong > 0,
            emphasis: self.emphasis > 0,
            strikethrough: self.strikethrough > 0,
            heading_level: self.heading_level,
            inline_code,
        }
    }

    fn push_link_piece(&mut self, text: &str, style: Option<InlineSpanStyle>) -> bool {
        let Some(link) = self.link_stack.last_mut() else {
            return false;
        };
        link.pieces.push(LinkPiece {
            text: text.to_string(),
            style,
        });
        true
    }

    fn append_raw(&mut self, output: &mut String, text: &str) {
        if !self.push_link_piece(text, None) {
            if let Some(table) = self.table.as_mut() {
                table.current_cell.push_str(text);
            } else {
                output.push_str(text);
            }
        }
    }

    fn append_styled(&mut self, output: &mut String, text: &str, theme: &ColorTheme) {
        let style = self.inline_span_style(false);
        if self.push_link_piece(text, Some(style)) {
            return;
        }
        let styled = self.style_text(text, theme);
        self.append_raw(output, &styled);
    }
}

#[derive(Debug)]
pub struct TerminalRenderer {
    syntax_set: SyntaxSet,
    syntax_theme: Theme,
    color_theme: ColorTheme,
}

impl Default for TerminalRenderer {
    fn default() -> Self {
        let syntax_set = SyntaxSet::load_defaults_newlines();
        let syntax_theme = ThemeSet::load_defaults()
            .themes
            .remove("base16-ocean.dark")
            .unwrap_or_default();
        Self {
            syntax_set,
            syntax_theme,
            color_theme: ColorTheme::default(),
        }
    }
}

impl TerminalRenderer {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn color_theme(&self) -> &ColorTheme {
        &self.color_theme
    }

    #[must_use]
    pub fn render_markdown(&self, markdown: &str) -> String {
        let normalized = normalize_nested_fences(markdown);
        self.render_normalized(&normalized, usize::MAX, &mut String::new())
            .0
    }

    #[allow(clippy::too_many_arguments)]
    fn render_stream_chunk(
        &self,
        markdown: &str,
        nested_fences: &mut NestedFenceState,
        reference_definitions: &str,
        new_reference_definitions: &mut String,
        definition_continuation: bool,
        continue_definition_list: bool,
        definition_list_loose: bool,
    ) -> (
        String,
        bool,
        bool,
        bool,
        usize,
        bool,
        String,
        String,
        Vec<String>,
        bool,
    ) {
        let normalized = normalize_nested_fences_with_state(markdown, nested_fences);
        let normalized =
            if continue_definition_list && definition_list_loose && !definition_continuation {
                separate_loose_definition_list_title(&normalized)
            } else {
                normalized
            };
        let separator = if continue_definition_list && !definition_list_loose {
            "\n"
        } else {
            "\n\n"
        };
        let prefixed = definition_continuation
            .then(|| format!("{STREAM_DEFINITION_TERM}{separator}{normalized}"));
        let content = prefixed.as_deref().unwrap_or(&normalized);
        let mut rendered = if reference_definitions.is_empty() {
            self.render_normalized(content, 0, new_reference_definitions)
        } else {
            let mut combined =
                String::with_capacity(reference_definitions.len() + content.len() + 2);
            combined.push_str(reference_definitions);
            if !combined.ends_with("\n\n") {
                if !combined.ends_with('\n') {
                    combined.push('\n');
                }
                combined.push('\n');
            }
            let prefix_len = combined.len();
            combined.push_str(content);
            self.render_normalized(&combined, prefix_len, new_reference_definitions)
        };
        if definition_continuation {
            if let Some(stripped) = rendered.0.strip_prefix(STREAM_DEFINITION_TERM) {
                rendered.0 = stripped.to_string();
            }
        }
        rendered
    }

    /// Renders `markdown` as continuation text of an open paragraph. A probe
    /// paragraph keeps leading lines that look like link reference definitions
    /// as paragraph content instead of definitions, matching one-shot
    /// rendering where the definition cannot interrupt the open paragraph.
    fn render_paragraph_continuation(
        &self,
        markdown: &str,
        nested_fences: &NestedFenceState,
        reference_definitions: &str,
    ) -> String {
        let mut probe_state = nested_fences.clone();
        let mut source = String::with_capacity(STREAM_PARAGRAPH_PROBE.len() + markdown.len() + 1);
        source.push_str(STREAM_PARAGRAPH_PROBE);
        source.push('\n');
        source.push_str(markdown);
        let mut new_definitions = String::new();
        let (rendered, ..) = self.render_stream_chunk(
            &source,
            &mut probe_state,
            reference_definitions,
            &mut new_definitions,
            false,
            false,
            false,
        );
        let Some(rest) = rendered.strip_prefix(STREAM_PARAGRAPH_PROBE) else {
            return rendered;
        };
        rest.strip_prefix('\n').unwrap_or(rest).to_string()
    }

    fn render_normalized(
        &self,
        normalized: &str,
        reference_prefix_len: usize,
        new_reference_definitions: &mut String,
    ) -> (
        String,
        bool,
        bool,
        bool,
        usize,
        bool,
        String,
        String,
        Vec<String>,
        bool,
    ) {
        let mut output = String::new();
        let mut state = RenderState::default();
        let mut code_language = String::new();
        let mut code_buffer = String::new();
        let mut in_code_block = false;

        // Preserve literal ASCII punctuation in prose, including CLI flags.
        let options = Options::all() & !Options::ENABLE_SMART_PUNCTUATION;
        let unresolved_labels = Rc::new(RefCell::new(Vec::new()));
        let callback_labels = Rc::clone(&unresolved_labels);
        let parser = Parser::new_with_broken_link_callback(
            normalized,
            options,
            Some(move |link: BrokenLink<'_>| {
                if matches!(
                    link.link_type,
                    LinkType::Reference | LinkType::Collapsed | LinkType::Shortcut
                ) {
                    callback_labels
                        .borrow_mut()
                        .push(link.reference.into_string());
                }
                None
            }),
        );
        let mut definition_spans = parser
            .reference_definitions()
            .iter()
            // Footnote definitions can appear in the reference definition
            // table when indented under another definition. Re-emitting their
            // spans at column zero would parse them as visible footnotes.
            .filter(|(label, _)| !label.starts_with('^'))
            .map(|(_, definition)| definition.span.clone())
            .filter(|span| span.start >= reference_prefix_len)
            .collect::<Vec<_>>();
        definition_spans.sort_by_key(|span| span.start);
        for span in definition_spans {
            if let Some(definition) = normalized.get(span) {
                let definition = strip_reference_definition_blockquote_markers(definition);
                new_reference_definitions.push_str(&definition);
                if !definition.ends_with('\n') {
                    new_reference_definitions.push('\n');
                }
            }
        }
        let mut events = parser.into_offset_iter().peekable();
        let mut tag_depth = 0usize;
        let mut verbatim_depth = 0usize;
        let mut table_depth = 0usize;
        let mut last_block_was_paragraph = false;
        let mut last_block_was_definition_list = false;
        let mut last_block_was_paragraph_text = false;
        let mut definition_continuation_newlines = 0usize;
        let mut definition_list_loose_stack: Vec<(bool, Option<usize>)> = Vec::new();
        let mut last_definition_list_loose = false;
        let mut saw_events = false;
        while let Some((event, range)) = events.next() {
            saw_events = true;
            let event = match event {
                Event::Html(html) => {
                    // pulldown-cmark emits multiline HTML blocks line-by-line;
                    // coalesce them so comments spanning lines are stripped.
                    let mut combined = String::from(html);
                    while matches!(events.peek(), Some((Event::Html(_), _))) {
                        if let Some((Event::Html(next), _)) = events.next() {
                            combined.push_str(&next);
                        }
                    }
                    Event::Html(combined.into())
                }
                other => other,
            };
            if tag_depth == 0 {
                match &event {
                    Event::Start(Tag::Paragraph) => {
                        last_block_was_paragraph = true;
                        last_block_was_definition_list = false;
                    }
                    Event::Start(Tag::DefinitionList) => {
                        last_block_was_paragraph = false;
                        last_block_was_definition_list = true;
                    }
                    Event::Start(_) | Event::Rule | Event::Html(_) | Event::InlineHtml(_) => {
                        last_block_was_paragraph = false;
                        last_block_was_definition_list = false;
                    }
                    _ => {}
                }
            }
            match &event {
                // Tracked at every container depth, and through tight list
                // items whose paragraph tags pulldown omits: a chunk that ends
                // with paragraph text leaves the paragraph open, so a link
                // reference definition in the next chunk cannot interrupt it.
                Event::Text(_) | Event::Code(_) | Event::SoftBreak | Event::HardBreak
                    if verbatim_depth == 0 && table_depth == 0 =>
                {
                    last_block_was_paragraph_text = true;
                }
                Event::Start(Tag::CodeBlock(_) | Tag::HtmlBlock) => {
                    verbatim_depth += 1;
                    last_block_was_paragraph_text = false;
                }
                Event::End(TagEnd::CodeBlock | TagEnd::HtmlBlock) => {
                    verbatim_depth = verbatim_depth.saturating_sub(1);
                    last_block_was_paragraph_text = false;
                }
                Event::Start(Tag::Table(_)) => {
                    table_depth += 1;
                    last_block_was_paragraph_text = false;
                }
                Event::End(TagEnd::Table) => {
                    table_depth = table_depth.saturating_sub(1);
                    last_block_was_paragraph_text = false;
                }
                Event::Start(
                    Tag::Heading { .. }
                    | Tag::BlockQuote(_)
                    | Tag::List(_)
                    | Tag::Item
                    | Tag::FootnoteDefinition(_)
                    | Tag::DefinitionList
                    | Tag::DefinitionListTitle
                    | Tag::DefinitionListDefinition
                    | Tag::MetadataBlock(_),
                )
                | Event::Rule
                | Event::Html(_) => last_block_was_paragraph_text = false,
                _ => {}
            }
            match &event {
                Event::Start(_) => tag_depth += 1,
                Event::End(_) => tag_depth = tag_depth.saturating_sub(1),
                _ => {}
            }
            if matches!(event, Event::End(TagEnd::DefinitionList)) {
                definition_continuation_newlines = output
                    .chars()
                    .rev()
                    .take_while(|&character| character == '\n')
                    .count();
            }
            match &event {
                Event::Start(Tag::DefinitionList) => {
                    definition_list_loose_stack.push((false, None));
                }
                Event::End(TagEnd::DefinitionListTitle | TagEnd::DefinitionListDefinition) => {
                    if let Some((_, last_end)) = definition_list_loose_stack.last_mut() {
                        *last_end = Some(range.end);
                    }
                }
                Event::Start(Tag::DefinitionListDefinition) => {
                    if let Some((loose, Some(end))) = definition_list_loose_stack
                        .last_mut()
                        .map(|(loose, last_end)| (&mut *loose, *last_end))
                    {
                        // A blank line before a definition marker makes the list
                        // loose even when the item contains only block children
                        // and emits no paragraph event at this nesting level.
                        if range.start > end
                            && normalized
                                .get(end..range.start)
                                .is_some_and(|gap| gap.contains('\n'))
                        {
                            *loose = true;
                        }
                    }
                }
                Event::Start(Tag::Paragraph) => {
                    for (loose, _) in &mut definition_list_loose_stack {
                        *loose = true;
                    }
                }
                Event::End(TagEnd::DefinitionList) => {
                    if let Some((loose, _)) = definition_list_loose_stack.pop() {
                        if definition_list_loose_stack.is_empty() {
                            last_definition_list_loose = loose;
                        }
                    }
                }
                _ => {}
            }
            self.render_event(
                event,
                &mut state,
                &mut output,
                &mut code_buffer,
                &mut code_language,
                &mut in_code_block,
            );
        }

        let trimmed_len = output.trim_end_matches(is_markdown_whitespace).len();
        let trailing_whitespace = output[trimmed_len..].to_string();
        let empty_output_whitespace = if trimmed_len == 0 {
            output.clone()
        } else {
            String::new()
        };
        let unresolved_reference_labels = unresolved_labels.borrow().clone();
        (
            output[..trimmed_len].to_string(),
            last_block_was_paragraph,
            last_block_was_definition_list,
            last_definition_list_loose,
            definition_continuation_newlines,
            saw_events,
            trailing_whitespace,
            empty_output_whitespace,
            unresolved_reference_labels,
            last_block_was_paragraph_text,
        )
    }

    /// Ensures the output ends with at least `required` newlines.
    /// This is idempotent: calling it multiple times with the same output
    /// will not add extra newlines beyond what is needed.
    /// The function is crucial for streaming rendering where chunks may
    /// split at block boundaries, causing the parser to lose newlines
    /// that normally separate blocks.
    fn ensure_newlines(output: &mut String, required: usize) {
        if output.is_empty() {
            // Don't start with blank lines
            return;
        }

        // Count trailing newlines
        let trailing_newlines = output.chars().rev().take_while(|&c| c == '\n').count();

        // Add newlines if we don't have enough
        if trailing_newlines < required {
            for _ in 0..(required - trailing_newlines) {
                output.push('\n');
            }
        }
    }

    #[must_use]
    pub fn markdown_to_ansi(&self, markdown: &str) -> String {
        self.render_markdown(markdown)
    }

    #[allow(clippy::too_many_lines)]
    fn render_event(
        &self,
        event: Event<'_>,
        state: &mut RenderState,
        output: &mut String,
        code_buffer: &mut String,
        code_language: &mut String,
        in_code_block: &mut bool,
    ) {
        // Tight definitions can start with inline content instead of a paragraph.
        // Wait for content: a definition may instead contain another block quote.
        if state.image_depth > 0 {
            match event {
                Event::Start(Tag::Image { .. }) => state.image_depth += 1,
                Event::End(TagEnd::Image) => state.image_depth -= 1,
                _ => {}
            }
            return;
        }
        let starts_inline_content = match &event {
            Event::Text(_)
            | Event::Code(_)
            | Event::InlineMath(_)
            | Event::DisplayMath(_)
            | Event::FootnoteReference(_)
            | Event::Start(Tag::Link { .. } | Tag::Image { .. }) => true,
            Event::InlineHtml(text) => !strip_html_comments(text).trim().is_empty(),
            _ => false,
        };
        if state.quote > 0
            && !*in_code_block
            && state.table.is_none()
            && (output.is_empty() || output.ends_with('\n'))
            && starts_inline_content
        {
            self.write_quote_markers(output, state.quote);
        }
        match event {
            Event::Start(Tag::Heading { level, .. }) => {
                Self::ensure_newlines(output, 2);
                state.heading_level = Some(level as u8);
                self.write_quote_markers(output, state.quote);
            }
            Event::Start(Tag::DefinitionList) => {
                Self::ensure_newlines(output, 1);
            }
            Event::End(TagEnd::DefinitionListTitle | TagEnd::DefinitionListDefinition) => {
                Self::ensure_newlines(output, 1);
            }
            Event::End(TagEnd::DefinitionList) => {
                Self::ensure_newlines(output, 2);
            }
            Event::End(TagEnd::Paragraph) => {
                // Tight items omit paragraph events. A paragraph in a deeper
                // block quote doesn't tell us anything about the enclosing list.
                if let Some(list) = state.list_stack.last_mut() {
                    list.loose |= list.quote_depth == state.quote;
                }
                output.push_str("\n\n");
            }
            Event::Start(Tag::BlockQuote(..)) => {
                Self::ensure_newlines(output, 1);
                state.quote += 1;
            }
            Event::End(TagEnd::BlockQuote(..)) => {
                state.quote = state.quote.saturating_sub(1);
                Self::ensure_newlines(output, 2);
            }
            Event::End(TagEnd::Heading(..)) => {
                state.heading_level = None;
                Self::ensure_newlines(output, 2);
            }
            Event::End(TagEnd::Item) => {
                let loose = state.list_stack.last().is_some_and(|list| list.loose);
                Self::ensure_newlines(output, if loose { 2 } else { 1 });
            }
            Event::SoftBreak | Event::HardBreak => {
                state.append_raw(output, "\n");
                // Buffered links emit continuation markers when the label is flushed.
                if state.link_stack.is_empty() {
                    self.write_quote_markers(output, state.quote);
                }
            }
            Event::Start(Tag::List(first_item)) => {
                Self::ensure_newlines(output, 1);
                let kind = match first_item {
                    Some(index) => ListKind::Ordered { next_index: index },
                    None => ListKind::Unordered,
                };
                state.list_stack.push(ListState {
                    kind,
                    quote_depth: state.quote,
                    loose: false,
                });
            }
            Event::End(TagEnd::List(..)) => {
                state.list_stack.pop();
                // A nested list's final item already terminated the parent line.
                if state.list_stack.is_empty() {
                    Self::ensure_newlines(output, 2);
                }
            }
            Event::Start(Tag::Item) => {
                self.write_quote_markers(output, state.quote);
                Self::start_item(state, output);
            }
            Event::Start(Tag::CodeBlock(kind)) => {
                Self::ensure_newlines(output, 2);
                *in_code_block = true;
                *code_language = match kind {
                    CodeBlockKind::Indented => String::from("text"),
                    CodeBlockKind::Fenced(lang) => lang.to_string(),
                };
                code_buffer.clear();
                self.write_quote_markers(output, state.quote);
                self.start_code_block(code_language, output);
            }
            Event::End(TagEnd::CodeBlock) => {
                self.finish_code_block(code_buffer, code_language, output, state.quote);
                *in_code_block = false;
                code_language.clear();
                code_buffer.clear();
            }
            Event::Start(Tag::Emphasis) => state.emphasis += 1,
            Event::End(TagEnd::Emphasis) => state.emphasis = state.emphasis.saturating_sub(1),
            Event::Start(Tag::Strong) => state.strong += 1,
            Event::End(TagEnd::Strong) => state.strong = state.strong.saturating_sub(1),
            Event::Start(Tag::Strikethrough) => state.strikethrough += 1,
            Event::End(TagEnd::Strikethrough) => {
                state.strikethrough = state.strikethrough.saturating_sub(1);
            }
            Event::Code(code) => {
                let span = format!("`{code}`");
                let style = state.inline_span_style(true);
                if !state.push_link_piece(&span, Some(style)) {
                    let styled = state.inline_style(&span).with(self.color_theme.inline_code);
                    state.append_raw(output, &styled.to_string());
                }
            }
            Event::Rule => {
                Self::ensure_newlines(output, 1);
                self.write_quote_markers(output, state.quote);
                output.push_str("---\n\n");
            }
            Event::Text(text) => {
                self.push_text(text.as_ref(), state, output, code_buffer, *in_code_block);
            }
            Event::Start(Tag::HtmlBlock) | Event::End(TagEnd::HtmlBlock) => {
                Self::ensure_newlines(output, 2);
            }
            Event::Html(html) => {
                let visible = strip_html_comments(&html);
                let visible = visible.trim_matches('\n');
                if !visible.trim().is_empty() {
                    self.write_block_lines(output, visible, state.quote);
                }
            }
            Event::InlineHtml(text) => {
                let visible = strip_html_comments(&text);
                if !visible.trim().is_empty() {
                    self.append_inline_literal(&visible, state, output);
                }
            }
            Event::InlineMath(text) => {
                self.append_inline_literal(text.as_ref(), state, output);
            }
            Event::DisplayMath(text) => {
                // Block math delimited on its own lines carries the delimiter
                // newlines in its text; they are not paragraph content.
                let text = text.as_ref().trim_matches(['\n', '\r']);
                if !text.is_empty() {
                    self.append_inline_literal(text, state, output);
                }
            }
            Event::FootnoteReference(reference) => {
                let marker = format!("[{reference}]");
                let style = state.inline_span_style(false);
                if !state.push_link_piece(&marker, Some(style)) {
                    state.append_raw(output, &state.inline_style(&marker).to_string());
                }
            }
            Event::TaskListMarker(done) => {
                state.append_raw(output, if done { "[x] " } else { "[ ] " });
            }
            Event::Start(Tag::Link { dest_url, .. }) => {
                state.link_stack.push(LinkState {
                    destination: dest_url.to_string(),
                    pieces: Vec::new(),
                });
            }
            Event::End(TagEnd::Link) => {
                if let Some(link) = state.link_stack.pop() {
                    let bracket_style = state.inline_span_style(false);
                    let rendered = self.render_link(
                        &link.destination,
                        link.pieces,
                        bracket_style,
                        state.quote,
                        state.table.is_some(),
                    );
                    state.append_raw(output, &rendered);
                }
            }
            Event::Start(Tag::Image { dest_url, .. }) => {
                state.image_depth += 1;
                let marker = format!("[image:{dest_url}]");
                let style = state.inline_span_style(false);
                if !state.push_link_piece(&marker, Some(style)) {
                    let styled = state.inline_style(&marker).with(self.color_theme.link);
                    state.append_raw(output, &styled.to_string());
                }
            }
            Event::Start(Tag::Table(alignments)) => {
                Self::ensure_newlines(output, 1);
                state.table = Some(TableState {
                    alignments,
                    ..TableState::default()
                });
            }
            Event::End(TagEnd::Table) => {
                if let Some(table) = state.table.take() {
                    self.write_block_lines(output, &self.render_table(&table), state.quote);
                    output.push_str("\n\n");
                }
            }
            Event::Start(Tag::TableHead) => {
                if let Some(table) = state.table.as_mut() {
                    table.in_head = true;
                }
            }
            Event::End(TagEnd::TableHead) => {
                if let Some(table) = state.table.as_mut() {
                    table.finish_row();
                    table.in_head = false;
                }
            }
            Event::Start(Tag::TableRow) => {
                if let Some(table) = state.table.as_mut() {
                    table.current_row.clear();
                    table.current_cell.clear();
                }
            }
            Event::End(TagEnd::TableRow) => {
                if let Some(table) = state.table.as_mut() {
                    table.finish_row();
                }
            }
            Event::Start(Tag::TableCell) => {
                if let Some(table) = state.table.as_mut() {
                    table.current_cell.clear();
                }
            }
            Event::End(TagEnd::TableCell) => {
                if let Some(table) = state.table.as_mut() {
                    table.push_cell();
                }
            }
            Event::End(TagEnd::Image) => {
                state.image_depth = state.image_depth.saturating_sub(1);
            }
            Event::Start(Tag::Paragraph | Tag::MetadataBlock(..) | _)
            | Event::End(TagEnd::MetadataBlock(..) | _) => {}
        }
    }

    fn append_inline_literal(&self, text: &str, state: &mut RenderState, output: &mut String) {
        let style = state.inline_span_style(false);
        if state.push_link_piece(text, Some(style)) {
            return;
        }
        for line in text.split_inclusive('\n') {
            // Keep resets before newlines so quote markers stay outside the style.
            let content = line.strip_suffix('\n').unwrap_or(line);
            let mut styled = state.inline_style(content).to_string();
            if line.ends_with('\n') {
                styled.push('\n');
            }
            if state.link_stack.is_empty() && state.table.is_none() {
                self.write_block_lines(output, &styled, state.quote);
            } else {
                state.append_raw(output, &styled);
            }
        }
    }

    fn write_quote_markers(&self, output: &mut String, depth: usize) {
        for _ in 0..depth {
            let _ = write!(output, "{}", "│ ".with(self.color_theme.quote));
        }
    }

    fn write_block_lines(&self, output: &mut String, text: &str, depth: usize) {
        if depth == 0 {
            output.push_str(text);
            return;
        }
        for line in text.split_inclusive('\n') {
            if output.is_empty() || output.ends_with('\n') {
                self.write_quote_markers(output, depth);
            }
            output.push_str(line);
        }
    }

    fn render_link(
        &self,
        destination: &str,
        pieces: Vec<LinkPiece>,
        bracket_style: InlineSpanStyle,
        quote: usize,
        in_table: bool,
    ) -> String {
        let mut ordered = Vec::with_capacity(pieces.len() + 2);
        ordered.push(LinkPiece {
            text: "[".to_string(),
            style: Some(bracket_style),
        });
        if pieces.is_empty() {
            ordered.push(LinkPiece {
                text: destination.to_string(),
                style: Some(bracket_style),
            });
        } else {
            ordered.extend(pieces);
        }
        ordered.push(LinkPiece {
            text: format!("]({destination})"),
            style: Some(bracket_style),
        });

        let mut runs: Vec<LinkPiece> = Vec::new();
        for piece in ordered {
            if let Some(last) = runs.last_mut() {
                if last.style == piece.style {
                    last.text.push_str(&piece.text);
                    continue;
                }
            }
            runs.push(piece);
        }

        let mut rendered = String::new();
        for run in runs {
            for (index, line) in run.text.split('\n').enumerate() {
                if index > 0 {
                    rendered.push('\n');
                    // Tables prefix each line after laying out the cells.
                    if !in_table {
                        self.write_quote_markers(&mut rendered, quote);
                    }
                }
                if !line.is_empty() {
                    let _ = write!(rendered, "{}", self.render_link_text(line, run.style));
                }
            }
        }
        rendered
    }

    fn render_link_text(&self, text: &str, style: Option<InlineSpanStyle>) -> String {
        let Some(style) = style else {
            return text.to_string();
        };
        let mut styled = text.stylize();
        if style.strong {
            styled = styled.bold();
        }
        if style.emphasis {
            styled = styled.italic();
        }
        if style.strikethrough {
            styled = styled.crossed_out();
        }
        styled = if style.inline_code {
            styled.with(self.color_theme.inline_code)
        } else if let Some(level) = style.heading_level {
            match level {
                1 => styled.bold().with(self.color_theme.heading),
                2 => styled.bold().white(),
                3 => styled.with(Color::Blue),
                _ => styled.with(Color::Grey),
            }
        } else {
            styled.with(self.color_theme.link)
        };
        format!("{}", styled.underlined())
    }

    fn start_item(state: &mut RenderState, output: &mut String) {
        let depth = state.list_stack.len().saturating_sub(1);
        output.push_str(&"  ".repeat(depth));

        let marker = match state.list_stack.last_mut().map(|list| &mut list.kind) {
            Some(ListKind::Ordered { next_index }) => {
                let value = *next_index;
                *next_index += 1;
                format!("{value}. ")
            }
            _ => "• ".to_string(),
        };
        output.push_str(&marker);
    }

    fn start_code_block(&self, code_language: &str, output: &mut String) {
        let label = if code_language.is_empty() {
            "code".to_string()
        } else {
            code_language.to_string()
        };
        let _ = writeln!(
            output,
            "{}",
            format!("╭─ {label}")
                .bold()
                .with(self.color_theme.code_block_border)
        );
    }

    fn finish_code_block(&self, code_buffer: &str, info: &str, output: &mut String, depth: usize) {
        let language = info.split_whitespace().next().unwrap_or_default();
        let mut highlighted = self.highlight_code(code_buffer, language);
        Self::ensure_newlines(&mut highlighted, 1);
        let _ = write!(
            highlighted,
            "{}",
            "╰─".bold().with(self.color_theme.code_block_border)
        );
        self.write_block_lines(output, &highlighted, depth);
        output.push_str("\n\n");
    }

    fn push_text(
        &self,
        text: &str,
        state: &mut RenderState,
        output: &mut String,
        code_buffer: &mut String,
        in_code_block: bool,
    ) {
        if in_code_block {
            code_buffer.push_str(text);
        } else if text == "\n" {
            // Style resets hide entity newlines from line-start and block-spacing checks.
            state.append_raw(output, text);
        } else {
            state.append_styled(output, text, &self.color_theme);
        }
    }

    fn render_table(&self, table: &TableState) -> String {
        let mut rows = Vec::new();
        if !table.headers.is_empty() {
            rows.push(table.headers.clone());
        }
        rows.extend(table.rows.iter().cloned());

        if rows.is_empty() {
            return String::new();
        }

        let column_count = rows.iter().map(Vec::len).max().unwrap_or(0);
        let widths = (0..column_count)
            .map(|column| {
                rows.iter()
                    .filter_map(|row| row.get(column))
                    .flat_map(|cell| cell.lines())
                    .map(visible_width)
                    .max()
                    .unwrap_or(0)
            })
            .collect::<Vec<_>>();

        let border = format!("{}", "│".with(self.color_theme.table_border));
        let separator = widths
            .iter()
            .map(|width| "─".repeat(*width + 2))
            .collect::<Vec<_>>()
            .join(&format!("{}", "┼".with(self.color_theme.table_border)));
        let separator = format!("{border}{separator}{border}");

        let mut output = String::new();
        if !table.headers.is_empty() {
            output.push_str(&self.render_table_row(
                &table.headers,
                &widths,
                &table.alignments,
                true,
            ));
            output.push('\n');
            output.push_str(&separator);
            if !table.rows.is_empty() {
                output.push('\n');
            }
        }

        for (index, row) in table.rows.iter().enumerate() {
            output.push_str(&self.render_table_row(row, &widths, &table.alignments, false));
            if index + 1 < table.rows.len() {
                output.push('\n');
            }
        }

        output
    }

    fn render_table_row(
        &self,
        row: &[String],
        widths: &[usize],
        alignments: &[Alignment],
        is_header: bool,
    ) -> String {
        let border = format!("{}", "│".with(self.color_theme.table_border));
        let mut line = String::new();
        let mut cells = row
            .iter()
            .map(|cell| cell.lines().peekable())
            .collect::<Vec<_>>();
        loop {
            line.push_str(&border);

            for (index, width) in widths.iter().enumerate() {
                let cell = cells.get_mut(index).and_then(Iterator::next).unwrap_or("");
                let padding = width.saturating_sub(visible_width(cell));
                let left = match alignments.get(index) {
                    Some(Alignment::Right) => padding,
                    Some(Alignment::Center) => padding / 2,
                    _ => 0,
                };
                line.push_str(&" ".repeat(left + 1));
                if is_header {
                    let _ = write!(line, "{}", cell.bold().with(self.color_theme.heading));
                } else {
                    line.push_str(cell);
                }
                line.push_str(&" ".repeat(padding - left + 1));
                line.push_str(&border);
            }
            if !cells.iter_mut().any(|cell| cell.peek().is_some()) {
                break;
            }
            line.push('\n');
        }

        line
    }

    #[must_use]
    pub fn highlight_code(&self, code: &str, language: &str) -> String {
        let syntax = self
            .syntax_set
            .find_syntax_by_token(language)
            .unwrap_or_else(|| self.syntax_set.find_syntax_plain_text());
        let mut syntax_highlighter = HighlightLines::new(syntax, &self.syntax_theme);
        let mut colored_output = String::new();

        for line in LinesWithEndings::from(code) {
            match syntax_highlighter.highlight_line(line, &self.syntax_set) {
                Ok(ranges) => {
                    let escaped = as_24_bit_terminal_escaped(&ranges[..], false);
                    colored_output.push_str(&apply_code_block_background(&escaped));
                }
                Err(_) => colored_output.push_str(&apply_code_block_background(line)),
            }
        }

        colored_output
    }

    pub fn stream_markdown(&self, markdown: &str, out: &mut impl Write) -> io::Result<()> {
        let rendered_markdown = self.markdown_to_ansi(markdown);
        write!(out, "{rendered_markdown}")?;
        if !rendered_markdown.ends_with('\n') {
            writeln!(out)?;
        }
        out.flush()
    }
}

const STREAM_DEFINITION_TERM: &str = "stream-definition-term";
// Probe paragraph used to render a streamed chunk that continues an open
// paragraph: without it, leading lines that look like link reference
// definitions would be parsed as definitions and dropped.
const STREAM_PARAGRAPH_PROBE: &str = "stream-paragraph-probe";
const MAX_DEFERRED_BYTES: usize = 2048;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MarkdownStreamState {
    pending: String,
    reference_definitions: String,
    // Rendering trims trailing whitespace. Restore the blank line only when
    // another block arrives, not at the end of the response.
    needs_separator: bool,
    // Trailing markdown whitespace of the last rendered chunk is also
    // deferred until a following block arrives; at EOF one-shot rendering
    // trims it. Keeping the exact whitespace preserves blank lines whose
    // content is only horizontal whitespace.
    pending_whitespace: String,
    // Whitespace-only output (for example an empty paragraph left behind by
    // a reference definition) becomes a leading blank line when another block
    // follows, but is trimmed at EOF.
    pending_leading_whitespace: String,
    last_block_was_paragraph: bool,
    // The last top-level block was a definition list, so a following
    // definition marker continues that list even after a code block or other
    // nested block ended the previous chunk.
    last_block_was_definition_list: bool,
    // The last definition list wrapped its definitions in paragraphs (loose),
    // so continuation definitions keep that paragraph spacing.
    last_definition_list_loose: bool,
    // Newlines that ended the last definition item before the stream wrapper
    // closed the definition list. The next definition item reuses this
    // spacing instead of a full block separator.
    definition_continuation_newlines: usize,
    // An unresolved reference link may be resolved by a definition in a later
    // chunk. Hold the chunk briefly, then release it if no definition arrives.
    deferred: bool,
    deferred_labels: Vec<String>,
    // Labels abandoned by a forced release. Their buffer is only still
    // pending because a newer unresolved reference deferred it; they must not
    // keep blocking that buffer when newer references resolve. A release
    // triggered by new content only abandons labels seen once in the released
    // chunk unless pending content still suggests a definition may follow;
    // repeated labels stay deferred until a definition arrives or the buffer
    // hits MAX_DEFERRED_BYTES.
    released_labels: Vec<String>,
    // Length of `pending` already rendered when resolution was deferred. A
    // forced release waits until a complete non-blank block after this prefix
    // arrives so a definition in the following block still resolves the
    // reference. Unrendered trailing context stays inside the checked region
    // so an open fence or container still supplies its block context.
    deferred_len: usize,
    // The last streamed chunk ended with paragraph text and no blank line, so
    // a following line that looks like a link reference definition is
    // paragraph continuation text: a definition cannot interrupt a paragraph.
    paragraph_open_at_end: bool,
    nested_fences: NestedFenceState,
}

fn leading_horizontal_whitespace(whitespace: &str) -> &str {
    let end = whitespace
        .char_indices()
        .find(|&(_, ch)| matches!(ch, '\n' | '\r'))
        .map_or(whitespace.len(), |(index, _)| index);
    &whitespace[..end]
}

fn restore_block_separator_whitespace(whitespace: &str) -> String {
    let newlines = whitespace.chars().filter(|&ch| ch == '\n').count();
    let mut restored = whitespace.to_string();
    for _ in newlines..2 {
        restored.push('\n');
    }
    restored
}

/// Returns whether the last line of a line-terminated chunk is blank.
fn ends_with_blank_line(markdown: &str) -> bool {
    markdown
        .strip_suffix('\n')
        .and_then(|trimmed| trimmed.rsplit('\n').next())
        .is_some_and(is_markdown_blank)
}

/// Returns whether `markdown` is a chunk of link reference definitions that
/// renders nothing on its own. A blank first line, a blank-only chunk, or any
/// visible block makes this `false`.
fn is_reference_definition_chunk(markdown: &str) -> bool {
    let first_line = markdown.split('\n').next().unwrap_or_default();
    if is_markdown_blank(first_line) {
        return false;
    }
    let options = Options::all() & !Options::ENABLE_SMART_PUNCTUATION;
    let mut parser = Parser::new_ext(markdown, options);
    if parser.reference_definitions().iter().next().is_none() {
        return false;
    }
    parser.next().is_none()
}

/// A link reference definition inside a blockquote keeps the blockquote
/// markers on its continuation lines in the parser's source span. Re-emitting
/// the span at column zero without those markers would stop parsing it as a
/// definition when it is prepended to a later streamed chunk.
fn strip_reference_definition_blockquote_markers(definition: &str) -> String {
    let stripped = strip_reference_definition_blockquote_markers_with_container(definition, 0);
    if is_reference_definition_chunk(&definition_with_trailing_newline(&stripped)) {
        return stripped;
    }
    let max_indent = definition
        .lines()
        .skip(1)
        .map(|line| {
            let mut column = 0usize;
            for ch in line.chars() {
                match ch {
                    ' ' => column += 1,
                    '\t' => column += 4 - column % 4,
                    _ => break,
                }
            }
            column
        })
        .max()
        .unwrap_or(0);
    for container_indent in 1..=max_indent {
        let candidate = strip_reference_definition_blockquote_markers_with_container(
            definition,
            container_indent,
        );
        if candidate != stripped
            && is_reference_definition_chunk(&definition_with_trailing_newline(&candidate))
        {
            return candidate;
        }
    }
    stripped
}

fn definition_with_trailing_newline(definition: &str) -> String {
    if definition.ends_with('\n') {
        definition.to_string()
    } else {
        let mut with_newline = String::with_capacity(definition.len() + 1);
        with_newline.push_str(definition);
        with_newline.push('\n');
        with_newline
    }
}

fn strip_reference_definition_blockquote_markers_with_container(
    definition: &str,
    container_indent: usize,
) -> String {
    let mut stripped = String::with_capacity(definition.len());
    for (index, line) in definition.split_inclusive('\n').enumerate() {
        if index > 0 {
            // The definition span comes from inside an original blockquote,
            // so its continuation lines continue that open quote; a leading
            // tab that crosses the three-column boundary still introduces a
            // `>` marker there. The span can also be inside an open list
            // container, whose content indent precedes the quote marker.
            let (depth, rest, _) =
                strip_blockquote_markers_with_column_and_open_depth_and_container(
                    line,
                    usize::MAX,
                    1,
                    container_indent,
                );
            if depth > 0 {
                stripped.push_str(rest);
                continue;
            }
        }
        stripped.push_str(line);
    }
    stripped
}

/// Returns whether the first block of `markdown` is a run of link reference
/// definitions. A definition can only be the leading block: once visible
/// content starts, a later definition-like line is ordinary text. Definitions
/// end within three lines (label, destination, title), so the scan is bounded.
fn starts_with_reference_definition_block(markdown: &str) -> bool {
    let mut end = 0usize;
    for line in markdown.split_inclusive('\n').take(3) {
        if !line.ends_with('\n') {
            break;
        }
        end += line.len();
        if is_reference_definition_chunk(&markdown[..end]) {
            return true;
        }
    }
    false
}

/// Returns `markdown` with any leading block of link reference definitions
/// removed. Definitions render nothing, so a later definition item still
/// continues a definition list opened by the previous paragraph in one-shot
/// rendering.
fn strip_leading_reference_definitions(markdown: &str) -> &str {
    let mut rest = markdown;
    loop {
        let blank_len = rest
            .split_inclusive('\n')
            .take_while(|line| {
                let content = line
                    .strip_suffix('\n')
                    .unwrap_or(line)
                    .trim_end_matches('\r');
                line.ends_with('\n') && is_markdown_blank(content)
            })
            .map(str::len)
            .sum::<usize>();
        rest = &rest[blank_len..];
        let mut end = 0usize;
        let mut definition_len = 0usize;
        for line in rest.split_inclusive('\n') {
            if !line.ends_with('\n') {
                break;
            }
            end += line.len();
            if is_reference_definition_chunk(&rest[..end]) {
                definition_len = end;
            }
        }
        if definition_len == 0 {
            return rest;
        }
        rest = &rest[definition_len..];
    }
}

impl MarkdownStreamState {
    fn matching_definition_boundary(&self, markdown: &str) -> Option<usize> {
        let options = Options::all() & !Options::ENABLE_SMART_PUNCTUATION;
        let parser = Parser::new_ext(markdown, options);
        let definitions = parser.reference_definitions();
        let mut boundary: Option<usize> = None;
        for label in &self.deferred_labels {
            let Some(definition) = definitions.get(label) else {
                continue;
            };
            let span_end = definition.span.end.min(markdown.len());
            let line_end = if markdown[..span_end].ends_with('\n') || span_end == markdown.len() {
                span_end
            } else {
                let Some(offset) = markdown[span_end..].find('\n') else {
                    continue;
                };
                span_end + offset + 1
            };
            // A definition can share a paragraph block with the following
            // lines, so splitting right after it can reparse indented
            // continuation lines as code blocks. Only end the chunk at a
            // safe boundary at or after the definition, scanning from the
            // start so container state stays accurate.
            let block_end = find_stream_safe_boundary_from_with_fences(
                markdown,
                None,
                line_end,
                &self.nested_fences,
            )
            .unwrap_or(markdown.len());
            boundary = Some(boundary.map_or(block_end, |current| current.max(block_end)));
        }
        boundary
    }

    fn starts_definition_continuation(&self, markdown: &str) -> bool {
        (self.last_block_was_paragraph || self.last_block_was_definition_list)
            && strip_leading_reference_definitions(markdown)
                .lines()
                .find(|line| !is_markdown_blank(line))
                .is_some_and(|line| definition_item_content_indent(line).is_some())
    }

    fn matching_deferred_definition_line<'a>(&self, line: &'a str) -> Option<&'a str> {
        let mut rest = line.trim_end_matches('\r').trim_start();
        // A definition-like line may sit inside a blockquote or list
        // container; the label is still plausible definition evidence.
        loop {
            let (quote_depth, after_quote) = strip_blockquote_markers(rest, usize::MAX);
            let after_quote = after_quote.trim_start();
            if quote_depth > 0 {
                rest = after_quote;
                continue;
            }
            if let Some((_, _, content)) = list_item_content(after_quote) {
                rest = content.trim_start();
                continue;
            }
            rest = after_quote;
            break;
        }
        let after_open = rest.strip_prefix('[')?;
        let (label, after_close) = after_open.split_once("]:")?;
        self.deferred_definition_label_matches(label)
            .then_some(after_close)
    }

    fn deferred_definition_label_matches(&self, label: &str) -> bool {
        if label.is_empty() {
            return false;
        }
        let synthetic = format!("[{label}]: x\n");
        let options = Options::all() & !Options::ENABLE_SMART_PUNCTUATION;
        let parser = Parser::new_ext(&synthetic, options);
        let definitions = parser.reference_definitions();
        self.deferred_labels
            .iter()
            .any(|deferred| definitions.get(deferred).is_some())
    }

    fn ends_with_deferred_definition_opener(&self, markdown: &str) -> bool {
        let Some(last_line) = markdown
            .strip_suffix('\n')
            .and_then(|trimmed| trimmed.rsplit('\n').next())
        else {
            return false;
        };
        self.matching_deferred_definition_line(last_line)
            .is_some_and(is_markdown_blank)
    }

    fn contains_deferred_definition_line(&self, markdown: &str) -> bool {
        markdown.lines().any(|line| {
            self.matching_deferred_definition_line(line).is_some()
                || self.line_contains_deferred_definition_evidence(line)
        })
    }

    /// Returns whether the already-deferred prefix contains a blockquote line.
    /// A quoted reference can still be defined by a hidden definition inside a
    /// later blockquote, so ordinary content after the quoted chunk must not
    /// force its release.
    fn deferred_prefix_contains_blockquote(&self) -> bool {
        self.pending[..self.deferred_len.min(self.pending.len())]
            .lines()
            .any(|line| strip_blockquote_markers(line, usize::MAX).0 > 0)
    }

    /// Returns whether `line` contains a definition-like `[label]:` for a
    /// deferred label anywhere after inline text. Such text is not a valid
    /// definition in the current chunk, but it still suggests the deferred
    /// label may be defined later in the stream.
    fn line_contains_deferred_definition_evidence(&self, line: &str) -> bool {
        let line = line.trim_end_matches('\r');
        line.match_indices('[').any(|(start, _)| {
            let Some((label, _)) = line[start + 1..].split_once("]:") else {
                return false;
            };
            self.deferred_definition_label_matches(label)
        })
    }

    /// Returns whether `markdown` uses a deferred reference label again. A
    /// repeated reference may still be resolved by a definition later in the
    /// stream, so releasing the earlier use now would leave the two uses out
    /// of sync with one-shot rendering.
    fn contains_deferred_reference(&self, markdown: &str) -> bool {
        if self.deferred_labels.is_empty() {
            return false;
        }
        let options = Options::all() & !Options::ENABLE_SMART_PUNCTUATION;
        let labels = Rc::new(RefCell::new(Vec::new()));
        let callback_labels = Rc::clone(&labels);
        let parser = Parser::new_with_broken_link_callback(
            markdown,
            options,
            Some(move |link: BrokenLink<'_>| {
                if matches!(
                    link.link_type,
                    LinkType::Reference | LinkType::Collapsed | LinkType::Shortcut
                ) {
                    callback_labels
                        .borrow_mut()
                        .push(link.reference.into_string());
                }
                None
            }),
        );
        for _ in parser {}
        let found = labels
            .borrow()
            .iter()
            .any(|label| self.deferred_definition_label_matches(label));
        found
    }

    /// Returns deferred labels used by an explicit reference (`[text][label]`
    /// or `[label][]`) in `markdown`. An explicit reference may still be
    /// resolved by a definition later in the stream even after an intervening
    /// block, so releasing it as one-off bracket text would make later uses
    /// diverge from one-shot rendering.
    fn explicit_deferred_reference_labels(&self, markdown: &str) -> Vec<String> {
        if self.deferred_labels.is_empty() {
            return Vec::new();
        }
        let options = Options::all() & !Options::ENABLE_SMART_PUNCTUATION;
        let labels = Rc::new(RefCell::new(Vec::new()));
        let callback_labels = Rc::clone(&labels);
        let parser = Parser::new_with_broken_link_callback(
            markdown,
            options,
            Some(move |link: BrokenLink<'_>| {
                if matches!(link.link_type, LinkType::Reference | LinkType::Collapsed) {
                    callback_labels
                        .borrow_mut()
                        .push(link.reference.into_string());
                }
                None
            }),
        );
        for _ in parser {}
        let found: Vec<String> = labels
            .borrow()
            .iter()
            .filter(|label| self.deferred_definition_label_matches(label))
            .cloned()
            .collect();
        found
    }

    #[must_use]
    pub fn push(&mut self, renderer: &TerminalRenderer, delta: &str) -> Option<String> {
        self.pending.push_str(delta);
        let mut forced_release = false;
        // A size-limit release abandons every deferred label; a release
        // triggered by content only abandons labels without definition
        // evidence that appear once.
        let mut release_all_labels = false;
        let mut deferred_split = None;
        if self.deferred {
            let seed_term = self.last_block_was_paragraph.then_some(0);
            let safe_boundary = find_stream_safe_boundary_with_term_and_fences(
                &self.pending,
                seed_term,
                &self.nested_fences,
            );
            if let Some(boundary) = self.matching_definition_boundary(&self.pending) {
                if boundary < self.pending.len() || self.pending.len() >= MAX_DEFERRED_BYTES {
                    deferred_split = Some(boundary.max(safe_boundary.unwrap_or(0)));
                } else {
                    // A definition at the tail of the pending buffer may still
                    // receive a title continuation on the next line.
                    return None;
                }
            } else if self.pending.len() >= MAX_DEFERRED_BYTES {
                forced_release = true;
                release_all_labels = true;
            } else if !self.ends_with_deferred_definition_opener(&self.pending)
                && !self.contains_deferred_definition_line(&self.pending)
                && !self.deferred_prefix_contains_blockquote()
                && !is_only_blank_or_thematic_break(delta)
                && safe_boundary.is_some_and(|boundary| {
                    boundary > self.deferred_len
                        && !is_only_blank_thematic_break_fence_quote_or_list_blocks(
                            &self.pending[self.deferred_len..boundary],
                        )
                        // A trailing uncommitted block (for example indented
                        // code) may still be followed by a definition, so hold
                        // the release until that block completes. Likewise, a
                        // buffer ending exactly at a complete block may still
                        // receive a definition in the next chunk.
                        && !is_only_blank_thematic_break_fence_quote_or_list_blocks(
                            &self.pending[boundary..],
                        )
                        && !self.contains_deferred_reference(&self.pending[boundary..])
                        // An unfinished trailing block (for example a
                        // paragraph or list item that has not been closed by
                        // a blank line) may still receive a blank line and a
                        // definition in the next chunk, so wait for that block
                        // to complete before releasing.
                        && (ends_with_blank_line(&self.pending[..boundary])
                            || ends_with_blank_line(&self.pending[boundary..])
                            || self.pending[boundary..].trim().is_empty())
                })
            {
                // New non-blank content arrived with no definition-like line
                // pending, so a later definition is no longer expected for
                // ordinary bracket text.
                forced_release = true;
            } else {
                return None;
            }
            if !forced_release {
                self.deferred_labels.clear();
            }
            self.deferred = false;
            self.deferred_len = 0;
        }
        let split = deferred_split.or_else(|| {
            find_stream_safe_boundary_with_term_and_fences(
                &self.pending,
                self.last_block_was_paragraph.then_some(0),
                &self.nested_fences,
            )
        })?;
        let ready = self.pending[..split].to_string();
        self.pending.drain(..split);
        let ends_with_blank = ends_with_blank_line(&ready);
        if self.paragraph_open_at_end && starts_with_reference_definition_block(&ready) {
            let mut rendered = renderer.render_paragraph_continuation(
                &ready,
                &self.nested_fences,
                &self.reference_definitions,
            );
            if self.needs_separator {
                rendered.insert(0, '\n');
            }
            self.pending_whitespace.clear();
            self.pending_leading_whitespace.clear();
            self.released_labels.clear();
            self.needs_separator = !rendered.ends_with('\n');
            return Some(rendered);
        }

        let definition_continuation = self.starts_definition_continuation(&ready);
        let continue_definition_list = self.last_block_was_definition_list;
        let definition_list_loose = self.last_definition_list_loose;
        let mut new_definitions = String::new();
        let mut nested_fences = self.nested_fences.clone();
        let (
            mut rendered,
            ends_with_paragraph,
            ends_with_definition_list,
            ends_with_definition_list_loose,
            continuation_newlines,
            saw_events,
            trailing_whitespace,
            empty_output_whitespace,
            unresolved_references,
            ends_with_paragraph_text,
        ) = renderer.render_stream_chunk(
            &ready,
            &mut nested_fences,
            &self.reference_definitions,
            &mut new_definitions,
            definition_continuation,
            continue_definition_list,
            definition_list_loose,
        );
        if forced_release {
            if release_all_labels {
                self.released_labels.append(&mut self.deferred_labels);
            } else {
                // Keep labels that still have pending definition evidence or
                // occur more than once; abandon one-off ordinary bracket text
                // so later streamed output is not stalled.
                let explicit_labels = self.explicit_deferred_reference_labels(&ready);
                for label in std::mem::take(&mut self.deferred_labels) {
                    let occurrences = unresolved_references
                        .iter()
                        .filter(|unresolved| **unresolved == label)
                        .count();
                    if occurrences <= 1 && !explicit_labels.contains(&label) {
                        self.released_labels.push(label);
                    }
                }
            }
        }
        let still_unresolved = unresolved_references
            .into_iter()
            .filter(|label| {
                !self
                    .released_labels
                    .iter()
                    .any(|released| released == label)
            })
            .collect::<Vec<_>>();
        if !still_unresolved.is_empty() {
            self.pending.insert_str(0, &ready);
            self.deferred = true;
            self.deferred_labels = still_unresolved;
            // Keep the unrendered remainder inside the deferred region so a
            // fence or container opened there supplies context when later
            // chunks are checked for a forced release.
            self.deferred_len = split;
            return None;
        }
        self.released_labels.clear();
        self.nested_fences = nested_fences;
        self.reference_definitions.push_str(&new_definitions);
        self.paragraph_open_at_end = ends_with_paragraph_text && !ends_with_blank;
        if rendered.is_empty() {
            // Hidden blocks (comments, empty blockquotes) still end the
            // previous paragraph; blank lines and reference definitions emit
            // no events and keep loose definition-list continuations open.
            if saw_events {
                self.last_block_was_paragraph = ends_with_paragraph;
                self.last_block_was_definition_list = ends_with_definition_list;
                self.last_definition_list_loose =
                    ends_with_definition_list && ends_with_definition_list_loose;
                self.definition_continuation_newlines = if ends_with_definition_list {
                    continuation_newlines
                } else {
                    0
                };
            }
            let leading_whitespace = leading_horizontal_whitespace(&trailing_whitespace);
            if !leading_whitespace.is_empty() {
                self.pending_whitespace.push_str(&trailing_whitespace);
                self.needs_separator = true;
            }
            if !empty_output_whitespace.is_empty() && leading_whitespace.is_empty() {
                self.pending_leading_whitespace
                    .push_str(&empty_output_whitespace);
            }
            return Some(rendered);
        }
        let deferred_leading = std::mem::take(&mut self.pending_leading_whitespace);
        let deferred_whitespace = std::mem::take(&mut self.pending_whitespace);
        let mut prefix = String::new();
        if self.needs_separator && !definition_continuation {
            prefix.push_str(&restore_block_separator_whitespace(&deferred_whitespace));
        } else {
            prefix.push_str(leading_horizontal_whitespace(&deferred_whitespace));
            if self.needs_separator && self.last_block_was_definition_list {
                let rendered_newlines = rendered.bytes().take_while(|&byte| byte == b'\n').count();
                prefix.push_str(
                    &"\n".repeat(
                        self.definition_continuation_newlines
                            .saturating_sub(rendered_newlines),
                    ),
                );
            }
        }
        prefix.push_str(&deferred_leading);
        rendered.insert_str(0, &prefix);
        self.pending_whitespace = trailing_whitespace;
        self.needs_separator = !rendered.ends_with('\n');
        self.last_block_was_paragraph = ends_with_paragraph;
        self.last_block_was_definition_list = ends_with_definition_list;
        self.last_definition_list_loose =
            ends_with_definition_list && ends_with_definition_list_loose;
        self.definition_continuation_newlines = if ends_with_definition_list {
            continuation_newlines
        } else {
            0
        };
        Some(rendered)
    }

    #[must_use]
    pub fn flush(&mut self, renderer: &TerminalRenderer) -> Option<String> {
        self.deferred = false;
        self.deferred_labels.clear();
        self.released_labels.clear();
        self.deferred_len = 0;
        if self.pending.chars().all(is_markdown_whitespace) {
            self.pending.clear();
            self.pending_whitespace.clear();
            self.pending_leading_whitespace.clear();
            None
        } else {
            let pending = std::mem::take(&mut self.pending);
            let ends_with_blank = ends_with_blank_line(&pending);
            if self.paragraph_open_at_end && starts_with_reference_definition_block(&pending) {
                let mut rendered = renderer.render_paragraph_continuation(
                    &pending,
                    &self.nested_fences,
                    &self.reference_definitions,
                );
                if self.needs_separator {
                    rendered.insert(0, '\n');
                }
                self.pending_whitespace.clear();
                self.pending_leading_whitespace.clear();
                self.needs_separator = !rendered.ends_with('\n');
                return Some(rendered);
            }
            let definition_continuation = self.starts_definition_continuation(&pending);
            let continue_definition_list = self.last_block_was_definition_list;
            let definition_list_loose = self.last_definition_list_loose;
            let mut new_definitions = String::new();
            let (
                mut rendered,
                ends_with_paragraph,
                ends_with_definition_list,
                ends_with_definition_list_loose,
                continuation_newlines,
                saw_events,
                _,
                _,
                _,
                ends_with_paragraph_text,
            ) = renderer.render_stream_chunk(
                &pending,
                &mut self.nested_fences,
                &self.reference_definitions,
                &mut new_definitions,
                definition_continuation,
                continue_definition_list,
                definition_list_loose,
            );
            self.paragraph_open_at_end = ends_with_paragraph_text && !ends_with_blank;
            self.reference_definitions.push_str(&new_definitions);

            let deferred_leading = std::mem::take(&mut self.pending_leading_whitespace);
            let deferred_whitespace = std::mem::take(&mut self.pending_whitespace);
            if !rendered.is_empty() {
                let mut prefix = String::new();
                if self.needs_separator && !definition_continuation {
                    prefix.push_str(&restore_block_separator_whitespace(&deferred_whitespace));
                } else {
                    prefix.push_str(leading_horizontal_whitespace(&deferred_whitespace));
                    if self.needs_separator && self.last_block_was_definition_list {
                        let rendered_newlines =
                            rendered.bytes().take_while(|&byte| byte == b'\n').count();
                        prefix.push_str(
                            &"\n".repeat(
                                self.definition_continuation_newlines
                                    .saturating_sub(rendered_newlines),
                            ),
                        );
                    }
                }
                prefix.push_str(&deferred_leading);
                rendered.insert_str(0, &prefix);
            }
            self.needs_separator = false;
            if saw_events || !rendered.is_empty() {
                self.last_block_was_paragraph = ends_with_paragraph;
                self.last_block_was_definition_list = ends_with_definition_list;
                self.last_definition_list_loose =
                    ends_with_definition_list && ends_with_definition_list_loose;
                self.definition_continuation_newlines = if ends_with_definition_list {
                    continuation_newlines
                } else {
                    0
                };
            }
            Some(rendered)
        }
    }
}

fn apply_code_block_background(line: &str) -> String {
    let trimmed = line.trim_end_matches('\n');
    let trailing_newline = if trimmed.len() == line.len() {
        ""
    } else {
        "\n"
    };
    let with_background = trimmed.replace("\u{1b}[0m", "\u{1b}[0;48;5;236m");
    format!("\u{1b}[48;5;236m{with_background}\u{1b}[0m{trailing_newline}")
}

// A fence line is either "labeled" (has an info string ⇒ always an opener)
// or "bare" (no info string ⇒ could be opener or closer).
#[derive(Debug, Clone, PartialEq, Eq)]
struct FenceLine {
    char: char,
    len: usize,
    closes_fence: bool,
    offset: usize,
    base_indent: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FenceRewrite {
    char: char,
    new_len: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct NestedFenceFrame {
    fence: FenceLine,
    line_idx: Option<usize>,
    inner_max: usize,
    from_container_continuation: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
struct NestedFenceState {
    stack: Vec<NestedFenceFrame>,
    list_stack: Vec<(usize, usize, bool)>,
    definition_content_indent: Option<usize>,
    deferred: bool,
}

struct ChunkFenceScan {
    fence_info: Vec<Option<FenceLine>>,
    rewrites: Vec<Option<FenceRewrite>>,
    open_after_line: Vec<bool>,
    needs_opener_rewrite_after_line: Vec<bool>,
    open_fence_from_container_continuation: Vec<bool>,
    open_fence_indented_after_line: Vec<bool>,
    closed_opener_line: Vec<Option<usize>>,
}

struct NestedFenceScan {
    fence_info: Vec<Option<FenceLine>>,
    // Whether the fence stack is non-empty after each line. Streamed chunks
    // must not split while it is non-empty or a later chunk could miss a
    // fence rewrite that one-shot normalization applies across the boundary.
    open_after_line: Vec<bool>,
    // Whether an open frame would widen its earlier opener when it closes.
    // Splitting here would emit that opener before the rewrite is known.
    needs_opener_rewrite_after_line: Vec<bool>,
    // A fence opened on a continuation line inside a list or definition
    // container can still be widened by later indented fences, so ending the
    // container must not release the stream hold for it.
    open_fence_from_container_continuation: Vec<bool>,
    // Whether an open fence frame is indented relative to its container.
    // Such an opener inside an ended container can still be widened by later
    // fence lines even after ordinary paragraphs, so do not release its hold.
    open_fence_indented_after_line: Vec<bool>,
    // Line index of the opener closed by each line in the normalization scan,
    // so boundary tracking can tell a nested closer from the outer fence.
    closed_opener_line: Vec<Option<usize>>,
    // Rewrites the normalization scan applies to closer lines whose opener is
    // widened, so boundary tracking knows the resulting fence length.
    rewrites: Vec<Option<FenceRewrite>>,
}

impl NestedFenceState {
    fn open_stack_needs_opener_rewrite(&self) -> bool {
        let mut child_pair_max = 0usize;
        for frame in self.stack.iter().rev() {
            let inner_max = frame.inner_max.max(child_pair_max);
            if frame.fence.len <= inner_max {
                return true;
            }
            child_pair_max = frame.fence.len.max(inner_max);
        }
        false
    }

    fn open_stack_from_container_continuation(&self) -> bool {
        self.stack
            .iter()
            .any(|frame| frame.from_container_continuation)
    }

    fn open_stack_indented(&self) -> bool {
        self.stack
            .iter()
            .any(|frame| frame.fence.offset > frame.fence.base_indent)
    }

    #[allow(clippy::too_many_lines)]
    fn scan_lines(&mut self, lines: &[&str]) -> ChunkFenceScan {
        let mut fence_info: Vec<Option<FenceLine>> = vec![None; lines.len()];
        let mut rewrites: Vec<Option<FenceRewrite>> = vec![None; lines.len()];
        let mut open_after_line = vec![false; lines.len()];
        let mut needs_opener_rewrite_after_line = vec![false; lines.len()];
        let mut open_fence_from_container_continuation = vec![false; lines.len()];
        let mut open_fence_indented_after_line = vec![false; lines.len()];
        let mut closed_opener_line: Vec<Option<usize>> = vec![None; lines.len()];
        // Track whether the previous line left an open paragraph so list
        // markers that cannot interrupt a paragraph (for example an empty
        // ordered item) do not corrupt the container indent used for fences.
        let mut paragraph_open = false;
        // Content indent of a paragraph that can become a definition-list
        // term, mirroring the boundary scanner so a `: definition` line
        // without a preceding term is not treated as a definition item.
        let mut paragraph_term_indent: Option<usize> = None;

        for (i, line) in lines.iter().enumerate() {
            let trimmed = fence_line_without_ending(line);

            if let Some(base_indent) = self.stack.last().map(|top| top.fence.base_indent) {
                if let Some(marker) = parse_fence_opener_at(trimmed, base_indent) {
                    let offset = leading_whitespace(trimmed, 0).0;
                    let fl = fence_from_marker(marker, offset, base_indent);
                    let closes_top = self.stack.last().is_some_and(|top| {
                        fl.closes_fence && top.fence.char == fl.char && fl.len >= top.fence.len
                    });
                    fence_info[i] = Some(fl.clone());
                    if closes_top {
                        let opener = self.stack.pop().unwrap();
                        closed_opener_line[i] = opener.line_idx;
                        let pair_max_len = if opener.fence.len <= opener.inner_max {
                            let new_len = opener.inner_max + 1;
                            rewrites[i] = Some(FenceRewrite {
                                char: fl.char,
                                new_len,
                            });
                            if let Some(opener_idx) = opener.line_idx {
                                rewrites[opener_idx] = Some(FenceRewrite {
                                    char: opener.fence.char,
                                    new_len,
                                });
                            }
                            new_len
                        } else {
                            opener.fence.len.max(fl.len)
                        };
                        if let Some(parent) = self.stack.last_mut() {
                            parent.inner_max = parent.inner_max.max(pair_max_len);
                        }
                        self.deferred =
                            !self.list_stack.is_empty() || self.definition_content_indent.is_some();
                    } else {
                        self.stack.push(NestedFenceFrame {
                            fence: fl,
                            line_idx: Some(i),
                            inner_max: 0,
                            from_container_continuation: false,
                        });
                    }
                }
                open_after_line[i] = !self.stack.is_empty();
                needs_opener_rewrite_after_line[i] = self.open_stack_needs_opener_rewrite();
                open_fence_from_container_continuation[i] =
                    self.open_stack_from_container_continuation();
                open_fence_indented_after_line[i] = self.open_stack_indented();
                paragraph_open = false;
                paragraph_term_indent = None;
                continue;
            }

            if is_markdown_blank(trimmed) {
                if !self.list_stack.is_empty() || self.definition_content_indent.is_some() {
                    self.deferred = true;
                }
                open_after_line[i] = !self.stack.is_empty();
                needs_opener_rewrite_after_line[i] = self.open_stack_needs_opener_rewrite();
                open_fence_from_container_continuation[i] =
                    self.open_stack_from_container_continuation();
                open_fence_indented_after_line[i] = self.open_stack_indented();
                paragraph_open = false;
                paragraph_term_indent = None;
                continue;
            }

            let definition_item =
                definition_item_content(trimmed).filter(|(marker_indent, _, _)| {
                    self.definition_content_indent.is_some()
                        || paragraph_term_indent
                            .is_some_and(|term_indent| *marker_indent >= term_indent)
                });
            if let Some((_, content_indent, _)) = definition_item {
                self.definition_content_indent = Some(content_indent);
                self.deferred = false;
            } else if let Some(content_indent) = self.definition_content_indent {
                let indent = leading_whitespace(trimmed, 0).1;
                if indent >= content_indent {
                    self.deferred = false;
                } else if starts_non_definition_block(trimmed) {
                    self.definition_content_indent = None;
                }
            }

            let list_item = list_item_content(trimmed)
                .filter(|_| !paragraph_open || list_item_interrupts_paragraph(trimmed));
            if let Some((marker_indent, content_indent, content)) = list_item {
                while self
                    .list_stack
                    .last()
                    .is_some_and(|&(_, content_indent, _)| content_indent > marker_indent)
                {
                    self.list_stack.pop();
                }
                let has_content = !content.trim().is_empty();
                if let Some(top) = self
                    .list_stack
                    .last_mut()
                    .filter(|(marker, _, _)| *marker == marker_indent)
                {
                    top.1 = content_indent;
                    top.2 = has_content;
                } else {
                    self.list_stack
                        .push((marker_indent, content_indent, has_content));
                }
                self.deferred = false;
            } else if !self.list_stack.is_empty() {
                let indent = leading_whitespace(trimmed, 0).1;
                let lazy_continuation = !self.deferred
                    && !starts_non_definition_block_after_paragraph(trimmed)
                    && self
                        .list_stack
                        .last()
                        .is_some_and(|&(_, content_indent, has_content)| {
                            has_content || indent >= content_indent
                        });
                if lazy_continuation {
                    if let Some(top) = self.list_stack.last_mut() {
                        top.2 = true;
                    }
                } else {
                    while self
                        .list_stack
                        .last()
                        .is_some_and(|&(_, content, _)| content > indent)
                    {
                        self.list_stack.pop();
                    }
                    for (_, content_indent, has_content) in &mut self.list_stack {
                        if *content_indent <= indent {
                            *has_content = true;
                        }
                    }
                    self.deferred = false;
                }
            }

            let opener = if let Some((_, content_indent, content)) = list_item {
                parse_fence_opener(content).map(|marker| {
                    let offset = trimmed.len() - content.len() + leading_whitespace(content, 0).0;
                    fence_from_marker(marker, offset, content_indent)
                })
            } else if let Some((_, content_indent, content)) = definition_item {
                parse_fence_opener(content).map(|marker| {
                    let offset = trimmed.len() - content.len() + leading_whitespace(content, 0).0;
                    fence_from_marker(marker, offset, content_indent)
                })
            } else if let Some(content) = footnote_definition_inline_content(trimmed) {
                // A footnote definition can open a fenced code block inline,
                // for example `[^1]:~~~` or chained `[^2]: [^1]: ~~~`.
                // Old-style footnote content is measured from column zero
                // after the `[^label]:` markers.
                parse_fence_opener(content).map(|marker| {
                    let offset = trimmed.len() - content.len() + leading_whitespace(content, 0).0;
                    fence_from_marker(marker, offset, 0)
                })
            } else {
                let base_indent = self
                    .list_stack
                    .last()
                    .map(|&(_, content, _)| content)
                    .into_iter()
                    .chain(self.definition_content_indent)
                    .max()
                    .unwrap_or(0);
                parse_fence_opener_at(trimmed, base_indent).map(|marker| {
                    let offset = leading_whitespace(trimmed, 0).0;
                    fence_from_marker(marker, offset, base_indent)
                })
            };

            if let Some(opener) = opener {
                fence_info[i] = Some(opener.clone());
                self.stack.push(NestedFenceFrame {
                    fence: opener,
                    line_idx: Some(i),
                    inner_max: 0,
                    from_container_continuation: list_item.is_none()
                        && definition_item.is_none()
                        && (!self.list_stack.is_empty()
                            || self.definition_content_indent.is_some()),
                });
                self.deferred = false;
            }
            open_after_line[i] = !self.stack.is_empty();
            needs_opener_rewrite_after_line[i] = self.open_stack_needs_opener_rewrite();
            open_fence_from_container_continuation[i] =
                self.open_stack_from_container_continuation();
            open_fence_indented_after_line[i] = self.open_stack_indented();
            let definition_base_indent = self
                .list_stack
                .last()
                .map(|&(_, content, _)| content)
                .into_iter()
                .chain(self.definition_content_indent)
                .max()
                .unwrap_or(0);
            let is_reference_definition = !paragraph_open
                && reference_definition_line_end_at(line, definition_base_indent).is_some();
            paragraph_open = !is_markdown_blank(trimmed)
                && !is_reference_definition
                && !starts_non_definition_block_after_paragraph(trimmed);
            paragraph_term_indent = if let Some((_, content_indent, content)) = definition_item {
                (!content.trim().is_empty()).then_some(content_indent)
            } else if let Some((_, content_indent, content)) = list_item {
                list_item_paragraph_term_indent(content, content_indent)
            } else if paragraph_open && !is_setext_underline_at(trimmed, definition_base_indent) {
                let content_indent = self
                    .list_stack
                    .last()
                    .map(|&(_, content_indent, _)| content_indent)
                    .unwrap_or(0);
                (leading_whitespace(trimmed, 0).1 < content_indent.saturating_add(4))
                    .then_some(content_indent)
            } else {
                None
            };
        }

        for frame in &mut self.stack {
            frame.line_idx = None;
        }

        ChunkFenceScan {
            fence_info,
            rewrites,
            open_after_line,
            needs_opener_rewrite_after_line,
            open_fence_from_container_continuation,
            open_fence_indented_after_line,
            closed_opener_line,
        }
    }
}

fn fence_line_without_ending(line: &str) -> &str {
    line.trim_end_matches('\n').trim_end_matches('\r')
}

fn fence_from_marker(marker: FenceMarker, offset: usize, base_indent: usize) -> FenceLine {
    FenceLine {
        char: marker.character,
        len: marker.length,
        closes_fence: marker.closes_fence,
        offset,
        base_indent,
    }
}

fn scan_nested_fences(markdown: &str) -> NestedFenceScan {
    scan_nested_fences_with_state(markdown, &NestedFenceState::default())
}

fn scan_nested_fences_with_state(
    markdown: &str,
    initial_nested_fences: &NestedFenceState,
) -> NestedFenceScan {
    let lines: Vec<&str> = markdown.split_inclusive('\n').collect();
    // Fence openers depend on the container indent carried from the previous
    // chunk, and frames left open by the previous chunk still decide which
    // later lines are fence-like or nested openers, so keep the stack to parse
    // this pending buffer the same way rendering will. Frames that survived a
    // split were already released by the container-end logic, so they must not
    // re-block boundaries here.
    let mut nested_fences = NestedFenceState {
        stack: initial_nested_fences.stack.clone(),
        list_stack: initial_nested_fences.list_stack.clone(),
        definition_content_indent: initial_nested_fences.definition_content_indent,
        deferred: initial_nested_fences.deferred,
    };
    let scan = nested_fences.scan_lines(&lines);
    NestedFenceScan {
        fence_info: scan.fence_info,
        open_after_line: scan.open_after_line,
        needs_opener_rewrite_after_line: scan.needs_opener_rewrite_after_line,
        open_fence_from_container_continuation: scan.open_fence_from_container_continuation,
        open_fence_indented_after_line: scan.open_fence_indented_after_line,
        closed_opener_line: scan.closed_opener_line,
        rewrites: scan.rewrites,
    }
}

/// Pre-process raw markdown so that fenced code blocks whose body contains
/// fence markers of equal or greater length are wrapped with a longer fence.
///
/// LLMs frequently emit triple-backtick code blocks that contain triple-backtick
/// examples.  `CommonMark` (and pulldown-cmark) treats the inner marker as the
/// closing fence, breaking the render.  This function detects the situation and
/// upgrades the outer fence to use enough backticks (or tildes) that the inner
/// markers become ordinary content.
#[allow(
    clippy::too_many_lines,
    clippy::items_after_statements,
    clippy::manual_repeat_n,
    clippy::manual_str_repeat
)]
fn normalize_nested_fences_with_state(markdown: &str, state: &mut NestedFenceState) -> String {
    let lines: Vec<&str> = markdown.split_inclusive('\n').collect();
    let ChunkFenceScan {
        fence_info,
        rewrites,
        ..
    } = state.scan_lines(&lines);

    if rewrites.iter().all(Option::is_none) {
        return markdown.to_string();
    }

    let mut out = String::with_capacity(markdown.len() + rewrites.len() * 4);
    for (i, line) in lines.iter().enumerate() {
        if let Some(rw) = rewrites[i] {
            let fence_str: String = std::iter::repeat(rw.char).take(rw.new_len).collect();
            // Recover the original prefix, info string, and trailing newline.
            let trimmed = line.trim_end_matches('\n').trim_end_matches('\r');
            let fi = fence_info[i].as_ref().unwrap();
            let prefix = &trimmed[..fi.offset];
            let info = &trimmed[fi.offset + fi.len..];
            let trailing = &line[trimmed.len()..];
            out.push_str(prefix);
            out.push_str(&fence_str);
            out.push_str(info);
            out.push_str(trailing);
        } else {
            out.push_str(line);
        }
    }
    out
}

fn normalize_nested_fences(markdown: &str) -> String {
    normalize_nested_fences_with_state(markdown, &mut NestedFenceState::default())
}

/// Returns the metadata block delimiter (`-` or `+`) when `line` is a
/// metadata block opener: exactly three delimiter characters followed only
/// by whitespace.
fn metadata_block_opener(line: &str) -> Option<char> {
    let marker = line.chars().next()?;
    if marker != '-' && marker != '+' {
        return None;
    }
    let rest = &line[1..];
    let repeats = rest.bytes().take_while(|b| *b == marker as u8).count();
    if 1 + repeats != 3 {
        return None;
    }
    rest[repeats..]
        .chars()
        .all(|c| c.is_ascii_whitespace())
        .then_some(marker)
}

/// Returns whether `line` closes a metadata block opened with `marker`.
fn is_metadata_block_closing(line: &str, marker: char) -> bool {
    let trimmed = line.trim_end_matches(' ');
    match marker {
        '-' => trimmed == "---" || trimmed == "...",
        '+' => trimmed == "+++",
        _ => false,
    }
}

/// Returns the byte offset just past the line(s) consumed by a link
/// reference definition starting at the beginning of `markdown`, or `None`.
fn reference_definition_line_end(markdown: &str) -> Option<usize> {
    reference_definition_line_end_at(markdown, 0)
}

/// Parses `markdown` with `base_indent` columns of container indentation
/// already removed and returns the byte offset just past the definition's
/// final line, or `None` when the first line starts no definition.
fn parsed_reference_definition_line_end(markdown: &str, definition_start: usize) -> Option<usize> {
    let options = Options::all() & !Options::ENABLE_SMART_PUNCTUATION;
    let parser = Parser::new_ext(markdown, options);
    let definitions = parser.reference_definitions();
    let span_end = definitions
        .iter()
        .filter(|(_, definition)| {
            definition.span.start == definition_start
                && definition.span.end > definition.span.start
                && definition.span.end <= markdown.len()
        })
        .map(|(_, definition)| definition.span.end)
        .max()?;
    Some(if markdown[..span_end].ends_with('\n') {
        span_end
    } else {
        markdown[span_end..]
            .find('\n')
            .map_or(markdown.len(), |offset| span_end + offset + 1)
    })
}

/// Variant of [`reference_definition_line_end`] for a line inside a list or
/// definition container whose content starts at column `base_indent`.
/// `CommonMark` measures reference-definition indentation relative to the
/// containing block, so a tab-indented definition inside a list item is
/// still a definition even though it spans four columns from the margin.
fn reference_definition_line_end_at(markdown: &str, base_indent: usize) -> Option<usize> {
    let (indent_bytes, indent) = leading_whitespace(markdown, 0);
    let effective_base = base_indent.min(indent);
    if indent - effective_base > 3 || !markdown[indent_bytes..].starts_with('[') {
        return None;
    }
    if effective_base == 0 {
        return parsed_reference_definition_line_end(markdown, indent_bytes);
    }
    let mut adjusted = String::with_capacity(markdown.len());
    let mut line_ends = Vec::new();
    let mut original_end = 0usize;
    for (index, line) in markdown.split_inclusive('\n').enumerate() {
        original_end += line.len();
        let line_without_newline = line.strip_suffix('\n').unwrap_or(line);
        let line_without_ending = line_without_newline.trim_end_matches('\r');
        let ending = &line[line_without_ending.len()..];
        if is_markdown_blank(line_without_ending) {
            adjusted.push_str(ending);
        } else {
            let (line_indent_bytes, line_indent) = leading_whitespace(line_without_ending, 0);
            if index > 0 && line_indent < effective_base {
                break;
            }
            let residual = line_indent.saturating_sub(effective_base);
            for _ in 0..residual {
                adjusted.push(' ');
            }
            adjusted.push_str(&line_without_ending[line_indent_bytes..]);
            adjusted.push_str(ending);
        }
        line_ends.push((adjusted.len(), original_end));
    }
    let (adjusted_indent_bytes, _) = leading_whitespace(&adjusted, 0);
    let adjusted_end = parsed_reference_definition_line_end(&adjusted, adjusted_indent_bytes)?;
    line_ends
        .iter()
        .find(|(adjusted_line_end, _)| *adjusted_line_end >= adjusted_end)
        .map(|(_, original_line_end)| *original_line_end)
        .or(Some(original_end))
}

/// Returns the byte offset just past a reference definition that
/// pulldown-cmark recognizes only because it continues an open reference
/// definition paragraph. A line such as `    [^1]: x` after `[ref]: /u` parses
/// as a second reference definition with label `^1` (paragraph continuations
/// strip indentation and cannot open footnote definitions), while the same
/// line on its own parses as indented code or a footnote definition.
fn following_reference_definition_line_end(markdown: &str) -> Option<usize> {
    let (indent_bytes, _) = leading_whitespace(markdown, 0);
    let prefix = "[gjc-followup-ref]: /gjc-followup-ref\n";
    let mut combined = String::with_capacity(prefix.len() + markdown.len());
    combined.push_str(prefix);
    combined.push_str(markdown);
    let definition_start = prefix.len() + indent_bytes;
    let end = parsed_reference_definition_line_end(&combined, definition_start)?;
    let consumed = end.checked_sub(prefix.len())?;
    (consumed > 0 && consumed <= markdown.len()).then_some(consumed)
}

/// Returns whether `markdown` continues a preceding hidden link reference
/// definition as its title line. A title on the next line keeps the hidden
/// definition paragraph open for lazy quoted followers.
fn continues_reference_definition_title_line(markdown: &str) -> bool {
    let prefix = "[gjc-title-ref]: /gjc-title-ref\n";
    let mut combined = String::with_capacity(prefix.len() + markdown.len());
    combined.push_str(prefix);
    combined.push_str(markdown);
    parsed_reference_definition_line_end(&combined, 0).is_some_and(|end| end > prefix.len())
}

fn is_nested_fence_like_line(line: &str) -> bool {
    let (quote_depth, quote_rest, quote_column) =
        strip_blockquote_markers_with_column(line, usize::MAX);
    if quote_depth > 0 && parse_fence_opener_at_from(quote_rest, 0, quote_column).is_some() {
        return true;
    }
    if let Some((_, _, content)) = list_item_content(line) {
        let mut nested = content;
        while let Some((_, _, inner)) = list_item_content(nested) {
            nested = inner;
        }
        if parse_fence_opener(nested).is_some() {
            return true;
        }
    }
    if let Some((_, _, content)) = definition_item_content(line) {
        if parse_fence_opener(content).is_some() {
            return true;
        }
    }
    if let Some(content) = footnote_definition_inline_content(line) {
        if parse_fence_opener(content).is_some() {
            return true;
        }
    }
    let (indent_bytes, _) = leading_whitespace(line, 0);
    parse_fence_opener(&line[indent_bytes..]).is_some()
}

/// Whether `line` is a plain paragraph continuation that can end a released
/// nested fence bracket inside a container or HTML block. Block markers and
/// indented fence-like lines must not release the hold: they may be followed
/// by fences that widen the earlier opener in one-shot normalization.
fn nested_fence_can_release_hold(line: &str) -> bool {
    if is_markdown_blank(line) {
        return false;
    }
    let (indent_bytes, _) = leading_whitespace(line, 0);
    // An indented line can be code or a lazy continuation that a later fence
    // pair still widens the earlier opener around, so only unindented plain
    // paragraph lines release the hold.
    indent_bytes == 0 && !starts_non_definition_block(&line[indent_bytes..])
}

/// Find a safe boundary for streaming markdown rendering.
/// Safe boundaries are:
/// - After a closing fence line (when fence is closed)
/// - After an empty line outside indented code and multiline HTML comments
///
/// This function returns the position of the last safe boundary found.
fn find_stream_safe_boundary(markdown: &str) -> Option<usize> {
    find_stream_safe_boundary_with_term(markdown, None)
}

/// Variant of [`find_stream_safe_boundary`] that accepts the content indent of
/// a paragraph carried over from a previously streamed chunk as a possible
/// definition-list term.
fn find_stream_safe_boundary_with_term(
    markdown: &str,
    initial_term_indent: Option<usize>,
) -> Option<usize> {
    find_stream_safe_boundary_from(markdown, initial_term_indent, 0)
}

fn find_stream_safe_boundary_with_term_and_fences(
    markdown: &str,
    initial_term_indent: Option<usize>,
    initial_nested_fences: &NestedFenceState,
) -> Option<usize> {
    find_stream_safe_boundary_from_with_fences(
        markdown,
        initial_term_indent,
        0,
        initial_nested_fences,
    )
}

fn find_stream_safe_boundary_from(
    markdown: &str,
    initial_term_indent: Option<usize>,
    min_boundary: usize,
) -> Option<usize> {
    find_stream_safe_boundary_from_with_fences(
        markdown,
        initial_term_indent,
        min_boundary,
        &NestedFenceState::default(),
    )
}

fn find_stream_safe_boundary_from_with_fences(
    markdown: &str,
    initial_term_indent: Option<usize>,
    min_boundary: usize,
    initial_nested_fences: &NestedFenceState,
) -> Option<usize> {
    let mut open_fences: Vec<(FenceMarker, usize)> = Vec::new();
    // Openers the normalization scan still tracks after their container ended.
    // A later closer attributed to one of these stale openers must not keep
    // the boundary fence open.
    let mut stale_nested_fence_openers: Vec<usize> = Vec::new();
    let mut last_boundary = None;
    let mut deferred_boundary = None;
    // (marker indent, content indent, has_content) for each open list level.
    let mut list_stack: Vec<(usize, usize, bool)> = Vec::new();
    let mut definition_stack: Vec<usize> = Vec::new();
    // Old-style footnote definitions act as containers that continue across
    // blank lines while a nested list or definition remains open. Splitting
    // inside one would turn a following continuation into a top-level block.
    let mut footnote_open = false;
    let mut footnote_container_indent = 0usize;
    let mut at_block_start = true;
    let mut in_indented_code = false;
    let mut html_block: Option<HtmlBlockKind> = None;
    let mut html_block_container_indent: Option<usize> = None;
    // Whether the previous line inside the current HTML block was fence-like.
    // A block that ends right after such a line leaves a normalization fence
    // opener that later lines can still widen, so the container-ended release
    // hold must stay armed until that opener closes.
    let mut html_block_last_line_was_fence_like = false;
    let mut metadata_open: Option<char> = None;
    let mut quote_block: Option<QuoteBlockState> = None;
    // GFM tables inside blockquotes are blocks of their own, so an unquoted
    // line after a table row cannot be a lazy paragraph continuation.
    let mut quote_table_depth: Option<usize> = None;
    // GFM tables at the top level end a paragraph: an ordered list item that
    // cannot interrupt a paragraph can still start after a table.
    let mut top_level_table = false;
    // A GFM table inside a list item is still a block of its own, so the
    // header and delimiter lines end the item's paragraph and body rows stay
    // literal until another block starts.
    let mut container_table = false;
    // Metadata blocks end with a single newline in the one-shot renderer, so
    // keep the following block in the same chunk instead of inserting a
    // blank-line separator between them.
    let mut hold_after_metadata = false;
    // Start offset of the hidden run of reference definitions that follows a
    // closed metadata block. A definition's continuation line (for example a
    // multi-line title) is only recognized relative to the whole run, so
    // keep the run start to test the accumulated hidden prefix.
    let mut metadata_definition_start: Option<usize> = None;
    // A quoted paragraph can be continued by unquoted lazy lines. A list
    // marker on such a line ends the blockquote instead, even when an ordered
    // list starting above 1 could not interrupt a top-level paragraph.
    let mut quote_paragraph_open = false;
    // The open quote paragraph state came only from hidden reference
    // definition lines (including unquoted lazy continuations). A following
    // quoted setext underline is paragraph text rather than an underline of
    // that hidden definition.
    let mut quote_paragraph_is_reference_definition = false;
    // Content indent of the paragraph that can become a definition-list term.
    // Blank lines keep the tentative term; another block clears it.
    let mut paragraph_term_indent: Option<usize> = initial_term_indent;
    // Reference definitions are hidden but do not end a pending
    // definition-list term when a blank line follows them, so keep the term
    // aside until the next line decides whether to restore it.
    let mut reference_definition_term_indent: Option<usize> = None;
    let mut reference_definition_until = 0usize;
    // A block-level reference definition ends a block even though it leaves
    // `at_block_start` false for lazy continuation semantics. The next line
    // can still be another definition or a block such as a metadata block.
    let mut after_reference_definition = false;
    // Metadata block openers inside containers are only recognized when a
    // matching closing delimiter appears later in the document. Hold safe
    // boundaries after such an opener until a closer arrives or the stream
    // ends, so a quoted thematic break is not rendered before a later
    // closer can turn it into a metadata delimiter. Bound the hold like the
    // link-reference deferral so an unclosed opener cannot buffer the rest
    // of the stream indefinitely.
    // Stored as (marker, start, opener quote depth, opened inside footnote).
    // Quoted metadata content is not paragraph text, so its quote paragraph
    // state must stay closed.
    let mut pending_metadata_openers: Vec<(char, usize, usize, bool)> = Vec::new();
    // A pending metadata block closed by the previous line holds boundaries
    // like a top-level metadata close until a visible block arrives.
    let mut closed_pending_metadata_block = false;

    let lines: Vec<&str> = markdown.split_inclusive('\n').collect();
    let nested_fence_scan = scan_nested_fences_with_state(markdown, initial_nested_fences);
    // A normalization fence opened inside a container or HTML block must not
    // outlive that container: once the container ends, only fence-like lines
    // can still extend the normalization pair; ordinary content releases the
    // hold so a stray fence cannot stall the rest of the stream. A later fence
    // line re-arms the hold because it can open a new pair whose earlier
    // fence would still need rewriting in a later chunk.
    let carried_nested_fence_released = !initial_nested_fences.stack.is_empty();
    let mut nested_fence_container_ended = carried_nested_fence_released;
    // Number of completed paragraphs seen since an ended container
    // released into the deferred release check. Releasing on an earlier
    // paragraph lets a split happen before later nested fence pairs that can
    // widen an opener inside the ended HTML block, so require three.
    let mut nested_fence_release_paragraphs = 0usize;
    let mut nested_fence_hold_released = carried_nested_fence_released;
    let mut nested_fence_fence_like_after_end = false;
    let mut nested_fence_open_start: Option<usize> = None;
    let mut quote_open_depth = 0usize;
    // A fence line after an empty quoted footnote (`> [^1]:`) is lazily
    // inside that footnote until the next unquoted line ends the quote. Lines
    // inside that lazy fence must not start another lazy footnote chain.
    let mut lazy_quoted_footnote_fence_open = false;
    let mut lazy_quoted_footnote_fence_start: Option<usize> = None;
    // (opener index, closing line index) ranges for lazy quoted footnote
    // fences that have already ended; quoted lines inside them are fence
    // content, not footnote evidence for a later lazy chain scan.
    let mut lazy_quoted_footnote_fence_content_ranges: Vec<(usize, usize)> = Vec::new();
    // Content indent of an open list item inside the current blockquote.
    // Fence openers indented to it are still at the start of the item's
    // content even when a tab advances past three columns.
    let mut quote_list_content_indent: Option<(usize, usize)> = None;
    let mut last_line_blank = false;
    let mut previous_was_empty_list_marker = false;
    // A definition item with empty content (`: `) leaves nothing behind, so
    // the next line at its content indent starts a new block inside the
    // definition container (for example a metadata opener).
    let mut previous_was_empty_definition_marker = false;
    // Whether the previous line entered with a quoted paragraph already open,
    // so it was a paragraph continuation rather than a fresh table header.
    let mut previous_line_quote_paragraph_open_at_start = false;
    // Whether that open quoted paragraph was only a hidden reference
    // definition, which does not keep a quoted table header line from starting
    // a table when a quoted delimiter row follows.
    let mut previous_line_quote_paragraph_is_reference_definition_at_start = false;
    let mut offset = 0usize;
    for (index, line) in lines.iter().copied().enumerate() {
        let line_end = offset + line.len();
        offset = line_end;
        let line_start = line_end - line.len();
        // A partial line can still grow into indented code or fence content.
        let Some(content) = line.strip_suffix('\n') else {
            break;
        };
        // Drop the whole line ending, so a CRLF closing fence still closes.
        let line_without_newline = content.trim_end_matches('\r');
        // Unquoted empty footnote definitions following a quoted empty
        // footnote (`> [^1]:` then `[^2]:`) stay lazily inside that quoted
        // footnote container, so a following unquoted fence line is inside
        // the quote and closes as soon as the next unquoted line arrives.
        let mut previous_line_in_lazy_quoted_footnote_chain = {
            let previous_container_indent = list_stack
                .last()
                .map(|&(_, content, _)| content)
                .into_iter()
                .chain(definition_stack.last().copied())
                .max()
                .unwrap_or(0);
            let mut cursor = index;
            let mut found = false;
            while cursor > 0 {
                let previous_index = cursor - 1;
                if lazy_quoted_footnote_fence_content_ranges
                    .iter()
                    .any(|&(start, end)| previous_index > start && previous_index < end)
                {
                    cursor -= 1;
                    continue;
                }
                let raw_line = lines[previous_index];
                let line = raw_line.strip_suffix('\n').unwrap_or(raw_line);
                let line = line.trim_end_matches('\r');
                let mut quote_depth = 0usize;
                let mut rest = line;
                loop {
                    let (depth, after_quote, after_quote_column) =
                        strip_blockquote_markers_with_column_and_open_depth_and_container(
                            rest,
                            usize::MAX,
                            0,
                            previous_container_indent,
                        );
                    quote_depth += depth;
                    rest = after_quote;
                    // A list item (quoted or unquoted) can carry the quoted
                    // empty footnote (`- > [^1]:`, `> - > > [^1]:`); unwrap
                    // item markers so the same lazy-continuation chain is
                    // recognized at any nesting depth.
                    if let Some((_, _, nested)) = list_item_content(rest) {
                        rest = nested;
                        continue;
                    }
                    // A quoted list item keeps its content indent open, so a
                    // nested quote marker indented to that content
                    // (`>     > [^1]:`) is still inside the quote even though
                    // it exceeds the three-column blockquote marker budget.
                    if let Some((list_quote_depth, content_indent)) = quote_list_content_indent {
                        if quote_depth == list_quote_depth {
                            if let Some(after_indent) = consume_leading_whitespace_columns(
                                rest,
                                after_quote_column,
                                content_indent,
                            ) {
                                rest = after_indent;
                                continue;
                            }
                        }
                    }
                    break;
                }
                if quote_depth > 0 && is_empty_footnote_definition(rest.trim_start()) {
                    found = true;
                    break;
                }
                if quote_depth == 0 && is_empty_footnote_definition(line) {
                    cursor -= 1;
                    continue;
                }
                if quote_depth == 0 && reference_definition_line_end(raw_line).is_some() {
                    cursor -= 1;
                    continue;
                }
                break;
            }
            found
        };
        if lazy_quoted_footnote_fence_open {
            let lazy_fence_container_indent = list_stack
                .last()
                .map(|&(_, content, _)| content)
                .into_iter()
                .chain(definition_stack.last().copied())
                .max()
                .unwrap_or(0);
            let lazy_fence_line_quote_depth =
                strip_blockquote_markers_with_column_and_open_depth_and_container(
                    line_without_newline,
                    usize::MAX,
                    0,
                    lazy_fence_container_indent,
                )
                .0;
            if lazy_fence_line_quote_depth == 0 {
                // The unquoted line ends the lazy quoted footnote and its fence,
                // so a fence here opens a fresh top-level block instead of being
                // skipped as another lazy quoted footnote fence.
                previous_line_in_lazy_quoted_footnote_chain = false;
                lazy_quoted_footnote_fence_open = false;
                // The unquoted line ends the lazy quoted footnote container
                // too, so a following fence is not scoped to a stale indent.
                footnote_open = false;
                // The line also starts a fresh block in the outer container,
                // so a dedented paragraph closes any open definition item
                // instead of being treated as a lazy continuation.
                at_block_start = true;
                if let Some(start) = lazy_quoted_footnote_fence_start.take() {
                    lazy_quoted_footnote_fence_content_ranges.push((start, index));
                }
            }
        }
        let line_quote_paragraph_open_at_start = quote_paragraph_open;
        let previous_line_was_quoted_paragraph_continuation =
            previous_line_quote_paragraph_open_at_start;
        previous_line_quote_paragraph_open_at_start = line_quote_paragraph_open_at_start;
        let line_quote_paragraph_is_reference_definition_at_start =
            quote_paragraph_is_reference_definition;
        let previous_line_was_reference_definition_paragraph =
            previous_line_quote_paragraph_is_reference_definition_at_start;
        previous_line_quote_paragraph_is_reference_definition_at_start =
            line_quote_paragraph_is_reference_definition_at_start;
        // A line that opens nothing but empty list items leaves no block
        // behind only when it was actually recognized as a list item; a
        // paragraph continuation that merely looks like one does not.
        let after_empty_list_markers = previous_was_empty_list_marker;
        previous_was_empty_list_marker = false;
        let after_empty_definition_marker = previous_was_empty_definition_marker;
        previous_was_empty_definition_marker = false;
        let preceded_by_blank = last_line_blank;
        last_line_blank = false;
        // The closing delimiter of a pending opener belongs to that metadata
        // block, so it must not be treated as a boundary: measure the block
        // before retiring the opener that this line closes.
        let boundaries_blocked = pending_metadata_openers
            .first()
            .is_some_and(|&(_, start, _, _)| line_end.saturating_sub(start) < MAX_DEFERRED_BYTES);
        // A delimiter can close one pending metadata block and open the next
        // one on the same line (for example `+++` closing and reopening), but
        // a line inside an HTML block is literal HTML content and cannot close
        // a metadata block opened in an earlier container. A closing delimiter
        // consumed by a footnote container also ends the footnote, so it cannot
        // reopen a metadata block on the same line.
        let closes_pending_metadata_opener = html_block.is_none()
            && pending_metadata_openers
                .iter()
                .any(|&(marker, _, _, _)| is_metadata_block_closing(line_without_newline, marker));
        // A quoted footnote metadata opener ends when its blockquote closes, so a
        // later unquoted closing delimiter belongs to a new block instead of the
        // closed quote's opener.
        let line_quote_depth = strip_blockquote_markers_with_column_and_open_depth(
            line_without_newline,
            usize::MAX,
            quote_open_depth,
        )
        .0;
        let closed_footnote_metadata_opener = html_block.is_none()
            && pending_metadata_openers
                .iter()
                .any(|&(marker, _, opener_quote_depth, footnote)| {
                    footnote
                        && opener_quote_depth <= line_quote_depth
                        && is_metadata_block_closing(line_without_newline, marker)
                });
        if html_block.is_none() {
            pending_metadata_openers.retain(|&(marker, _, _, _)| {
                !is_metadata_block_closing(line_without_newline, marker)
            });
        }
        if closed_pending_metadata_block {
            hold_after_metadata = true;
            metadata_definition_start = None;
            closed_pending_metadata_block = false;
        }
        if closes_pending_metadata_opener && pending_metadata_openers.is_empty() {
            closed_pending_metadata_block = true;
        }
        let was_after_reference_definition = after_reference_definition;
        after_reference_definition = false;
        let nested_fence_open = nested_fence_scan
            .open_after_line
            .get(index)
            .copied()
            .unwrap_or(false);
        let nested_fence_line = nested_fence_scan
            .fence_info
            .get(index)
            .is_some_and(Option::is_some);
        let nested_fence_needs_opener_rewrite = nested_fence_scan
            .needs_opener_rewrite_after_line
            .get(index)
            .copied()
            .unwrap_or(false);
        let nested_fence_from_container_continuation = nested_fence_scan
            .open_fence_from_container_continuation
            .get(index)
            .copied()
            .unwrap_or(false);
        let nested_fence_indented = nested_fence_scan
            .open_fence_indented_after_line
            .get(index)
            .copied()
            .unwrap_or(false);
        let nested_fence_fence_like = is_nested_fence_like_line(line_without_newline);
        if !nested_fence_open || nested_fence_line {
            nested_fence_container_ended = false;
            nested_fence_hold_released = false;
            nested_fence_fence_like_after_end = false;
            nested_fence_release_paragraphs = 0;
        } else if nested_fence_container_ended && !nested_fence_hold_released {
            if nested_fence_fence_like {
                nested_fence_fence_like_after_end = true;
            } else if !nested_fence_from_container_continuation
                && !nested_fence_indented
                && !nested_fence_fence_like_after_end
                && nested_fence_can_release_hold(line_without_newline)
                && index
                    .checked_sub(1)
                    .and_then(|previous| lines.get(previous))
                    .is_some_and(|previous| {
                        let previous = previous.trim_end_matches('\n').trim_end_matches('\r');
                        is_markdown_blank(previous)
                    })
            {
                // Count completed paragraphs rather than paragraph lines: a
                // multi-line paragraph must not release the hold before a
                // later fence pair can still widen the earlier opener.
                nested_fence_release_paragraphs += 1;
                if nested_fence_release_paragraphs >= 3 {
                    nested_fence_hold_released = true;
                }
            }
        } else if nested_fence_open
            && nested_fence_container_ended
            && nested_fence_hold_released
            && nested_fence_fence_like
        {
            // A later fence-like line can pair with the open normalized fence
            // and widen its earlier opener, so re-arm the boundary hold.
            nested_fence_hold_released = false;
            nested_fence_fence_like_after_end = true;
        }
        if nested_fence_open {
            nested_fence_open_start.get_or_insert(line_start);
        } else {
            nested_fence_open_start = None;
        }
        if (nested_fence_line || nested_fence_fence_like_after_end) && nested_fence_open {
            // A later fence line can pair with the open normalized fence and
            // widen its earlier opener, so any boundary after that opener must
            // wait for the normalization state to settle.
            if let Some(opener_start) = nested_fence_open_start {
                if last_boundary.is_some_and(|boundary| boundary > opener_start) {
                    last_boundary = None;
                }
                if deferred_boundary.is_some_and(|boundary| boundary > opener_start) {
                    deferred_boundary = None;
                }
            }
        }
        let mut nested_fence_blocks =
            nested_fence_open && (!nested_fence_hold_released || nested_fence_needs_opener_rewrite);
        let mut line_closed_list_item = false;
        if line_start < reference_definition_until {
            if paragraph_term_indent.is_some() {
                reference_definition_term_indent = paragraph_term_indent;
            }
            paragraph_term_indent = None;
            at_block_start = false;
            after_reference_definition = true;
            quote_open_depth = 0;
            continue;
        }
        let (_, line_indent) = leading_whitespace(line_without_newline, 0);
        if let Some(marker) = metadata_open {
            quote_open_depth = 0;
            if is_metadata_block_closing(line_without_newline, marker) {
                metadata_open = None;
                hold_after_metadata = true;
                metadata_definition_start = None;
                at_block_start = true;
            }
            paragraph_term_indent = None;
            continue;
        }
        if hold_after_metadata {
            quote_open_depth = 0;
            if is_markdown_blank(line_without_newline) {
                at_block_start = true;
                footnote_open = false;
                metadata_definition_start = None;
                continue;
            }
            // Reference definitions are hidden and do not add a separator
            // before the following block, so keep holding the chunk until a
            // visible block arrives. An indented definition after another
            // definition is measured relative to that definition's base, as
            // in the main definition scan below.
            let definition_base_indent = if was_after_reference_definition {
                line_indent
            } else {
                0
            };
            let reference_definition_end =
                reference_definition_line_end_at(&markdown[line_start..], definition_base_indent)
                    .or_else(|| {
                        was_after_reference_definition.then(|| {
                            following_reference_definition_line_end(&markdown[line_start..])
                        })?
                    });
            let continues_definition_run = reference_definition_end.is_none()
                && was_after_reference_definition
                && metadata_definition_start
                    .is_some_and(|start| is_reference_definition_chunk(&markdown[start..line_end]));
            if let Some(consumed) = reference_definition_end {
                if metadata_definition_start.is_none() {
                    metadata_definition_start = Some(line_start);
                }
                reference_definition_until = line_start + consumed;
                // A reference definition acts as paragraph content for lazy
                // continuations; a following type-7 HTML block or list marker
                // must see the state a normal definition produces.
                at_block_start = false;
                after_reference_definition = true;
                continue;
            }
            if continues_definition_run {
                // A continuation line (such as an indented title) of the
                // hidden definition run is part of the preceding definitions,
                // so keep holding the chunk until visible content arrives.
                reference_definition_until = line_end;
                at_block_start = false;
                after_reference_definition = true;
                continue;
            }
            let (quote_depth, quote_rest, _) =
                strip_blockquote_markers_with_column(line_without_newline, usize::MAX);
            let hidden_line = if quote_depth > 0 {
                quote_rest
            } else {
                line_without_newline
            };
            let hidden_footnote_content = footnote_definition_content(hidden_line).map(|content| {
                let (_, content) = strip_blockquote_markers(content, usize::MAX);
                content.trim_start()
            });
            let hidden_footnote_reference = hidden_footnote_content
                .is_some_and(|content| reference_definition_line_end_at(content, 0).is_some());
            if is_empty_footnote_definition(hidden_line) || hidden_footnote_reference {
                // The definition is hidden, so keep holding the chunk, but
                // track it as a footnote container opener so following
                // indented blocks keep their footnote context. A quoted
                // hidden definition (for example `> [^1]:`) is still inside
                // the blockquote whose following visible block must stay in
                // the same chunk as the metadata.
                footnote_open = true;
                at_block_start = true;
                paragraph_term_indent = None;
                quote_paragraph_open = false;
                quote_open_depth = 0;
                continue;
            }
            hold_after_metadata = false;
            metadata_definition_start = None;
        }
        let rewrite_fence = |mut fence: FenceMarker, line_index: usize| -> FenceMarker {
            if let Some(rewrite) = nested_fence_scan
                .rewrites
                .get(line_index)
                .copied()
                .flatten()
            {
                fence.character = rewrite.char;
                fence.length = rewrite.new_len;
            }
            fence
        };
        if let Some((top, top_index)) = open_fences.last().copied() {
            quote_open_depth = 0;
            let container_ended = !is_markdown_blank(line_without_newline)
                && line_indent < top.base_indent
                && (list_stack
                    .iter()
                    .any(|&(_, content_indent, _)| content_indent > line_indent)
                    || definition_stack
                        .last()
                        .is_some_and(|&content_indent| content_indent > line_indent));
            if container_ended {
                // A non-blank line indented less than the list ends the
                // container and the fence nested inside it. Let the line fall
                // through so a fence opener at top level is not mistaken for a
                // closing fence.
                let continues_definition_item = definition_item_content(line_without_newline)
                    .is_some_and(|(_, content_indent, _)| {
                        definition_stack.last().is_some_and(|&open_content_indent| {
                            open_content_indent > line_indent
                                && open_content_indent == content_indent
                        })
                    });
                let continues_list_item =
                    list_item_content(line_without_newline).is_some_and(|(marker_indent, _, _)| {
                        list_stack.iter().enumerate().any(
                            |(index, &(open_marker_indent, content_indent, _))| {
                                if content_indent <= line_indent {
                                    return false;
                                }
                                if open_marker_indent == marker_indent {
                                    return true;
                                }
                                // A sibling item may be indented up to three
                                // columns past its parent container and still
                                // belong to the same list.
                                let parent_container_indent = index
                                    .checked_sub(1)
                                    .and_then(|parent| list_stack.get(parent))
                                    .map_or(0, |&(_, parent_content_indent, _)| {
                                        parent_content_indent
                                    });
                                (parent_container_indent..=parent_container_indent + 3)
                                    .contains(&marker_indent)
                            },
                        )
                    });
                while open_fences
                    .last()
                    .is_some_and(|(fence, _)| fence.base_indent > line_indent)
                {
                    if let Some((_, opener_index)) = open_fences.pop() {
                        stale_nested_fence_openers.push(opener_index);
                    }
                }
                while list_stack
                    .last()
                    .is_some_and(|&(_, content_indent, _)| content_indent > line_indent)
                {
                    list_stack.pop();
                }
                while !continues_definition_item
                    && definition_stack
                        .last()
                        .is_some_and(|&content_indent| content_indent > line_indent)
                {
                    definition_stack.pop();
                }
                if list_stack.is_empty() && definition_stack.is_empty() && !footnote_open {
                    // The closed fence belongs with the previous container
                    // chunk; the current line starts a new top-level block,
                    // unless it is a sibling item in the same list so ordered
                    // list numbering must stay in the same chunk.
                    if !boundaries_blocked {
                        deferred_boundary = None;
                        // A fence line that the normalization scan paired as
                        // the closer of an earlier (possibly widened) opener is
                        // code content in the normalized output rather than a
                        // real container fence, so its container ending here
                        // must not split the still-open code block.
                        let top_is_scanned_closer = nested_fence_scan
                            .closed_opener_line
                            .get(top_index)
                            .copied()
                            .flatten()
                            .is_some();
                        // The current line may itself close an earlier
                        // normalized opener (for example a widened opener
                        // inside an ended HTML block). Splitting before it
                        // would leave that opener unpaired and un-widened, so
                        // keep it with the open normalized fence.
                        let line_closes_scanned_opener = nested_fence_scan
                            .closed_opener_line
                            .get(index)
                            .copied()
                            .flatten()
                            .is_some();
                        if !continues_list_item
                            && !nested_fence_blocks
                            && !top_is_scanned_closer
                            && !line_closes_scanned_opener
                        {
                            last_boundary = Some(line_start);
                        }
                    }
                }
                if nested_fence_open {
                    nested_fence_container_ended = true;
                    nested_fence_release_paragraphs = 0;
                    if !nested_fence_hold_released
                        && !nested_fence_from_container_continuation
                        && !nested_fence_indented
                        && !nested_fence_fence_like_after_end
                        && nested_fence_can_release_hold(line_without_newline)
                        && !nested_fence_line
                    {
                        nested_fence_hold_released = true;
                    }
                    nested_fence_blocks = nested_fence_open
                        && (!nested_fence_hold_released || nested_fence_needs_opener_rewrite);
                }
                at_block_start = true;
                in_indented_code = false;
            } else {
                if let Some(fence) = parse_fence_opener_at(line_without_newline, top.base_indent) {
                    let fence = rewrite_fence(fence, index);
                    if !fence.has_info
                        && fence.character == top.character
                        && fence.length >= top.length
                        && fence.closes_fence
                    {
                        let raw_closed_opener = nested_fence_scan
                            .closed_opener_line
                            .get(index)
                            .copied()
                            .flatten();
                        let closed_opener = raw_closed_opener.filter(|opener_line| {
                            !stale_nested_fence_openers.contains(opener_line)
                        });
                        if let Some(rewrite) = raw_closed_opener
                            .filter(|opener_line| stale_nested_fence_openers.contains(opener_line))
                            .and_then(|_| nested_fence_scan.rewrites.get(index).copied().flatten())
                        {
                            // The normalization scan paired this line with a
                            // container fence that already ended; its rewrite
                            // widens this closer into a fresh opener, so keep
                            // it open instead of closing the boundary fence.
                            let mut rewritten = fence;
                            rewritten.character = rewrite.char;
                            rewritten.length = rewrite.new_len;
                            open_fences.push((rewritten, index));
                        } else if closed_opener.is_some_and(|opener_line| {
                            opener_line != top_index
                                && open_fences
                                    .iter()
                                    .any(|&(_, open_index)| open_index == opener_line)
                        }) {
                            // The normalization scan closed a different, nested
                            // frame on this line, so the outer fence is still
                            // open in the normalized output. A scan opener the
                            // boundary scan never opened came from a dedented
                            // container line and cannot keep this fence open.
                        } else if closed_opener.is_none()
                            && nested_fence_open
                            && nested_fence_scan
                                .fence_info
                                .get(top_index)
                                .is_some_and(Option::is_some)
                            && nested_fence_needs_opener_rewrite
                        {
                            // The normalization scan still tracks the boundary
                            // fence's opener and needs an opener rewrite, so the
                            // boundary fence remains open in the normalized
                            // output. An opener recognized outside a stale frame
                            // from an ended container is not tracked by that scan
                            // and cannot keep the boundary fence open.
                        } else {
                            open_fences.pop();
                            if open_fences.is_empty() {
                                if !nested_fence_blocks && !boundaries_blocked {
                                    if list_stack.is_empty()
                                        && definition_stack.is_empty()
                                        && !footnote_open
                                    {
                                        last_boundary = Some(line_end);
                                    } else {
                                        deferred_boundary = Some(line_end);
                                    }
                                }
                                at_block_start = true;
                            }
                        }
                    } else if let Some(outer_pos) = (!fence.has_info && fence.closes_fence)
                        .then(|| {
                            open_fences.iter().position(|&(outer, _)| {
                                outer.character == fence.character && fence.length >= outer.length
                            })
                        })
                        .flatten()
                    {
                        // Fences do not nest in rendered markdown: a closer
                        // matching an outer open fence ends that code block and
                        // makes any nested normalization frames above it plain
                        // content, even when the normalization scan pairs a
                        // later line with the outer opener.
                        open_fences.truncate(outer_pos);
                        if open_fences.is_empty() {
                            if !nested_fence_blocks && !boundaries_blocked {
                                if list_stack.is_empty()
                                    && definition_stack.is_empty()
                                    && !footnote_open
                                {
                                    last_boundary = Some(line_end);
                                } else {
                                    deferred_boundary = Some(line_end);
                                }
                            }
                            at_block_start = true;
                        }
                    } else if nested_fence_line
                        && (if index == 0 {
                            !initial_nested_fences.stack.is_empty()
                        } else {
                            nested_fence_scan
                                .open_after_line
                                .get(index - 1)
                                .copied()
                                .unwrap_or(false)
                        })
                    {
                        // Only track nested fence-like lines that the
                        // normalization scan also treats as openers in an
                        // already open fence; a fence-like content line inside
                        // a fence the scan does not track must not close the
                        // outer fence early.
                        open_fences.push((rewrite_fence(fence, index), index));
                    }
                }
                paragraph_term_indent = None;
                continue;
            }
        }

        if let Some(kind) = html_block {
            quote_open_depth = 0;
            let container_ended = html_block_container_indent.is_some_and(|container_indent| {
                !is_markdown_blank(line_without_newline) && line_indent < container_indent
            });
            if !container_ended && !kind.closes_on(line_without_newline) {
                html_block_last_line_was_fence_like =
                    is_nested_fence_like_line(line_without_newline);
                paragraph_term_indent = None;
                continue;
            }
            let fence_line_ended_html_block = html_block_last_line_was_fence_like;
            html_block = None;
            html_block_container_indent = None;
            html_block_last_line_was_fence_like = false;
            if nested_fence_open && !fence_line_ended_html_block {
                nested_fence_container_ended = true;
                nested_fence_release_paragraphs = 0;
                if !nested_fence_hold_released
                    && !nested_fence_from_container_continuation
                    && !nested_fence_indented
                    && !nested_fence_fence_like_after_end
                    && nested_fence_can_release_hold(line_without_newline)
                    && !nested_fence_line
                {
                    nested_fence_hold_released = true;
                }
                nested_fence_blocks = nested_fence_open
                    && (!nested_fence_hold_released || nested_fence_needs_opener_rewrite);
            } else if nested_fence_open {
                // The HTML block ended on a fence-like line, so the
                // normalization scan keeps that opener open. An unrelated
                // container ending must not release the hold for it before
                // later fences decide whether to widen the opener.
                nested_fence_fence_like_after_end = true;
                nested_fence_blocks = true;
            }
            if container_ended {
                at_block_start = true;
            } else if !is_markdown_blank(line_without_newline) {
                at_block_start = true;
                paragraph_term_indent = None;
                continue;
            }
            // Block-tag HTML blocks end before a blank line; fall through so
            // the blank-line boundary logic can record a safe split point.
        }

        if top_level_table {
            quote_open_depth = 0;
            // Table body rows strip all leading whitespace before checking
            // for paragraph interrupts, so indented code and other indented
            // block openers end the table instead of becoming rows.
            let (indent_bytes, _) = leading_whitespace(line_without_newline, 0);
            let table_content = &line_without_newline[indent_bytes..];
            if is_markdown_blank(table_content) || starts_non_definition_block(table_content) {
                top_level_table = false;
            } else {
                // Table rows are literal table content until a blank line or
                // another block starts. Keep the following line at a block
                // start so list items are recognized after the table ends.
                at_block_start = true;
                paragraph_term_indent = None;
                continue;
            }
        }

        if container_table {
            let (indent_bytes, line_indent) = leading_whitespace(line_without_newline, 0);
            let container_indent = list_stack
                .last()
                .map(|&(_, content, _)| content)
                .into_iter()
                .chain(definition_stack.last().copied())
                .max()
                .unwrap_or(0);
            let table_content = &line_without_newline[indent_bytes..];
            if line_indent < container_indent
                || is_markdown_blank(table_content)
                || starts_non_definition_block(table_content)
            {
                container_table = false;
            } else {
                at_block_start = true;
                paragraph_term_indent = None;
                continue;
            }
        }

        if is_markdown_blank(line_without_newline) {
            let open_quote_before_blank = quote_open_depth > 0 || quote_paragraph_open;
            quote_block = None;
            quote_paragraph_open = false;
            quote_open_depth = 0;
            quote_list_content_indent = None;
            // Blank lines inside an indented code block belong to that block;
            // splitting there would render one block as two framed blocks.
            // Blank lines inside a list keep its nesting context open; wait for
            // the next non-blank line before accepting the boundary. A blank
            // line indented by a full tab stop after a reference definition is
            // consumed differently by the parser, which emits a leading break
            // instead of treating it as an ordinary block boundary. An empty
            // list item cannot span a blank line, so a following indented line
            // is measured against the enclosing container, where four columns
            // start an indented code block that the blank line stays inside.
            let after_empty_list_item = list_stack
                .last()
                .is_some_and(|&(_, _, has_content)| !has_content);
            // A blank line after an open blockquote paragraph can belong to
            // an indented code block whose opener was tracked under stale
            // quote state (for example after a blockquote list item). The
            // same deferral keeps a released nested fence open while an
            // indented code block follows: a fence-like line inside that code
            // block can still widen the earlier opener, so splitting here
            // would emit the unrewritten opener. Wait until the next non-blank
            // line is known: an indented continuation keeps the blank line
            // inside that code block, while any other block makes the blank
            // line a safe boundary.
            let defer_blank_before_indented_code = (open_quote_before_blank
                || footnote_open
                || (nested_fence_open && !nested_fence_blocks))
                && lines[index + 1..]
                    .iter()
                    .find_map(|next| {
                        let content = next.strip_suffix('\n')?;
                        let content = content.trim_end_matches('\r');
                        (!is_markdown_blank(content)).then_some(content)
                    })
                    .is_none_or(|next| leading_whitespace(next, 0).1 >= 4);
            // A boundary at the end of the pending buffer may be followed by
            // a fence line that widens the open normalized fence opener, so
            // wait until the next complete line arrives before splitting here.
            let trailing_released_nested_fence = nested_fence_open
                && !nested_fence_blocks
                && !lines[index + 1..].iter().any(|next| next.ends_with('\n'));
            if !in_indented_code
                && open_fences.is_empty()
                && (line_indent < 4 || after_empty_list_item)
                && !nested_fence_blocks
                && !boundaries_blocked
                && !trailing_released_nested_fence
            {
                if list_stack.is_empty() && definition_stack.is_empty() {
                    if !defer_blank_before_indented_code {
                        last_boundary = Some(line_end);
                        // A blank line at the footnote container's top ends an
                        // old-style footnote before the next non-blank line.
                        footnote_open = false;
                    }
                } else {
                    deferred_boundary = Some(line_end);
                }
            }
            if was_after_reference_definition && reference_definition_term_indent.is_some() {
                paragraph_term_indent = reference_definition_term_indent;
                reference_definition_term_indent = None;
            }
            last_line_blank = true;
            at_block_start = true;
            continue;
        }

        // An empty list item cannot span a blank line unless the next line
        // continues the same list. Wait to see that line before deciding so a
        // following list item keeps the list (and its numbering) open, while
        // any other block closes the empty item and accepts the blank-line
        // boundary. This must run before computing the container indent so a
        // dedented line after the closed item is measured at the surviving
        // container level (for example, a four-space indented code block at
        // top level).
        // An empty list item cannot span a blank line. Even when the blank-line
        // boundary itself is deferred (for example by a pending nested fence),
        // a following non-list line still closes the empty item before its
        // indentation is measured.
        if (deferred_boundary.is_some() || preceded_by_blank)
            && list_stack
                .last()
                .is_some_and(|&(_, _, has_content)| !has_content)
        {
            let continues_list =
                list_item_content(line_without_newline).is_some_and(|(marker_indent, _, _)| {
                    list_stack
                        .last()
                        .is_some_and(|&(top_marker, top_content_indent, _)| {
                            let container_indent = list_stack
                                .len()
                                .checked_sub(2)
                                .and_then(|index| list_stack.get(index))
                                .map_or(0, |&(_, content_indent, _)| content_indent);
                            let same_level =
                                (container_indent..=container_indent + 3).contains(&marker_indent);
                            same_level
                                || top_marker == marker_indent
                                || marker_indent >= top_content_indent
                        })
                });
            if !continues_list {
                while list_stack
                    .last()
                    .is_some_and(|&(_, _, has_content)| !has_content)
                {
                    list_stack.pop();
                }
                if list_stack.is_empty() && definition_stack.is_empty() && !boundaries_blocked {
                    if footnote_open {
                        deferred_boundary = None;
                    } else if let Some(boundary) = deferred_boundary.take() {
                        last_boundary = Some(boundary);
                    }
                }
                at_block_start = true;
            } else {
                // An empty item cannot span a blank line, so the following
                // marker starts a sibling item in the enclosing list rather
                // than nesting inside the empty item.
                while list_stack
                    .last()
                    .is_some_and(|&(_, _, has_content)| !has_content)
                {
                    list_stack.pop();
                }
            }
        }

        let mut container_indent = list_stack
            .last()
            .map(|&(_, content, _)| content)
            .into_iter()
            .chain(definition_stack.last().copied())
            .max()
            .unwrap_or(0);
        let indented = line_indent >= container_indent.saturating_add(4);
        let line_in_quote = strip_blockquote_markers_with_column_and_open_depth_and_container(
            line_without_newline,
            usize::MAX,
            quote_open_depth,
            container_indent,
        )
        .0 > 0;
        // A blockquote opened by the previous line inside the same container
        // ends at this unquoted line, so the container starts a new block here
        // even though `at_block_start` is still false. A metadata delimiter at
        // the container's content indent therefore opens a (possibly empty)
        // metadata block instead of rendering as a thematic break, and a
        // reference definition starts a new hidden block.
        let quoted_block_ended_here = !line_in_quote
            && index
                .checked_sub(1)
                .and_then(|previous| lines.get(previous))
                .is_some_and(|previous| {
                    let previous = previous.strip_suffix('\n').unwrap_or(previous);
                    let previous = previous.trim_end_matches('\r');
                    let content = list_item_content(previous)
                        .map(|(_, _, content)| content)
                        .or_else(|| {
                            definition_item_content(previous).map(|(_, _, content)| content)
                        })
                        .unwrap_or(previous);
                    strip_blockquote_markers(content, usize::MAX).0 > 0
                });
        if in_indented_code && !indented {
            in_indented_code = false;
            at_block_start = true;
        }

        // Indented code lines are literal content: do not let block
        // constructs inside them (such as `- item`) open lists or other
        // containers that would change the container indent and end the
        // code block at the next blank line.
        let continues_open_quote = quote_open_depth > 0
            && !in_indented_code
            && strip_blockquote_markers_with_column_and_open_depth_and_container(
                line_without_newline,
                usize::MAX,
                quote_open_depth,
                container_indent,
            )
            .0 > 0;
        if indented
            && !continues_open_quote
            && (in_indented_code
                // An indented line at a block start inside a container starts
                // an indented code block (for example after a quoted fence
                // inside a definition); a following dedented line at the
                // container indent then starts a new block.
                // A reference definition keeps a lazy paragraph open, so a
                // following indented line is paragraph continuation text
                // rather than indented code.
                || (at_block_start && !was_after_reference_definition)
                // A quoted metadata block ends at this unquoted indented line,
                // so it starts an indented code block at the surviving level
                // even though the blockquote kept `at_block_start` false.
                || (quoted_block_ended_here
                    && !quote_paragraph_open
                    && !was_after_reference_definition)
                // An empty definition item (`: `) leaves no paragraph behind
                // while `at_block_start` is still false on the next line, so
                // an indented line starts an indented code block inside the
                // definition container.
                || (after_empty_definition_marker && !definition_stack.is_empty()))
        {
            in_indented_code = true;
            quote_paragraph_open = false;
            quote_open_depth = 0;
            quote_block = None;
            quote_list_content_indent = None;
            for (_, content_indent, has_content) in &mut list_stack {
                if *content_indent <= line_indent {
                    *has_content = true;
                }
            }
            // Indented code inside an open container is stripped relative to
            // the container's content indent. A blank-line boundary before it
            // would reparse the code at top level (or inside fewer containers)
            // and keep the container-indent spaces as leading code content.
            if !boundaries_blocked {
                deferred_boundary = None;
            }
            paragraph_term_indent = None;
            at_block_start = false;
            continue;
        }

        // An old-style footnote definition nested inside a list or definition
        // container ends once that container ends and the next line is
        // dedented below the footnote's container indent.
        if footnote_open
            && footnote_container_indent > 0
            && definition_stack.is_empty()
            && list_stack.is_empty()
            && line_indent < footnote_container_indent
        {
            footnote_open = false;
        }
        // A footnote definition can be indented relative to the surviving
        // outer container while a deeper nested list item on the same line
        // is dedented; measure it against the surviving list/definition
        // indent rather than the innermost open item.
        let footnote_base_indent = list_stack
            .iter()
            .rev()
            .map(|&(_, content, _)| content)
            .find(|&content| content <= line_indent)
            .into_iter()
            .chain(
                definition_stack
                    .iter()
                    .rev()
                    .copied()
                    .find(|&content| content <= line_indent),
            )
            .max()
            .unwrap_or(0);
        if is_footnote_definition_at(line_without_newline, footnote_base_indent) {
            footnote_open = true;
            footnote_container_indent = footnote_base_indent;
            if footnote_definition_starts_indented_code(line_without_newline) {
                in_indented_code = true;
                if !boundaries_blocked {
                    deferred_boundary = None;
                }
                paragraph_term_indent = None;
                at_block_start = false;
                quote_open_depth = 0;
                quote_paragraph_open = false;
                // Fall through to the container tracking below so this new
                // block closes a list or definition item from the prior line.
            }
        }

        let container_block_start = at_block_start
            || was_after_reference_definition
            || after_empty_list_markers
            || list_stack
                .last()
                .is_some_and(|&(_, _, has_content)| !has_content);
        let definition_item =
            definition_item_content(line_without_newline).filter(|(marker_indent, _, _)| {
                // A definition marker dedented below every open list item
                // closes those list containers instead of continuing a
                // definition list nested inside them. It can still continue
                // an outer definition list after the nested containers end.
                let survives_list_container = list_stack
                    .iter()
                    .any(|&(_, content_indent, _)| content_indent <= *marker_indent);
                let dedents_below_list = !list_stack.is_empty()
                    && list_stack
                        .iter()
                        .all(|&(_, content_indent, _)| content_indent > *marker_indent);
                let survives_list_close = dedents_below_list
                    && definition_stack.iter().any(|&definition_content| {
                        list_stack
                            .iter()
                            .all(|&(_, content_indent, _)| definition_content <= content_indent)
                    });
                !(quote_paragraph_open && !line_in_quote)
                    && (list_stack.is_empty() || survives_list_container || survives_list_close)
                    && (!definition_stack.is_empty()
                        || paragraph_term_indent
                            .is_some_and(|term_indent| *marker_indent >= term_indent))
            });
        if let Some((marker_indent, content_indent, content)) = definition_item {
            // A definition marker that dedented below every open list item
            // closes those nested list containers before it starts the next
            // definition item in the outer definition list.
            let closes_nested_list = !list_stack.is_empty()
                && list_stack
                    .iter()
                    .all(|&(_, content_indent, _)| content_indent > marker_indent);
            if closes_nested_list {
                while let Some((_, closed_content_indent, _)) = list_stack.pop() {
                    while definition_stack.last().is_some_and(|&definition_content| {
                        definition_content > closed_content_indent
                    }) {
                        definition_stack.pop();
                    }
                }
                at_block_start = true;
                quote_paragraph_open = false;
                quote_open_depth = 0;
                quote_block = None;
            }
            while definition_stack
                .last()
                .is_some_and(|&content_indent| content_indent > marker_indent)
            {
                definition_stack.pop();
            }
            definition_stack.push(content_indent);
            previous_was_empty_definition_marker = content.trim().is_empty();
            // Definition padding beyond four columns collapses to one column,
            // leaving an indented code block as the item's content, so a
            // following dedented line at the container indent starts a new
            // block (such as a metadata delimiter).
            if !content.trim().is_empty() && leading_whitespace(content, 0).1 > 0 {
                in_indented_code = true;
                at_block_start = false;
                quote_open_depth = 0;
                quote_paragraph_open = false;
                quote_block = None;
                quote_list_content_indent = None;
            }
            if !boundaries_blocked {
                deferred_boundary = None;
            }
        } else if let Some(content_indent) = definition_stack.last().copied() {
            let indent = leading_whitespace(line_without_newline, 0).1;
            if indent >= content_indent {
                if !boundaries_blocked {
                    deferred_boundary = None;
                }
            } else if (starts_non_definition_block(line_without_newline)
                // A dedented block-start line with no tentative paragraph term
                // leaves the definition item after a closed block (such as a
                // lazy quoted footnote fence), so a following paragraph starts
                // outside the definition list.
                || (at_block_start && paragraph_term_indent.is_none()))
                // A hidden link reference definition inside the definition
                // item does not close it; pulldown-cmark keeps the container
                // open across the hidden definition line.
                && reference_definition_line_end_at(line_without_newline, content_indent).is_none()
                // A quoted line after a quoted empty footnote stays inside
                // its enclosing container, and an unquoted fence, empty
                // footnote, or lazy paragraph continuation stays lazily inside
                // the quoted footnote; none close an open definition item.
                && !(previous_line_in_lazy_quoted_footnote_chain
                    && (strip_blockquote_markers(line_without_newline, usize::MAX).0 > 0
                        || parse_fence_opener(line_without_newline).is_some()
                        || is_empty_footnote_definition(line_without_newline)
                        // An HTML block lazily continued by the quoted empty
                        // footnote still belongs to the open definition item.
                        || HtmlBlockKind::opens_on(line_without_newline, true).is_some()
                        || !starts_non_definition_block(line_without_newline)))
            {
                while definition_stack
                    .last()
                    .is_some_and(|&content_indent| content_indent > indent)
                {
                    definition_stack.pop();
                }
                if definition_stack.is_empty() && list_stack.is_empty() {
                    if !boundaries_blocked {
                        if footnote_open {
                            deferred_boundary = None;
                        } else if let Some(boundary) = deferred_boundary.take() {
                            last_boundary = Some(boundary);
                        }
                    }
                } else if !definition_stack.is_empty() && !boundaries_blocked {
                    deferred_boundary = None;
                }
                at_block_start = true;
            }
        }

        let open_list_content_indent = list_stack.last().map(|&(_, content, _)| content);
        // A list item can start on the footnote definition line itself.
        // pulldown-cmark keeps following indented blocks inside the footnote
        // container, so track the inline list; otherwise the first blank line
        // splits the footnote and its continuation is parsed as a top-level
        // definition item.
        let inline_footnote_list_item = footnote_definition_inline_content(line_without_newline)
            .and_then(list_item_content)
            .is_some();
        let list_item_candidate = list_item_content(line_without_newline).or_else(|| {
            footnote_definition_inline_content(line_without_newline).and_then(list_item_content)
        });
        let list_item = list_item_candidate.filter(|(marker_indent, _, _)| {
            // A marker that closes a deeper list item is measured against the
            // surviving container. If it is indented four columns past that
            // container, the parser treats it as indented code instead of a
            // new list item.
            let surviving_list_indent = list_stack
                .iter()
                .rev()
                .map(|&(_, content_indent, _)| content_indent)
                .find(|&content_indent| content_indent <= *marker_indent)
                .unwrap_or(0);
            let surviving_definition_indent = definition_stack
                .last()
                .copied()
                .filter(|&content_indent| content_indent <= *marker_indent)
                .unwrap_or(0);
            let surviving_container_indent = surviving_list_indent.max(surviving_definition_indent);
            *marker_indent < surviving_container_indent.saturating_add(4)
                && !is_thematic_break_at(line_without_newline, surviving_container_indent)
                && !is_table_delimiter_after_header_line(&lines, index, line_without_newline)
                && !indented
                && (at_block_start
                    || inline_footnote_list_item
                    || after_empty_list_markers
                    || list_item_interrupts_paragraph(line_without_newline)
                    || (quote_paragraph_open && !line_in_quote)
                    // A marker indented less than the open item's content ends the
                    // container, so it starts a new list even when an ordered list
                    // does not start at 1 and therefore cannot interrupt a paragraph.
                    || open_list_content_indent
                        .is_some_and(|content_indent| *marker_indent < content_indent))
        });
        let mut list_item_quote_block: Option<QuoteBlockState> = None;
        if let Some((marker_indent, content_indent, content)) = list_item {
            previous_was_empty_list_marker = is_empty_list_marker_line(line_without_newline);
            if inline_footnote_list_item {
                // A footnote definition line starts a new block, so any open
                // list whose content indent extends past the line's own indent
                // ends here (for example `1. - x` followed by `[^1]: - y`).
                // Its inline list item must not be nested under that stale
                // list container.
                let line_indent = leading_whitespace(line_without_newline, 0).1;
                while list_stack
                    .last()
                    .is_some_and(|&(_, content_indent, _)| content_indent > line_indent)
                {
                    list_stack.pop();
                }
            }
            if !line_in_quote {
                let (content_quote_depth, content_quote_rest, content_quote_column) =
                    strip_blockquote_markers_with_column(content, usize::MAX);
                if content_quote_depth > 0 {
                    quote_paragraph_open = blockquote_line_continues_paragraph_at(
                        content_quote_depth,
                        content_quote_rest,
                        content_quote_column,
                        false,
                    );
                    quote_open_depth = content_quote_depth;
                    // A list item whose blockquote content starts an HTML or
                    // fenced block keeps that block open for following quoted
                    // lines; otherwise those lines could look like a new
                    // paragraph and let an unquoted line lazily continue it.
                    let (quote_indent_bytes, quote_indent) =
                        leading_whitespace(content_quote_rest, content_quote_column);
                    let quote_content = if quote_indent <= 3 {
                        &content_quote_rest[quote_indent_bytes..]
                    } else {
                        content_quote_rest
                    };
                    if let Some(opener) =
                        parse_fence_opener_at_from(content_quote_rest, 0, content_quote_column)
                    {
                        list_item_quote_block = Some(QuoteBlockState::Fence {
                            opener,
                            depth: content_quote_depth,
                        });
                    } else if let Some(kind) = HtmlBlockKind::opens_on(quote_content, true) {
                        if !kind.closes_on(content_quote_rest) {
                            list_item_quote_block = Some(QuoteBlockState::Html {
                                kind,
                                depth: content_quote_depth,
                            });
                        }
                    }
                } else {
                    quote_paragraph_open = false;
                }
            }
            while list_stack
                .last()
                .is_some_and(|&(_, content_indent, _)| content_indent > marker_indent)
            {
                list_stack.pop();
            }
            // Any enclosing list item contains this nested list item.
            for (_, parent_content_indent, has_content) in &mut list_stack {
                if *parent_content_indent <= marker_indent {
                    *has_content = true;
                }
            }
            if let Some(top) = list_stack
                .last_mut()
                .filter(|(marker, _, _)| *marker == marker_indent)
            {
                top.1 = content_indent;
                top.2 = !content.trim().is_empty();
            } else {
                list_stack.push((marker_indent, content_indent, !content.trim().is_empty()));
            }
            // A list item can begin with another list item on the same line
            // (`- - x`), so track the nested content indents as well.
            let mut nested_content = content;
            let mut nested_base_indent = content_indent;
            while let Some((nested_marker_indent, nested_content_indent, nested_rest)) =
                list_item_content(nested_content)
            {
                let nested_marker_indent = nested_base_indent + nested_marker_indent;
                let nested_content_indent = nested_base_indent + nested_content_indent;
                let has_content = !nested_rest.trim().is_empty();
                if let Some(top) = list_stack
                    .last_mut()
                    .filter(|(marker, _, _)| *marker == nested_marker_indent)
                {
                    top.1 = nested_content_indent;
                    top.2 = has_content;
                } else {
                    list_stack.push((nested_marker_indent, nested_content_indent, has_content));
                }
                if !has_content {
                    break;
                }
                nested_content = nested_rest;
                nested_base_indent = nested_content_indent;
            }
            // List-item padding beyond four columns collapses to one column
            // of padding, leaving an indented code block as the item's
            // content (the same rule as definition items). Track that code
            // block so the following line at the item's content indent ends
            // it and starts a new block (such as a metadata delimiter).
            let mut item_content = content;
            while let Some((_, _, nested)) = list_item_content(item_content) {
                item_content = nested;
            }
            if !item_content.trim().is_empty()
                && (leading_whitespace(item_content, 0).1 > 0
                    || footnote_definition_starts_indented_code(item_content))
            {
                in_indented_code = true;
                at_block_start = false;
                quote_open_depth = 0;
                quote_paragraph_open = false;
                quote_block = None;
                quote_list_content_indent = None;
            }
            if !boundaries_blocked {
                deferred_boundary = None;
            }
        } else if !list_stack.is_empty() {
            let indent = leading_whitespace(line_without_newline, 0).1;
            // A non-blank line that is not a new block can be a lazy
            // continuation of the open list item's paragraph, keeping the
            // list (and ordered-list numbering) alive across a later blank
            // line.
            let surviving_container_indent = list_stack
                .iter()
                .rev()
                .map(|&(_, content_indent, _)| content_indent)
                .filter(|&content_indent| content_indent <= indent)
                .chain(
                    definition_stack
                        .last()
                        .copied()
                        .filter(|&content_indent| content_indent <= indent),
                )
                .max()
                .unwrap_or(0);
            // A delimiter closing a pending metadata block ends any
            // container opened inside it, so it cannot lazily continue the
            // item's paragraph even if quoted content left a paragraph open.
            let lazy_continuation = deferred_boundary.is_none()
                && !preceded_by_blank
                && !closes_pending_metadata_opener
                && (paragraph_term_indent.is_some()
                    || quote_paragraph_open
                    || was_after_reference_definition
                    || previous_line_in_lazy_quoted_footnote_chain)
                && (!starts_non_definition_block_after_paragraph_at(
                    line_without_newline,
                    surviving_container_indent,
                ) || (previous_line_in_lazy_quoted_footnote_chain
                    && (strip_blockquote_markers(line_without_newline, usize::MAX).0 > 0
                        // An unquoted footnote definition after a quoted
                        // footnote stays lazily inside the quoted container
                        // (and its enclosing list) instead of closing the list.
                        || is_footnote_definition(line_without_newline)
                        // An unquoted fence after a quoted empty footnote is
                        // lazily inside that quoted container (and its enclosing
                        // list) and closes as soon as the next unquoted line
                        // arrives, so it must not close the list container.
                        || parse_fence_opener(line_without_newline).is_some()
                        // An unquoted thematic break after a quoted empty
                        // footnote stays lazily inside that quoted footnote
                        // (and its enclosing list) instead of closing the
                        // list container.
                        || is_thematic_break(line_without_newline)
                        // An unquoted HTML block after a quoted empty footnote
                        // stays lazily inside that quoted footnote (and its
                        // enclosing list) instead of closing the list container.
                        || HtmlBlockKind::opens_on(line_without_newline, true).is_some())));
            if lazy_continuation {
                if let Some(top) = list_stack.last_mut() {
                    top.2 = true;
                }
            } else {
                let mut closed_item = false;
                while list_stack
                    .last()
                    .is_some_and(|&(_, content, _)| content > indent)
                {
                    let Some((_, content_indent, _)) = list_stack.pop() else {
                        break;
                    };
                    // Definition items nested inside the closed list item end
                    // with it instead of surviving as a stale container.
                    while definition_stack
                        .last()
                        .is_some_and(|&definition_content| definition_content > content_indent)
                    {
                        definition_stack.pop();
                    }
                    closed_item = true;
                }
                line_closed_list_item = closed_item;
                if list_stack.is_empty() {
                    at_block_start = true;
                    // The closed list item also ended any blockquote nested
                    // inside it; a quoted list item's open paragraph must
                    // not become a lazy continuation of this dedented line.
                    quote_paragraph_open = false;
                    quote_open_depth = 0;
                    quote_block = None;
                    if definition_stack.is_empty() && !boundaries_blocked {
                        if footnote_open {
                            deferred_boundary = None;
                        } else if let Some(boundary) = deferred_boundary.take() {
                            last_boundary = Some(boundary);
                        }
                    }
                } else {
                    if closed_item {
                        // A blockquote nested in the closed inner item also
                        // ended with it, even when an outer list item stays
                        // open. Its open paragraph must not lazily continue
                        // the dedented line.
                        quote_paragraph_open = false;
                        quote_open_depth = 0;
                    }
                    if !boundaries_blocked {
                        deferred_boundary = None;
                    }
                    for (_, content_indent, has_content) in &mut list_stack {
                        if *content_indent <= indent {
                            *has_content = true;
                        }
                    }
                }
            }
        }

        // A non-blank line can close a container (for example, a dedented
        // line after an empty list item). Re-measure the line at the surviving
        // container level, so a line that lands inside a shallower container
        // opens a block there instead of continuing the closed item's
        // paragraph: a tab-indented blockquote after a nested list item closes
        // is a new empty blockquote, not paragraph text. Re-evaluate indented
        // code at the same level so a following blank-line boundary does not
        // split the code block.
        let surviving_container_indent = list_stack
            .last()
            .map(|&(_, content, _)| content)
            .into_iter()
            .chain(definition_stack.last().copied())
            .max()
            .unwrap_or(0);
        if surviving_container_indent < container_indent {
            container_indent = surviving_container_indent;
            if at_block_start {
                let indented_at_container =
                    line_indent >= surviving_container_indent.saturating_add(4);
                let continues_open_quote = quote_open_depth > 0
                    && strip_blockquote_markers_with_column_and_open_depth_and_container(
                        line_without_newline,
                        usize::MAX,
                        quote_open_depth,
                        surviving_container_indent,
                    )
                    .0 > 0;
                if indented_at_container && !continues_open_quote {
                    in_indented_code = true;
                    quote_open_depth = 0;
                    quote_block = None;
                    if !boundaries_blocked {
                        deferred_boundary = None;
                    }
                    paragraph_term_indent = None;
                    at_block_start = false;
                    continue;
                }
            }
        }

        let (quote_depth, quote_rest, quote_column) =
            strip_blockquote_markers_with_column_and_open_depth_and_container(
                line_without_newline,
                usize::MAX,
                quote_open_depth,
                container_indent,
            );
        // Quoted lines inside a pending metadata opener are metadata content,
        // not paragraph text, so they must not keep a lazy quote paragraph
        // open for a following unquoted line. Only an opener whose blockquote
        // is still open applies: an unquoted line closes that quote, and a
        // later quoted line starts a fresh paragraph (which a following
        // unquoted delimiter cannot underline).
        let in_pending_quoted_metadata_content =
            pending_metadata_openers
                .iter()
                .any(|&(_, _, opener_quote_depth, _)| {
                    opener_quote_depth > 0
                        && quote_open_depth >= opener_quote_depth
                        && quote_depth >= opener_quote_depth
                });
        if quote_block.is_some_and(|block| quote_depth < block.depth()) {
            quote_block = None;
        }
        let (quote_indent_bytes, quote_indent) = leading_whitespace(quote_rest, quote_column);
        let quote_content = if quote_indent <= 3 {
            &quote_rest[quote_indent_bytes..]
        } else {
            quote_rest
        };
        let quote_lazy_continuation = quote_depth == 0
            && quote_open_depth > 0
            && quote_paragraph_open
            && !starts_non_definition_block_after_paragraph_at(
                line_without_newline,
                container_indent,
            );
        // Remember whether this line follows content inside a quoted list
        // item before the indentation update below clears it.
        let quoted_list_at_line_start = quote_list_content_indent;
        let quote_content_base_indent = quote_list_content_indent
            .filter(|&(depth, _)| depth == quote_depth)
            .map_or(0, |(_, content_indent)| content_indent);
        // A quoted line that lazily continues the open paragraph of a list
        // item keeps that item open, so its content indent must survive: a
        // following fence opener indented to it is still inside the item.
        let quote_continues_list_item_paragraph = quote_paragraph_open
            && blockquote_line_continues_paragraph_at_with_base(
                quote_depth,
                quote_rest,
                quote_column,
                true,
                quote_content_base_indent,
            );
        if !quote_lazy_continuation
            && !quote_continues_list_item_paragraph
            && (quote_depth == 0
                || quote_list_content_indent.is_some_and(|(depth, _)| depth != quote_depth))
        {
            quote_list_content_indent = None;
        }
        if !quote_lazy_continuation
            && !quote_continues_list_item_paragraph
            && quote_list_content_indent
                .is_some_and(|(_, content_indent)| quote_indent < content_indent)
        {
            quote_list_content_indent = None;
        }
        // A quoted setext underline (`> -   `) is not an empty list item,
        // even though it has list marker syntax. Recording a list content
        // indent here would rebase a following tab-indented code line inside
        // the quote so it looks like paragraph text and keeps lazy
        // continuations alive after the quote ends.
        if quote_depth > 0
            && quote_indent <= 3
            && !(quote_paragraph_open
                && quote_indent >= quote_content_base_indent
                && is_setext_underline(quote_content))
        {
            if let Some((_, content_indent, _)) = list_item_content(quote_content) {
                quote_list_content_indent = Some((quote_depth, quote_indent + content_indent));
            }
        }
        let quote_fence_base_indent = quote_list_content_indent
            .filter(|&(depth, _)| depth == quote_depth)
            .map_or(0, |(_, content_indent)| content_indent);

        // An unquoted metadata opener after a quoted paragraph starts a new
        // block, even though the blockquote keeps `at_block_start` false for
        // possible lazy continuation lines. Metadata openers inside container
        // blocks (such as list items) are only recognized by pulldown-cmark
        // when a later raw closing delimiter exists, so hold boundaries until
        // that delimiter arrives instead of splitting before it.
        if quote_block.is_none() && !closed_footnote_metadata_opener {
            let (metadata_quote_depth, metadata_quote_rest, metadata_quote_column) =
                strip_blockquote_markers_with_column_and_open_depth_and_container(
                    line_without_newline,
                    usize::MAX,
                    quote_open_depth,
                    container_indent,
                );
            let in_container = !list_stack.is_empty() || !definition_stack.is_empty();
            // A lazy continuation of an open blockquote paragraph is paragraph
            // text, so it cannot open a metadata block.
            let mut footnote_metadata_opener = false;
            let metadata_marker = if metadata_quote_depth == 0 {
                if in_container {
                    let (indent_bytes, indent) = leading_whitespace(line_without_newline, 0);
                    ((indent == container_indent
                        || (indent == 0
                            && (closes_pending_metadata_opener
                                // An unquoted metadata delimiter lazily
                                // continuing a quoted empty footnote stays
                                // inside the quoted footnote container, where a
                                // later closing delimiter can turn it into a
                                // metadata opener.
                                || previous_line_in_lazy_quoted_footnote_chain)))
                        && !quote_lazy_continuation
                        && (container_block_start
                            || line_closed_list_item
                            || after_empty_definition_marker
                            || closes_pending_metadata_opener
                            || (quote_paragraph_open && !line_in_quote)
                            || quoted_block_ended_here
                            || paragraph_term_indent
                                .is_some_and(|term_indent| indent < term_indent)))
                    .then(|| metadata_block_opener(&line_without_newline[indent_bytes..]))
                    .flatten()
                } else {
                    let (_, indent) = leading_whitespace(line_without_newline, 0);
                    // An unquoted setext underline of an open paragraph is
                    // paragraph content, not a metadata block opener, even
                    // when it also closes a pending quoted metadata opener.
                    let open_paragraph_setext_underline = !at_block_start
                        && !quote_paragraph_open
                        && !was_after_reference_definition
                        && !quote_lazy_continuation
                        && is_setext_underline_at(line_without_newline, container_indent);
                    (indent == 0
                        && !quote_lazy_continuation
                        && !open_paragraph_setext_underline
                        && (at_block_start
                            || quote_paragraph_open
                            || was_after_reference_definition
                            || closes_pending_metadata_opener))
                        .then(|| metadata_block_opener(line_without_newline))
                        .flatten()
                }
            } else if !in_container {
                let previous_quote_depth = index
                    .checked_sub(1)
                    .and_then(|previous| lines.get(previous))
                    .and_then(|line| line.strip_suffix('\n'))
                    .map_or(0, |line| {
                        strip_blockquote_markers_with_column_and_open_depth_and_container(
                            line.trim_end_matches('\r'),
                            usize::MAX,
                            quote_open_depth,
                            container_indent,
                        )
                        .0
                    });
                // A shallower quote depth than the previous line closes a nested
                // blockquote (for example `> > quote` followed by `> ---`), so
                // this line starts a new block at the surviving quote level and
                // can open a quoted metadata block.
                let (rest_bytes, rest_indent) =
                    leading_whitespace(metadata_quote_rest, metadata_quote_column);
                let quoted_list_content_indent = quote_list_content_indent
                    .filter(|&(depth, _)| depth == metadata_quote_depth)
                    .map(|(_, content_indent)| content_indent);
                // A metadata delimiter at the quote level after a quoted list
                // item starts a new block even though the blockquote kept a
                // paragraph open for lazy continuation.
                let follows_quoted_list_item = quoted_list_at_line_start
                    .is_some_and(|(depth, _)| depth == metadata_quote_depth);
                let follows_quoted_reference_definition = index
                    .checked_sub(1)
                    .and_then(|previous| lines.get(previous))
                    .is_some_and(|previous| {
                        let (previous_quote_depth, previous_rest, previous_column) =
                            strip_blockquote_markers_with_column(previous, usize::MAX);
                        previous_quote_depth == metadata_quote_depth
                            && reference_definition_line_end_at(previous_rest, previous_column)
                                .is_some()
                    });
                ((at_block_start
                    || metadata_quote_depth != previous_quote_depth
                    || quote_open_depth > metadata_quote_depth
                    || follows_quoted_list_item
                    || follows_quoted_reference_definition)
                    && (rest_indent == 0 || Some(rest_indent) == quoted_list_content_indent))
                    .then(|| metadata_block_opener(&metadata_quote_rest[rest_bytes..]))
                    .flatten()
            } else {
                // A quoted metadata opener inside a list or definition
                // container (for example `  > ---` in a list item) opens a
                // metadata block when the quote starts a block in the
                // container; a quoted paragraph continuation cannot.
                let (rest_bytes, rest_indent) =
                    leading_whitespace(metadata_quote_rest, metadata_quote_column);
                (rest_indent == 0
                    && !quote_lazy_continuation
                    && (container_block_start
                        || at_block_start
                        || line_closed_list_item
                        || after_empty_definition_marker
                        || closes_pending_metadata_opener
                        // A quoted reference definition is hidden and does not
                        // leave a paragraph open in pulldown-cmark, so a
                        // following quoted delimiter starts a new block.
                        || quote_paragraph_is_reference_definition
                        // A quote whose open paragraph is not continuing
                        // starts a block in the container, even after an
                        // unquoted paragraph line inside the same item.
                        || !quote_paragraph_open))
                    .then(|| metadata_block_opener(&metadata_quote_rest[rest_bytes..]))
                    .flatten()
            }
            .or_else(|| {
                list_item
                    .or(definition_item)
                    .and_then(|(_, _, mut content)| {
                        while let Some((_, _, nested)) = list_item_content(content) {
                            content = nested;
                        }
                        let (quote_depth, quote_rest, quote_column) =
                            strip_blockquote_markers_with_column(content, usize::MAX);
                        if quote_depth > 0 {
                            (leading_whitespace(quote_rest, quote_column).1 == 0)
                                .then(|| metadata_block_opener(quote_rest))
                                .flatten()
                        } else {
                            metadata_block_opener(content)
                        }
                    })
                    .or_else(|| {
                        // A list item opened on a quoted line can carry a
                        // metadata delimiter on the same line (for example
                        // `> 1. ---`); treat it as an opener only when the
                        // quote starts a block.
                        if metadata_quote_depth == 0 || quote_indent > 3 {
                            return None;
                        }
                        let previous_quote_depth = index
                            .checked_sub(1)
                            .and_then(|previous| lines.get(previous))
                            .and_then(|line| line.strip_suffix('\n'))
                            .map_or(0, |line| {
                                strip_blockquote_markers_with_column_and_open_depth_and_container(
                                    line.trim_end_matches('\r'),
                                    usize::MAX,
                                    quote_open_depth,
                                    container_indent,
                                )
                                .0
                            });
                        let follows_quoted_list_item = quoted_list_at_line_start
                            .is_some_and(|(depth, _)| depth == metadata_quote_depth);
                        // An ordered list item starting at 1 can interrupt an
                        // open quoted paragraph (for example `> ===` followed
                        // by `> 1. ---`), so its metadata delimiter starts a
                        // new block even though the quote depth is unchanged.
                        let interrupts_quoted_paragraph = quote_paragraph_open
                            && metadata_quote_depth == previous_quote_depth
                            && list_item_interrupts_paragraph(quote_content);
                        if !(at_block_start
                            || metadata_quote_depth != previous_quote_depth
                            || follows_quoted_list_item
                            || interrupts_quoted_paragraph)
                        {
                            return None;
                        }
                        let (_, _, mut content) = list_item_content(quote_content)?;
                        while let Some((_, _, nested)) = list_item_content(content) {
                            content = nested;
                        }
                        let (markers, rest, column) =
                            strip_blockquote_markers_with_column(content, usize::MAX);
                        if markers > 0 {
                            (leading_whitespace(rest, column).1 == 0)
                                .then(|| metadata_block_opener(rest))
                                .flatten()
                        } else {
                            metadata_block_opener(content)
                        }
                    })
                    .or_else(|| {
                        // A footnote definition whose inline content is a
                        // metadata delimiter (for example `[^1]:---`) opens a
                        // metadata block inside the footnote container when a
                        // later closing delimiter exists.
                        let content = footnote_definition_inline_content(line_without_newline)?;
                        let marker = metadata_block_opener(content)?;
                        footnote_metadata_opener = true;
                        Some(marker)
                    })
                    .or_else(|| {
                        // The same footnote metadata opener inside a quoted
                        // line (for example `> [^1]:---`): the footnote
                        // definition starts a block at the quote level.
                        if metadata_quote_depth == 0 {
                            return None;
                        }
                        let (rest_bytes, rest_indent) =
                            leading_whitespace(metadata_quote_rest, metadata_quote_column);
                        let content = &metadata_quote_rest[rest_bytes..];
                        let inner = footnote_definition_inline_content(content)?;
                        let marker = metadata_block_opener(inner)?;
                        let previous_quote_depth = index
                            .checked_sub(1)
                            .and_then(|previous| lines.get(previous))
                            .and_then(|line| line.strip_suffix('\n'))
                            .map_or(0, |line| {
                                strip_blockquote_markers_with_column_and_open_depth_and_container(
                                    line.trim_end_matches('\r'),
                                    usize::MAX,
                                    quote_open_depth,
                                    container_indent,
                                )
                                .0
                            });
                        let quoted_list_content_indent = quote_list_content_indent
                            .filter(|&(depth, _)| depth == metadata_quote_depth)
                            .map(|(_, content_indent)| content_indent);
                        let follows_quoted_list_item = quoted_list_at_line_start
                            .is_some_and(|(depth, _)| depth == metadata_quote_depth);
                        // A quoted reference definition keeps a paragraph
                        // open for lazy continuation, so a following quoted
                        // footnote definition starts a new block at the quote
                        // level even though the quote depth is unchanged.
                        let follows_quoted_reference_definition = index
                            .checked_sub(1)
                            .and_then(|previous| lines.get(previous))
                            .is_some_and(|previous| {
                                let (previous_quote_depth, previous_rest, previous_column) =
                                    strip_blockquote_markers_with_column(previous, usize::MAX);
                                previous_quote_depth == metadata_quote_depth
                                    && reference_definition_line_end_at(
                                        previous_rest,
                                        previous_column,
                                    )
                                    .is_some()
                            });
                        let starts_block = if in_container {
                            rest_indent == 0
                                && !quote_lazy_continuation
                                && (container_block_start
                                    || at_block_start
                                    || line_closed_list_item
                                    || after_empty_definition_marker
                                    || closes_pending_metadata_opener)
                        } else {
                            (rest_indent == 0 || Some(rest_indent) == quoted_list_content_indent)
                                && (at_block_start
                                    || metadata_quote_depth != previous_quote_depth
                                    || quote_open_depth > metadata_quote_depth
                                    || follows_quoted_list_item
                                    || follows_quoted_reference_definition
                                    // A quoted footnote definition interrupts a
                                    // quoted paragraph, so its inline metadata
                                    // delimiter starts a block even while the
                                    // paragraph is open at the same quote level.
                                    || (quote_paragraph_open
                                        && metadata_quote_depth == previous_quote_depth))
                        };
                        if !starts_block {
                            return None;
                        }
                        footnote_metadata_opener = true;
                        Some(marker)
                    })
            });
            if let Some(marker) = metadata_marker {
                let next_line = lines.get(index + 1).and_then(|next| {
                    next.strip_suffix('\n')
                        .map(|content| content.trim_end_matches('\r'))
                });
                if next_line.is_some_and(|next| {
                    !is_markdown_blank(next) && !is_metadata_block_closing(next, marker)
                }) {
                    closed_pending_metadata_block = false;
                    if metadata_quote_depth == 0 && !in_container && !footnote_metadata_opener {
                        metadata_open = Some(marker);
                        at_block_start = false;
                    } else {
                        pending_metadata_openers.push((
                            marker,
                            line_start,
                            metadata_quote_depth,
                            footnote_metadata_opener,
                        ));
                    }
                    paragraph_term_indent = None;
                    quote_paragraph_open = false;
                    quote_open_depth = if quote_depth > 0 { quote_depth } else { 0 };
                    continue;
                }
            }
        }

        let fence_opener = if let Some((_, content_indent, content)) = list_item {
            // A nested list item can open a fence on the same line, for
            // example `- - ```. Track the innermost content indent so the
            // following lines stay inside the fence instead of reparsing as
            // paragraph text and ending the containers early (#3319).
            let mut nested_content = content;
            let mut nested_content_indent = content_indent;
            while let Some((_, next_content_indent, next_content)) =
                list_item_content(nested_content)
            {
                nested_content = next_content;
                nested_content_indent += next_content_indent;
            }
            parse_fence_opener(nested_content).map(|mut fence| {
                fence.base_indent = nested_content_indent;
                fence
            })
        } else if let Some((_, content_indent, content)) = definition_item {
            parse_fence_opener(content).map(|mut fence| {
                fence.base_indent = content_indent;
                fence
            })
        } else if let Some(content) = footnote_definition_inline_content(line_without_newline) {
            // A footnote definition can open a fenced code block inline, for
            // example `[^1]:~~~`, so keep a blank line inside that fence from
            // becoming a stream boundary. Chained empty definitions such as
            // `[^2]: [^1]: ~~~` open the fence the same way.
            parse_fence_opener(content)
        } else {
            let base_indent = list_stack
                .last()
                .map(|&(_, content, _)| content)
                .into_iter()
                .chain(definition_stack.last().copied())
                // A fence following a footnote definition is scoped to the
                // footnote's container until a dedented line closes it.
                .chain(footnote_open.then_some(footnote_container_indent))
                .max()
                .unwrap_or(0);
            parse_fence_opener_at(line_without_newline, base_indent).or_else(|| {
                // A fence line after a quoted empty footnote can still start
                // a lazily quoted fence even when its container's content
                // indent is deeper than the line's own indentation.
                previous_line_in_lazy_quoted_footnote_chain
                    .then(|| parse_fence_opener(line_without_newline))
                    .flatten()
            })
        };
        if let Some(opener) = fence_opener {
            // An empty footnote definition inside a blockquote (`> [^1]:`)
            // lets the following unquoted fence line start inside the quote
            // (lazily), where pulldown-cmark closes that empty quoted fence
            // as soon as the next unquoted line arrives. Treat the line as
            // quoted and already closed so a later fence line opens a fresh
            // top-level fence instead of closing this one.
            let lazy_quoted_footnote_fence =
                quote_depth == 0 && previous_line_in_lazy_quoted_footnote_chain;
            if lazy_quoted_footnote_fence {
                lazy_quoted_footnote_fence_open = true;
                lazy_quoted_footnote_fence_start = Some(index);
                paragraph_term_indent = None;
                continue;
            }
            open_fences.push((rewrite_fence(opener, index), index));
            in_indented_code = false;
            quote_paragraph_open = false;
            quote_open_depth = if quote_depth > 0 { quote_depth } else { 0 };
            at_block_start = false;
            paragraph_term_indent = None;
            continue;
        }

        let html_opener = if let Some((_, content_indent, content)) = list_item {
            // A nested list item can start an HTML block on the same line, for
            // example `- - <!--`. Track the innermost content indent so the
            // following lines stay inside the HTML block until the container
            // ends.
            let mut nested_content = content;
            let mut nested_content_indent = content_indent;
            while let Some((_, next_content_indent, next_content)) =
                list_item_content(nested_content)
            {
                nested_content = next_content;
                nested_content_indent += next_content_indent;
            }
            HtmlBlockKind::opens_on(nested_content, true)
                .map(|kind| (kind, Some(nested_content_indent)))
        } else if let Some((_, content_indent, content)) = definition_item {
            HtmlBlockKind::opens_on(content, true).map(|kind| (kind, Some(content_indent)))
        } else {
            // A line dedented below the innermost open item belongs to the
            // surviving container, so that container's content indent decides
            // whether an HTML block can start here. Measuring against the item
            // would accept a four-space-indented tag as an HTML block even
            // though the parser sees only a lazily continued paragraph, which
            // then hides the dedented line that closes the item.
            let opener_container_indent = list_stack
                .iter()
                .map(|&(_, content, _)| content)
                .chain(definition_stack.last().copied())
                .filter(|&content| line_indent >= content)
                .max();
            // A line after a line that opens only empty list items is still
            // at the start of a block inside the enclosing item, so an HTML
            // block can start there even though the list item itself is open.
            HtmlBlockKind::opens_on_at(
                line_without_newline,
                at_block_start || after_empty_list_markers,
                opener_container_indent.unwrap_or(0),
            )
            .map(|kind| (kind, opener_container_indent))
        };
        if let Some((kind, opener_container_indent)) = html_opener {
            if quote_depth == 0 && previous_line_in_lazy_quoted_footnote_chain {
                // An empty footnote definition inside a blockquote (`> [^1]:`)
                // lets a following unquoted HTML block line start inside the
                // quote (lazily), where pulldown-cmark closes that empty
                // quoted container as soon as the next unquoted line arrives.
                // Do not swallow the following lines as a top-level HTML block.
                // A hidden reference definition keeps the lazy quoted footnote
                // paragraph open, so a later lazily continued complete tag
                // (such as `</pre>`) is inline HTML and cannot start a
                // top-level HTML block. Without a preceding definition the line
                // is an HTML block scoped to the closed footnote container, so
                // the next unquoted line still starts a fresh top-level block
                // such as an indented code block.
                paragraph_term_indent = None;
                if was_after_reference_definition {
                    quote_paragraph_open = true;
                    at_block_start = false;
                }
                continue;
            }
            in_indented_code = false;
            quote_paragraph_open = false;
            quote_open_depth = if quote_depth > 0 { quote_depth } else { 0 };
            if kind.closes_on(line_without_newline) {
                at_block_start = true;
            } else {
                html_block = Some(kind);
                html_block_container_indent = opener_container_indent;
                html_block_last_line_was_fence_like = false;
                at_block_start = false;
            }
            paragraph_term_indent = None;
            continue;
        }

        // A reference definition is hidden block content, not a paragraph a
        // setext underline can turn into a heading: a marker line directly
        // after it starts paragraph text (or another block) instead.
        let setext_underline = !at_block_start
            && !was_after_reference_definition
            // A setext underline on an unquoted lazy continuation of a
            // blockquote paragraph stays paragraph text in the parser, so it
            // must not turn the line into a heading or close the blockquote.
            && !quote_lazy_continuation
            && line_indent >= container_indent
            && is_setext_underline_at(line_without_newline, container_indent);
        let mut in_quote_block = false;
        if let Some(block) = quote_block.take() {
            let depth = block.depth();
            if quote_depth >= depth {
                let (_, rest_at_depth, rest_column) =
                    strip_blockquote_markers_with_column_and_open_depth_and_container(
                        line_without_newline,
                        depth,
                        quote_open_depth,
                        container_indent,
                    );
                in_quote_block = true;
                let closed = match block {
                    QuoteBlockState::Fence { opener, .. } => {
                        line_closes_fence_from(rest_at_depth, opener, rest_column)
                    }
                    QuoteBlockState::Html { kind, .. } => kind.closes_on(rest_at_depth),
                };
                if !closed {
                    quote_block = Some(block);
                }
            }
        }
        if !in_quote_block && quote_depth > 0 {
            // A fenced code block can start on the same line as a list item
            // inside the blockquote (for example `> - ``` `). Track that fence
            // so following quoted lines stay code content instead of opening a
            // paragraph that an unquoted line could lazily continue.
            let quoted_list_item_fence =
                list_item_content(quote_content).and_then(|(_, _, content)| {
                    let mut nested = content;
                    while let Some((_, _, inner)) = list_item_content(nested) {
                        nested = inner;
                    }
                    parse_fence_opener(nested)
                });
            let fence_opener =
                parse_fence_opener_at_from(quote_rest, quote_fence_base_indent, quote_column)
                    .or_else(|| {
                        quoted_list_item_fence.map(|mut marker| {
                            marker.base_indent = quote_fence_base_indent;
                            marker
                        })
                    });
            if let Some(opener) = fence_opener {
                quote_block = Some(QuoteBlockState::Fence {
                    opener,
                    depth: quote_depth,
                });
                in_quote_block = true;
            } else if let Some(kind) = HtmlBlockKind::opens_on(
                quote_content,
                // A newly opened blockquote level starts at a block start inside
                // the quote even when the outer container is mid-paragraph.
                // A quoted line after a hidden reference definition inside a
                // lazily continued quoted footnote stays in that paragraph, so
                // a type-7 HTML tag is inline HTML there rather than a block
                // opener.
                (at_block_start || quote_depth > quote_open_depth)
                    && !(was_after_reference_definition
                        && previous_line_in_lazy_quoted_footnote_chain),
            ) {
                in_quote_block = true;
                if !kind.closes_on(quote_rest) {
                    quote_block = Some(QuoteBlockState::Html {
                        kind,
                        depth: quote_depth,
                    });
                }
            }
        }
        if quote_block.is_none() {
            quote_block = list_item_quote_block;
        }
        if let Some(depth) = quote_table_depth {
            if quote_depth < depth
                || (quote_depth > 0
                    && (is_markdown_blank(quote_rest) || starts_non_definition_block(quote_rest)))
            {
                quote_table_depth = None;
            }
        }
        if !in_quote_block && quote_depth > 0 && is_table_delimiter_line(quote_rest) {
            let delimiter_cells = table_delimiter_cell_count(quote_rest);
            let previous_quote_is_header = index
                .checked_sub(1)
                .and_then(|previous| lines.get(previous))
                .and_then(|line| line.strip_suffix('\n'))
                .is_some_and(|line| {
                    let line = line.trim_end_matches('\r');
                    let (previous_depth, previous_rest) =
                        strip_blockquote_markers(line, usize::MAX);
                    (previous_depth == quote_depth
                        && !previous_line_was_quoted_paragraph_continuation
                        && delimiter_cells.is_some_and(|cells| {
                            table_header_cell_count(previous_rest) == Some(cells)
                        }))
                        // A table header can lazily continue an open blockquote
                        // paragraph without its own marker; the delimiter line
                        // with a marker then still starts a quoted table. A
                        // lazy paragraph continuation may be indented four or
                        // more columns (indented code cannot interrupt a
                        // paragraph), so measure the header content after its
                        // leading whitespace.
                        || (previous_depth == 0
                            && quote_depth > 0
                            && quote_paragraph_open
                            && !is_markdown_blank(line)
                            && !starts_non_definition_block_after_paragraph_at(line, 0)
                            && delimiter_cells.is_some_and(|cells| {
                                lazy_quoted_table_header_cell_count(line) == Some(cells)
                            }))
                        // A quoted table header can also follow a quote
                        // paragraph that only hid reference definitions. That
                        // paragraph is not real paragraph content, so the
                        // header line may still open a table and be indented
                        // like a lazy quoted header.
                        || (previous_depth <= quote_depth
                            && quote_depth > 0
                            && quote_paragraph_open
                            && previous_line_was_reference_definition_paragraph
                            && !is_markdown_blank(previous_rest)
                            && delimiter_cells.is_some_and(|cells| {
                                lazy_quoted_table_header_cell_count(previous_rest)
                                    == Some(cells)
                            }))
                });
            if previous_quote_is_header {
                quote_table_depth = Some(quote_depth);
            }
        }
        if !in_quote_block && quote_depth == 0 && is_table_delimiter_line(quote_rest) {
            let delimiter_cells = table_delimiter_cell_count(quote_rest);
            let previous_line = index
                .checked_sub(1)
                .and_then(|previous| lines.get(previous))
                .and_then(|line| line.strip_suffix('\n'))
                .map(|line| line.trim_end_matches('\r'));
            let previous_is_header = previous_line.is_some_and(|line| {
                let (previous_depth, previous_rest) = strip_blockquote_markers(line, usize::MAX);
                previous_depth == 0
                    && delimiter_cells
                        .is_some_and(|cells| table_header_cell_count(previous_rest) == Some(cells))
            });
            let previous_is_container_header = previous_line.is_some_and(|line| {
                let (previous_depth, previous_rest) = strip_blockquote_markers(line, usize::MAX);
                previous_depth == 0
                    && delimiter_cells.is_some_and(|cells| {
                        list_item_content(previous_rest).is_some_and(|(_, _, content)| {
                            let mut content = content;
                            while let Some((_, _, nested)) = list_item_content(content) {
                                content = nested;
                            }
                            table_header_cell_count(content) == Some(cells)
                        }) || container_continuation_table_header_cell_count(
                            previous_rest,
                            container_indent,
                        ) == Some(cells)
                    })
            });
            let delimiter_indent = leading_whitespace(line_without_newline, 0).1;
            if previous_is_header
                && list_stack.is_empty()
                && definition_stack.is_empty()
                && delimiter_indent <= 3
            {
                top_level_table = true;
            } else if previous_is_container_header
                && !list_stack.is_empty()
                && delimiter_indent >= container_indent
                && delimiter_indent - container_indent <= 3
            {
                container_table = true;
            }
        }
        let in_quote_table = quote_table_depth.is_some_and(|depth| quote_depth >= depth);
        // A quoted reference definition keeps the quote paragraph logically
        // open for lazy continuation, but a following quoted setext underline
        // is paragraph text in pulldown-cmark rather than an underline of
        // that hidden definition.
        let previous_line_quoted_reference_definition = index
            .checked_sub(1)
            .and_then(|previous| lines.get(previous))
            .is_some_and(|previous| {
                let (previous_quote_depth, previous_rest, previous_column) =
                    strip_blockquote_markers_with_column(previous, usize::MAX);
                previous_quote_depth == quote_depth
                    && reference_definition_line_end_at(previous_rest, previous_column).is_some()
            });
        let quote_reference_definition_setext = quote_paragraph_open
            && quote_depth <= quote_open_depth
            && (quote_paragraph_is_reference_definition
                || previous_line_quoted_reference_definition)
            && is_setext_underline(quote_content)
            && !is_thematic_break(quote_content);
        // Fewer quote markers than the paragraph's quote depth lazily
        // continues that paragraph, where a setext underline line is plain
        // paragraph text rather than an underline of the outer quote.
        let quote_nested_lazy_setext = quote_paragraph_open
            && quote_depth < quote_open_depth
            && is_setext_underline(quote_content)
            && !is_thematic_break(quote_content);
        let empty_list_item_shallower_than_paragraph = quote_paragraph_open
            && quote_depth < quote_open_depth
            && is_empty_list_marker_line(quote_content);
        let quoted_paragraph_open = quote_paragraph_open && quote_depth <= quote_open_depth;
        let quote_line_continues = quote_depth > 0
            && !in_quote_block
            && !in_quote_table
            && !empty_list_item_shallower_than_paragraph
            && !in_pending_quoted_metadata_content
            && (blockquote_line_continues_paragraph_at_with_base(
                quote_depth,
                quote_rest,
                quote_column,
                // A new nested blockquote level interrupts any paragraph open
                // at a shallower quote level, so an indented continuation
                // starts an indented code block inside the nested quote
                // instead of lazily continuing that paragraph.
                // A reference definition on the previous line also keeps a
                // lazy paragraph open inside a lazily quoted footnote
                // container, so an indented quoted continuation stays
                // paragraph text. A fresh quote after the definition starts
                // its own block instead.
                quoted_paragraph_open
                    || (was_after_reference_definition
                        && previous_line_in_lazy_quoted_footnote_chain),
                quote_content_base_indent,
            ) || quote_reference_definition_setext
                || quote_nested_lazy_setext
                // A hidden reference definition only acts as an open paragraph
                // for indented lazy continuation; it cannot be underlined by a
                // quoted setext marker. Without an actual quoted paragraph, a
                // quoted `===` line starts a new paragraph that later unquoted
                // type-7 HTML tag lines can lazily continue. A dash sequence
                // that also parses as a list marker (`> -   `) is an empty list
                // item instead, not paragraph text.
                || (was_after_reference_definition
                    && !quoted_paragraph_open
                    && is_setext_underline(quote_content)
                    && !is_thematic_break(quote_content)
                    && list_item_content(quote_content).is_none()));
        if (at_block_start
            || was_after_reference_definition
            || after_empty_definition_marker
            || (quoted_block_ended_here && !quote_lazy_continuation))
            && quote_depth == 0
            && !in_quote_block
            && !in_quote_table
            && !top_level_table
            && !in_indented_code
            && list_item.is_none()
            && definition_item.is_none()
        {
            // A reference definition keeps a paragraph open for lazy
            // continuation, so a following indented definition line (for
            // example tab-indented after `[x]: /a`) is still a definition in
            // pulldown-cmark rather than indented code.
            let definition_base_indent = if was_after_reference_definition {
                leading_whitespace(line_without_newline, 0).1
            } else {
                container_indent
            };
            let reference_definition_end =
                reference_definition_line_end_at(&markdown[line_start..], definition_base_indent)
                    .or_else(|| {
                        was_after_reference_definition.then(|| {
                            following_reference_definition_line_end(&markdown[line_start..])
                        })?
                    });
            if let Some(consumed) = reference_definition_end {
                reference_definition_until = line_start + consumed;
                if paragraph_term_indent.is_some() {
                    reference_definition_term_indent = paragraph_term_indent;
                }
                paragraph_term_indent = None;
                quote_paragraph_open = false;
                // A reference definition acts as paragraph content for lazy
                // continuations: a following line that cannot interrupt a
                // paragraph (such as a type-7 HTML block) stays in the
                // paragraph instead of starting a new block. When the
                // definition lazily continues a quoted empty footnote
                // container, the container ends at the next unquoted line and
                // that line starts a new block.
                at_block_start = previous_line_in_lazy_quoted_footnote_chain;
                after_reference_definition = true;
                // Keep the quote paragraph depth when the definition lazily
                // continues a quoted empty footnote, so a following quoted
                // line still continues that lazy paragraph instead of
                // starting a new block that would end the paragraph early.
                if !previous_line_in_lazy_quoted_footnote_chain {
                    quote_open_depth = 0;
                }
                continue;
            }
        }
        let line_starts_term_paragraph = definition_item.is_none()
            && quote_depth == 0
            && !in_quote_block
            && !in_quote_table
            && !top_level_table
            && !container_table
            && !in_indented_code
            && !is_atx_heading_at(line_without_newline, container_indent)
            && !is_thematic_break_at(line_without_newline, container_indent)
            && !setext_underline
            // A non-empty footnote definition contains paragraph text that can
            // act as a definition-list term for a following `: definition`.
            && !is_empty_footnote_definition(line_without_newline);
        paragraph_term_indent = if line_starts_term_paragraph {
            if let Some((_, content_indent, content)) = list_item {
                // A list item whose content is only blockquote markers has no
                // paragraph that a following line can lazily continue, and
                // neither does one whose quoted content starts a nested block
                // (such as an empty list item or a fenced code block), so a
                // dedented line ends the container instead of lazily
                // continuing it.
                let (quote_depth, rest, rest_column) =
                    strip_blockquote_markers_with_column(content, usize::MAX);
                (quote_depth == 0
                    || blockquote_line_continues_paragraph_at(
                        quote_depth,
                        rest,
                        rest_column,
                        false,
                    ))
                .then(|| list_item_paragraph_term_indent(rest, content_indent))
                .flatten()
            } else {
                let content_indent = list_stack
                    .last()
                    .map(|&(_, content, _)| content)
                    .unwrap_or(0);
                // A line indented four columns past the container that does not
                // continue an open paragraph starts an indented code block
                // instead, so a following dedented line ends the container
                // rather than lazily continuing a paragraph inside it. A
                // reference definition acts as paragraph content for lazy
                // continuations, so the line after one stays in the paragraph
                // even when its indentation would otherwise start code.
                let continues_paragraph =
                    paragraph_term_indent.is_some() || was_after_reference_definition;
                (continues_paragraph || line_indent < content_indent.saturating_add(4))
                    .then_some(content_indent)
            }
        } else if let Some((_, content_indent, content)) = definition_item {
            // The content of a definition item is paragraph text, so a
            // following unindented line can lazily continue it (and keep any
            // enclosing list container open).
            (!content.trim().is_empty()).then_some(content_indent)
        } else {
            None
        };
        at_block_start = in_quote_block
            || in_quote_table
            || top_level_table
            || container_table
            || (quote_depth > 0 && !quote_line_continues)
            || is_atx_heading_at(line_without_newline, container_indent)
            || is_thematic_break_at(line_without_newline, container_indent)
            // An inline thematic break inside a footnote definition
            // (`[^1]:---`) is a block of its own, so the next line starts a
            // new block (such as a metadata block delimiter).
            || footnote_definition_inline_content(line_without_newline)
                .is_some_and(is_thematic_break)
            || setext_underline
            || is_empty_footnote_definition(line_without_newline)
            // An empty list item has no paragraph to continue, so the next
            // line starts a new block inside the item (for example indented
            // code relative to the item's content indent). The same applies
            // to an item containing only an empty blockquote, a thematic
            // break, an ATX heading, a fenced code block (including one
            // inside a blockquote), or an HTML block, which is a block of its
            // own rather than paragraph text.
            || list_item.is_some_and(|(_, _, content)| {
                let mut content = content;
                while let Some((_, _, nested)) = list_item_content(content) {
                    content = nested;
                }
                let (quote_depth, rest, rest_column) =
                    strip_blockquote_markers_with_column(content, usize::MAX);
                if quote_depth > 0 {
                    return !blockquote_line_continues_paragraph_at_with_base(
                        quote_depth,
                        rest,
                        rest_column,
                        false,
                        0,
                    );
                }
                is_markdown_blank(rest)
                    || is_thematic_break(rest)
                    || is_atx_heading_at(rest, 0)
                    || parse_fence_opener(rest).is_some()
                    || HtmlBlockKind::opens_on(rest, true).is_some()
            });
        let line_is_quoted_reference_definition = quote_depth > 0
            && !in_quote_block
            && reference_definition_line_end_at(quote_rest, quote_column).is_some();
        let line_continues_hidden_reference_definition = quote_lazy_continuation
            && (reference_definition_line_end_at(line_without_newline, 0).is_some()
                || following_reference_definition_line_end(line).is_some()
                || continues_reference_definition_title_line(line));
        if quote_depth > 0 {
            let continues_deeper_quote_paragraph =
                quote_line_continues && quote_paragraph_open && quote_depth < quote_open_depth;
            quote_paragraph_open = quote_line_continues;
            quote_paragraph_is_reference_definition =
                quote_line_continues && line_is_quoted_reference_definition;
            // A line with fewer quote markers can lazily continue the open
            // paragraph of a deeper nested blockquote, so keep that paragraph
            // depth until a block at the surviving level closes it. Without
            // an open paragraph at the deeper level (for example after a
            // quoted code block), the shallower line closes that quote level
            // so a later deeper quote opener starts a new nested block.
            quote_open_depth = if continues_deeper_quote_paragraph {
                quote_open_depth.max(quote_depth)
            } else {
                quote_depth
            };
        } else if previous_line_in_lazy_quoted_footnote_chain && line_starts_term_paragraph {
            // An unquoted paragraph line after a quoted empty footnote
            // (`> [^1]:`) lazily continues that container as paragraph
            // content, so keep the quoted paragraph open for a following
            // indented block even when the next unquoted line is a list.
            quote_paragraph_open = true;
            quote_paragraph_is_reference_definition = false;
        } else if at_block_start || is_footnote_definition(line_without_newline) {
            quote_paragraph_open = false;
            quote_open_depth = 0;
            quote_paragraph_is_reference_definition = false;
        } else if !quote_paragraph_open {
            quote_open_depth = 0;
            quote_paragraph_is_reference_definition = false;
        } else if quote_lazy_continuation {
            quote_paragraph_is_reference_definition = quote_paragraph_is_reference_definition
                && line_continues_hidden_reference_definition;
        }
    }

    last_boundary.filter(|&boundary| boundary >= min_boundary)
}

/// Strips up to `max_depth` leading blockquote markers and returns the number
/// of markers stripped along with the remaining content.
fn strip_blockquote_markers(line: &str, max_depth: usize) -> (usize, &str) {
    let (depth, rest, _) = strip_blockquote_markers_with_column(line, max_depth);
    (depth, rest)
}

/// Variant of [`strip_blockquote_markers`] that also returns the column at
/// which the remaining content starts. Tabs after a marker are measured from
/// that column, so `> \t``` ` keeps the two-column indentation left after the
/// optional marker space instead of being treated as a four-column indent.
fn strip_blockquote_markers_with_column(line: &str, max_depth: usize) -> (usize, &str, usize) {
    strip_blockquote_markers_with_column_and_open_depth(line, max_depth, 0)
}

/// Strips blockquote markers while mirroring pulldown-cmark's container scan
/// for already-open blockquotes. When a line continues an open blockquote,
/// pulldown-cmark scans up to three indentation columns; a leading tab that
/// crosses the three-column boundary advances past the tab before checking for
/// `>`, so `\t>` continues an open blockquote even though a new blockquote
/// there would be indented code.
fn strip_blockquote_markers_with_column_and_open_depth(
    line: &str,
    max_depth: usize,
    open_quote_depth: usize,
) -> (usize, &str, usize) {
    strip_blockquote_markers_with_column_and_open_depth_and_container(
        line,
        max_depth,
        open_quote_depth,
        0,
    )
}

/// Variant of [`strip_blockquote_markers_with_column_and_open_depth`] that
/// also consumes an open list or definition container's content indent. A tab
/// crossing that indent leaves the remainder as indentation before the
/// blockquote marker, matching pulldown-cmark's container scan inside a list.
fn strip_blockquote_markers_with_column_and_open_depth_and_container(
    line: &str,
    max_depth: usize,
    open_quote_depth: usize,
    container_indent: usize,
) -> (usize, &str, usize) {
    let (mut rest, mut column, mut initial_budget) =
        consume_blockquote_container_indent(line, container_indent);
    let mut depth = 0;
    while depth < max_depth {
        let Some((marker_end, after_marker_column, partial_tab)) =
            scan_blockquote_marker_prefix(rest, column, depth < open_quote_depth, initial_budget)
        else {
            break;
        };
        depth += 1;
        initial_budget = 3;
        let after = &rest[marker_end..];
        if partial_tab {
            // The leftover column from the partially scanned tab satisfies
            // pulldown-cmark's optional space after `>`, so the byte after the
            // marker remains in the content.
            rest = after;
            column = after_marker_column;
        } else if let Some(after_space) = after.strip_prefix(' ') {
            rest = after_space;
            column = after_marker_column + 1;
        } else if after.starts_with('\t') {
            // The tab expands across the optional marker space. Keep the tab
            // byte in `rest` and measure any remaining columns from just
            // after the consumed space.
            rest = after;
            column = after_marker_column + 1;
        } else {
            rest = after;
            column = after_marker_column;
        }
    }
    (depth, rest, column)
}

/// Consumes up to `container_indent` leading columns for an open container and
/// returns the remaining slice, its starting column, and the remaining
/// indentation budget before a blockquote marker.
fn consume_blockquote_container_indent(
    line: &str,
    container_indent: usize,
) -> (&str, usize, usize) {
    if container_indent == 0 {
        return (line, 0, 3);
    }
    let mut bytes = 0usize;
    let mut column = 0usize;
    for ch in line.chars() {
        if column >= container_indent {
            break;
        }
        match ch {
            ' ' => {
                bytes += 1;
                column += 1;
            }
            '\t' => {
                bytes += 1;
                column += 4 - column % 4;
            }
            _ => return (line, 0, 3),
        }
    }
    if column < container_indent {
        return (line, 0, 3);
    }
    let leftover = column - container_indent;
    (&line[bytes..], column, 3usize.saturating_sub(leftover))
}

/// Returns the byte offset after a `>` blockquote marker, the column after the
/// marker, and whether the marker followed a tab partially consumed by the
/// three-column indentation scan.
fn scan_blockquote_marker_prefix(
    line: &str,
    column: usize,
    allow_partial_tab: bool,
    initial_budget: usize,
) -> Option<(usize, usize, bool)> {
    let bytes = line.as_bytes();
    let mut index = 0usize;
    let mut diff = column;
    let mut budget = initial_budget;
    let mut partial_tab = false;
    while budget > 0 && index < bytes.len() {
        match bytes[index] {
            b' ' => {
                index += 1;
                diff += 1;
                budget -= 1;
            }
            b'\t' => {
                let width = 4 - diff % 4;
                if width > budget {
                    if !allow_partial_tab {
                        return None;
                    }
                    index += 1;
                    budget = 0;
                    partial_tab = true;
                } else {
                    index += 1;
                    budget -= width;
                    diff = 0;
                }
            }
            _ => break,
        }
    }
    if bytes.get(index) != Some(&b'>') {
        return None;
    }
    let after_marker_column = if partial_tab {
        1
    } else {
        column + (initial_budget - budget) + 1
    };
    Some((index + 1, after_marker_column, partial_tab))
}

/// Returns the cell count when `line` is a GFM table delimiter row such as
/// `|---|:---:|`.
fn table_delimiter_cell_count(line: &str) -> Option<usize> {
    let trimmed = line.trim();
    if !trimmed.contains('|') {
        return None;
    }
    let content = trimmed.trim_matches('|').trim();
    if content.is_empty() {
        return None;
    }
    let cells = content.split('|').collect::<Vec<_>>();
    cells
        .iter()
        .all(|cell| {
            let cell = cell.trim();
            let cell = cell.strip_prefix(':').unwrap_or(cell);
            let cell = cell.strip_suffix(':').unwrap_or(cell);
            !cell.is_empty() && cell.chars().all(|ch| ch == '-')
        })
        .then_some(cells.len())
}

/// Returns whether `line` is a GFM table delimiter row.
fn is_table_delimiter_line(line: &str) -> bool {
    table_delimiter_cell_count(line).is_some()
}

/// Returns whether `line` is a table delimiter row for the previous line's
/// table header, which takes precedence over parsing this line as a list item
/// (for example `   - |---|` after `| a | b |`).
fn is_table_delimiter_after_header_line(lines: &[&str], index: usize, line: &str) -> bool {
    let Some(cells) = table_delimiter_cell_count(line) else {
        return false;
    };
    let Some(previous) = index
        .checked_sub(1)
        .and_then(|previous| lines.get(previous))
        .and_then(|line| line.strip_suffix('\n'))
        .map(|line| line.trim_end_matches('\r'))
    else {
        return false;
    };
    let (previous_depth, previous_rest) = strip_blockquote_markers(previous, usize::MAX);
    previous_depth == 0
        && (table_header_cell_count(previous_rest) == Some(cells)
            || list_item_content(previous_rest).is_some_and(|(_, _, content)| {
                let mut content = content;
                while let Some((_, _, nested)) = list_item_content(content) {
                    content = nested;
                }
                table_header_cell_count(content) == Some(cells)
            }))
}

/// Returns the cell count when `line` can be a GFM table header row.
fn table_header_cell_count(line: &str) -> Option<usize> {
    let (indent_bytes, indent) = leading_whitespace(line, 0);
    if indent > 3 {
        return None;
    }
    let rest = &line[indent_bytes..];
    if !rest.contains('|')
        || is_markdown_blank(rest)
        || starts_non_definition_block(line)
        || definition_item_content(line).is_some()
        || is_setext_underline(line)
    {
        return None;
    }
    Some(count_table_header_cells(rest))
}

/// Returns the cell count when `line` is a table header continuation line
/// indented at an open list or definition container.
fn container_continuation_table_header_cell_count(
    line: &str,
    container_indent: usize,
) -> Option<usize> {
    if container_indent == 0 {
        return None;
    }
    let (indent_bytes, indent) = leading_whitespace(line, 0);
    if indent < container_indent || indent - container_indent > 3 {
        return None;
    }
    table_header_cell_count(&line[indent_bytes..])
}

/// Counts header cells on a table header row that lazily continues an open
/// blockquote paragraph. Such a continuation line was already accepted as
/// paragraph content (not a list or other block), and pulldown-cmark allows it
/// to be indented four or more columns.
fn lazy_quoted_table_header_cell_count(line: &str) -> Option<usize> {
    let (indent_bytes, _) = leading_whitespace(line, 0);
    let rest = &line[indent_bytes..];
    if !rest.contains('|') || is_markdown_blank(rest) {
        return None;
    }
    Some(count_table_header_cells(rest))
}

fn count_table_header_cells(rest: &str) -> usize {
    // Count unescaped pipes the same way pulldown-cmark does: backslash-
    // escaped pipes and empty cells (for example `|| a |`) must not change
    // the header cell count.
    let bytes = rest.as_bytes();
    let mut pipes = 0usize;
    let mut last_pipe_ix = 0usize;
    let mut escaped = false;
    for (index, &byte) in bytes.iter().enumerate() {
        match byte {
            b'\\' => {
                escaped = true;
                continue;
            }
            b'|' if !escaped => {
                pipes += 1;
                last_pipe_ix = index;
            }
            _ => {}
        }
        escaped = false;
    }
    let start = bytes
        .iter()
        .position(|&byte| !matches!(byte, b' ' | b'\t'))
        .unwrap_or(bytes.len());
    if bytes.get(start) == Some(&b'|') {
        pipes = pipes.saturating_sub(1);
    }
    if bytes[last_pipe_ix + 1..]
        .iter()
        .all(|&byte| matches!(byte, b' ' | b'\t'))
    {
        pipes
    } else {
        pipes + 1
    }
}

/// Returns whether a blockquote line ends in paragraph content, so an
/// unquoted following line can be a lazy continuation rather than a new block.
fn blockquote_line_continues_paragraph(line: &str) -> bool {
    let (depth, rest, column) = strip_blockquote_markers_with_column(line, usize::MAX);
    blockquote_line_continues_paragraph_at(depth, rest, column, false)
}

fn blockquote_line_continues_paragraph_at(
    depth: usize,
    rest: &str,
    column: usize,
    paragraph_open: bool,
) -> bool {
    blockquote_line_continues_paragraph_at_with_base(depth, rest, column, paragraph_open, 0)
}

fn blockquote_line_continues_paragraph_at_with_base(
    depth: usize,
    rest: &str,
    column: usize,
    paragraph_open: bool,
    base_indent: usize,
) -> bool {
    if depth == 0 {
        return false;
    }
    let (indent_bytes, indent) = leading_whitespace(rest, column);
    if is_markdown_blank(rest) {
        return false;
    }
    let relative_indent = if indent >= base_indent {
        indent - base_indent
    } else {
        indent
    };
    if relative_indent >= 4 {
        return paragraph_open;
    }
    let content = &rest[indent_bytes..];
    // A quoted footnote definition whose inline content is empty or starts an
    // indented code block leaves no paragraph open, so a following unquoted
    // line ends the blockquote and starts a new top-level block.
    if is_footnote_definition(content)
        && (is_empty_footnote_definition(content)
            || footnote_definition_starts_indented_code(content)
            || footnote_definition_inline_content(content).is_some_and(|inline| {
                let (quote_depth, quote_rest, quote_column) =
                    strip_blockquote_markers_with_column(inline, usize::MAX);
                quote_depth > 0
                    && !blockquote_line_continues_paragraph_at_with_base(
                        quote_depth,
                        quote_rest,
                        quote_column,
                        false,
                        0,
                    )
            }))
    {
        return false;
    }
    if is_atx_heading(content)
        || is_thematic_break(content)
        // A setext underline cannot be a lazy continuation line in a list
        // item, so a dedented quoted underline stays paragraph text.
        || (paragraph_open && is_setext_underline(content) && indent >= base_indent)
        || parse_fence_opener(content).is_some()
        || HtmlBlockKind::opens_on(content, !paragraph_open).is_some()
    {
        return false;
    }
    // An empty list item cannot interrupt an open paragraph, so its marker
    // line (for example `> 1) `) stays part of the paragraph text. A marker
    // dedented below the open item's content indent closes that item instead
    // of continuing its paragraph.
    if paragraph_open
        && indent >= base_indent
        && list_item_content(content).is_some_and(|(_, _, item)| item.trim().is_empty())
    {
        return true;
    }
    // A list item inside the blockquote only leaves a paragraph open for lazy
    // continuation when its content does not start a nested block (such as an
    // HTML block or fenced code block). A nested blockquote inside the item
    // can itself leave a paragraph open through its markers.
    let Some((_, _, item_content)) = list_item_content(content) else {
        return true;
    };
    let (item_quote_depth, item_rest, item_column) =
        strip_blockquote_markers_with_column(item_content, usize::MAX);
    if item_quote_depth > 0 {
        return blockquote_line_continues_paragraph_at_with_base(
            item_quote_depth,
            item_rest,
            item_column,
            false,
            0,
        );
    }
    list_item_paragraph_term_indent(content, 0).is_some()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum QuoteBlockState {
    Fence { opener: FenceMarker, depth: usize },
    Html { kind: HtmlBlockKind, depth: usize },
}

impl QuoteBlockState {
    fn depth(self) -> usize {
        match self {
            Self::Fence { depth, .. } | Self::Html { depth, .. } => depth,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HtmlBlockKind {
    RawText(&'static str),
    Comment,
    ProcessingInstruction,
    Declaration,
    Cdata,
    BlockTag,
}

impl HtmlBlockKind {
    fn opens_on(line: &str, at_block_start: bool) -> Option<Self> {
        Self::opens_on_at(line, at_block_start, 0)
    }

    fn opens_on_at(line: &str, at_block_start: bool, base_indent: usize) -> Option<Self> {
        // Tabs advance to the next four-column tab stop, so a tab-indented
        // block opener inside a list item is still a block start.
        let (indent_bytes, indent) = leading_whitespace(line, 0);
        let relative_indent = indent.saturating_sub(base_indent);
        if relative_indent > 3 {
            return None;
        }
        let rest = &line[indent_bytes..];
        if rest.starts_with("<!--") {
            return Some(Self::Comment);
        }
        if rest.starts_with("<?") {
            return Some(Self::ProcessingInstruction);
        }
        if rest.starts_with("<![CDATA[") {
            return Some(Self::Cdata);
        }
        if let Some(after) = rest.strip_prefix("<!") {
            if after
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphabetic())
            {
                return Some(Self::Declaration);
            }
        }

        const BLOCK_TAGS: [&str; 62] = [
            "address",
            "article",
            "aside",
            "base",
            "basefont",
            "blockquote",
            "body",
            "caption",
            "center",
            "col",
            "colgroup",
            "dd",
            "details",
            "dialog",
            "dir",
            "div",
            "dl",
            "dt",
            "fieldset",
            "figcaption",
            "figure",
            "footer",
            "form",
            "frame",
            "frameset",
            "h1",
            "h2",
            "h3",
            "h4",
            "h5",
            "h6",
            "head",
            "header",
            "hr",
            "html",
            "iframe",
            "legend",
            "li",
            "link",
            "main",
            "menu",
            "menuitem",
            "nav",
            "noframes",
            "ol",
            "optgroup",
            "option",
            "p",
            "param",
            "search",
            "section",
            "summary",
            "table",
            "tbody",
            "td",
            "tfoot",
            "th",
            "thead",
            "title",
            "tr",
            "track",
            "ul",
        ];
        if let Some(after_tag) = rest.strip_prefix("</").or_else(|| rest.strip_prefix('<')) {
            let tag_len = after_tag
                .bytes()
                .take_while(u8::is_ascii_alphanumeric)
                .count();
            if tag_len > 0 {
                let name = &after_tag[..tag_len];
                let boundary = &after_tag[tag_len..];
                let valid_boundary = boundary.starts_with("/>")
                    || boundary
                        .chars()
                        .next()
                        .is_none_or(|c| c == '>' || c.is_whitespace());
                if valid_boundary && BLOCK_TAGS.iter().any(|tag| name.eq_ignore_ascii_case(tag)) {
                    return Some(Self::BlockTag);
                }
            }
        }

        const RAW_TEXT_TAGS: [&str; 4] = ["script", "pre", "style", "textarea"];
        for tag in RAW_TEXT_TAGS {
            let Some(head) = rest.get(..tag.len() + 1) else {
                continue;
            };
            if !head.starts_with('<') || !head[1..].eq_ignore_ascii_case(tag) {
                continue;
            }
            let boundary = rest[tag.len() + 1..].chars().next();
            if boundary.is_none_or(|c| c == '>' || c.is_whitespace()) {
                return Some(Self::RawText(tag));
            }
        }
        if at_block_start && is_complete_html_tag(rest) {
            return Some(Self::BlockTag);
        }
        None
    }

    fn closes_on(self, line: &str) -> bool {
        match self {
            Self::RawText(tag) => {
                // pulldown-cmark matches raw HTML end tags case-sensitively
                // against the lowercase closing tag.
                let closing = format!("</{tag}>");
                line.contains(closing.as_str())
            }
            Self::Comment => line.contains("-->"),
            Self::ProcessingInstruction => line.contains("?>"),
            Self::Declaration => line.contains('>'),
            Self::Cdata => line.contains("]]>"),
            Self::BlockTag => is_markdown_blank(line),
        }
    }
}

/// Returns the content after a footnote definition opener (`[^label]:`).
fn footnote_definition_content(line: &str) -> Option<&str> {
    footnote_definition_content_at(line, 0)
}

/// Variant of [`footnote_definition_content`] that measures indentation
/// relative to an open container's content indent.
fn footnote_definition_content_at(line: &str, base_indent: usize) -> Option<&str> {
    let (indent_bytes, _) = relative_leading_whitespace(line, base_indent)?;
    let rest = &line[indent_bytes..];
    let after_open = rest.strip_prefix("[^")?;
    let (label, after_colon) = after_open.split_once("]:")?;
    if label.is_empty() || !label.chars().any(|ch| !ch.is_whitespace()) || label.contains(']') {
        return None;
    }
    Some(after_colon)
}

/// Returns whether `line` starts a footnote definition.
fn is_footnote_definition(line: &str) -> bool {
    footnote_definition_content(line).is_some()
}

/// Variant of [`is_footnote_definition`] relative to an open container.
fn is_footnote_definition_at(line: &str, base_indent: usize) -> bool {
    footnote_definition_content_at(line, base_indent).is_some()
}

/// Returns whether `line` is a footnote definition opener with no inline
/// content, so the following indented lines start a new block. Multiple
/// empty definitions and container markers may share one line (for example
/// `[^2]: [^1]:` or `[^1]:> - > [^2]:`); pulldown-cmark parses each opener
/// as an empty definition.
fn is_empty_footnote_definition(line: &str) -> bool {
    let Some(mut content) = footnote_definition_content(line) else {
        return false;
    };
    loop {
        let (_, after_quotes) = strip_blockquote_markers(content, usize::MAX);
        content = after_quotes.trim_start();
        if is_markdown_blank(content) {
            return true;
        }
        if let Some(nested) = footnote_definition_content(content) {
            content = nested;
            continue;
        }
        // Container markers before a nested footnote opener (for example
        // `[^1]:> - > [^2]:`) still leave the line without paragraph content.
        let mut container_content = content;
        let mut unwrapped = false;
        while let Some((_, _, nested)) = list_item_content(container_content) {
            container_content = nested;
            unwrapped = true;
        }
        if !unwrapped {
            return false;
        }
        let (_, nested_after_quotes) = strip_blockquote_markers(container_content, usize::MAX);
        let Some(nested) = footnote_definition_content(nested_after_quotes.trim_start()) else {
            return false;
        };
        content = nested;
    }
}

/// Returns the innermost inline content after one or more chained footnote
/// definition openers, for example `~~~` in `[^2]: [^1]: ~~~`.
fn footnote_definition_inline_content(line: &str) -> Option<&str> {
    let mut content = footnote_definition_content(line)?;
    while let Some(nested) = footnote_definition_content(content) {
        content = nested;
    }
    Some(content)
}

/// Returns whether a footnote definition's inline content starts an indented
/// code block. Old-style footnote content is measured from column zero after
/// the `[^label]:` marker, so four columns of leading whitespace begin code.
fn footnote_definition_starts_indented_code(line: &str) -> bool {
    // Chained footnote markers on one line (`[^2]: [^1]: ~~~`) leave the
    // indented code after the innermost opener, so measure that content.
    footnote_definition_inline_content(line)
        .is_some_and(|content| !is_markdown_blank(content) && leading_whitespace(content, 0).1 >= 4)
}

/// Returns whether `line` holds nothing but list markers whose innermost item
/// is empty. Such a line opens only empty items, so it leaves no block behind
/// for the enclosing container.
fn is_empty_list_marker_line(line: &str) -> bool {
    let mut content = line;
    loop {
        let Some((_, _, item_content)) = list_item_content(content) else {
            return false;
        };
        let item_content = item_content.trim();
        if item_content.is_empty() {
            return true;
        }
        content = item_content;
    }
}

/// Returns whether `line` is a single complete HTML open or closing tag.
fn is_complete_html_tag(line: &str) -> bool {
    let Some(rest) = line.strip_prefix('<') else {
        return false;
    };
    let bytes = rest.as_bytes();
    let (closing, mut index) = if bytes.first() == Some(&b'/') {
        (true, 1)
    } else {
        (false, 0)
    };
    if !bytes.get(index).is_some_and(u8::is_ascii_alphabetic) {
        return false;
    }
    index += 1;
    while bytes
        .get(index)
        .is_some_and(|byte| byte.is_ascii_alphanumeric() || *byte == b'-')
    {
        index += 1;
    }
    if !closing {
        loop {
            let before_whitespace = index;
            while matches!(bytes.get(index), Some(b' ' | b'\t')) {
                index += 1;
            }
            match bytes.get(index) {
                Some(b'/') | Some(b'>') => break,
                Some(_) => {
                    if index == before_whitespace {
                        return false;
                    }
                    let Some(next) = scan_html_attribute(bytes, index) else {
                        return false;
                    };
                    index = next;
                }
                None => return false,
            }
        }
    }
    while matches!(bytes.get(index), Some(b' ' | b'\t')) {
        index += 1;
    }
    if !closing && bytes.get(index) == Some(&b'/') {
        index += 1;
    }
    if bytes.get(index) != Some(&b'>') {
        return false;
    }
    index += 1;
    bytes[index..]
        .iter()
        .all(|byte| matches!(byte, b' ' | b'\t' | b'\r'))
}

fn scan_html_attribute(bytes: &[u8], start: usize) -> Option<usize> {
    let first = *bytes.get(start)?;
    if !(first.is_ascii_alphabetic() || first == b'_' || first == b':') {
        return None;
    }
    let mut index = start + 1;
    while bytes.get(index).is_some_and(|byte| {
        byte.is_ascii_alphanumeric() || matches!(*byte, b'_' | b'.' | b':' | b'-')
    }) {
        index += 1;
    }
    let after_name = index;
    while matches!(bytes.get(index), Some(b' ' | b'\t')) {
        index += 1;
    }
    if bytes.get(index) != Some(&b'=') {
        return Some(after_name);
    }
    index += 1;
    while matches!(bytes.get(index), Some(b' ' | b'\t')) {
        index += 1;
    }
    match *bytes.get(index)? {
        quote @ (b'"' | b'\'') => {
            index += 1;
            while bytes.get(index).is_some_and(|byte| *byte != quote) {
                index += 1;
            }
            bytes.get(index).filter(|byte| **byte == quote)?;
            Some(index + 1)
        }
        b' ' | b'=' | b'>' | b'<' | b'`' | b'\n' | b'\r' => None,
        _ => {
            while bytes.get(index).is_some_and(|byte| {
                !matches!(
                    *byte,
                    b'\'' | b'"' | b' ' | b'=' | b'>' | b'<' | b'`' | b'\n' | b'\r'
                )
            }) {
                index += 1;
            }
            Some(index)
        }
    }
}

/// Returns whether `ch` is Markdown whitespace.
///
/// `CommonMark` only treats ASCII spaces, tabs, and line endings as
/// whitespace; Unicode whitespace such as a non-breaking space is prose
/// content.
fn is_markdown_whitespace(ch: char) -> bool {
    matches!(ch, ' ' | '\t' | '\n' | '\r')
}

/// Returns whether `input` consists solely of Markdown whitespace.
fn is_markdown_blank(input: &str) -> bool {
    input.chars().all(is_markdown_whitespace)
}

/// Returns `(bytes consumed, columns spanned)` for leading spaces and tabs.
fn leading_whitespace(line: &str, start_column: usize) -> (usize, usize) {
    let mut bytes = 0usize;
    let mut columns = 0usize;
    for ch in line.chars() {
        match ch {
            ' ' => {
                bytes += 1;
                columns += 1;
            }
            '\t' => {
                bytes += 1;
                columns += 4 - (start_column + columns) % 4;
            }
            _ => break,
        }
    }
    (bytes, columns)
}

/// Consumes exactly `columns` columns of leading spaces and tabs, or returns
/// `None` when the line is indented less (or a tab crosses the boundary).
fn consume_leading_whitespace_columns(
    line: &str,
    start_column: usize,
    columns: usize,
) -> Option<&str> {
    let mut bytes = 0usize;
    let mut column = 0usize;
    for ch in line.chars() {
        if column >= columns {
            break;
        }
        match ch {
            ' ' => {
                bytes += 1;
                column += 1;
            }
            '\t' => {
                let width = 4 - (start_column + column) % 4;
                if column + width > columns {
                    return None;
                }
                bytes += 1;
                column += width;
            }
            _ => break,
        }
    }
    (column >= columns).then_some(&line[bytes..])
}

/// Returns `(marker indent, content indent, content)` when `line` starts a definition.
fn definition_item_content(line: &str) -> Option<(usize, usize, &str)> {
    let (indent_bytes, indent) = leading_whitespace(line, 0);
    if indent > 3 {
        return None;
    }
    let rest = line[indent_bytes..].strip_prefix(':')?;
    let (spacing_bytes, spacing) = leading_whitespace(rest, indent + 1);
    // Definition markers use up to four spaces of padding; five or more
    // collapse to a single column.
    let padding = if spacing <= 4 { spacing } else { 1 };
    let content = if spacing > 4 {
        rest
    } else {
        &rest[spacing_bytes..]
    };
    Some((indent, indent + 1 + padding, content))
}

/// Returns `(marker indent, content indent)` when `line` starts a definition.
fn definition_item_content_indent(line: &str) -> Option<(usize, usize)> {
    definition_item_content(line)
        .map(|(marker_indent, content_indent, _)| (marker_indent, content_indent))
}

/// Inserts a blank line between a continuation definition list's title and its
/// first definition marker so a chunk re-parsed without the list's earlier
/// blank line stays loose.
fn separate_loose_definition_list_title(markdown: &str) -> String {
    let mut offset = 0usize;
    let mut saw_title = false;
    for line in markdown.split_inclusive('\n') {
        let bare = line.strip_suffix('\n').unwrap_or(line);
        let bare = bare.strip_suffix('\r').unwrap_or(bare);
        if is_markdown_blank(bare) {
            return markdown.to_string();
        }
        if definition_item_content_indent(bare).is_some() {
            if !saw_title {
                return markdown.to_string();
            }
            let mut separated = String::with_capacity(markdown.len() + 1);
            separated.push_str(&markdown[..offset]);
            separated.push('\n');
            separated.push_str(&markdown[offset..]);
            return separated;
        }
        if starts_non_definition_block(bare)
            || (!saw_title && HtmlBlockKind::opens_on(bare, true).is_some())
            // Leading indentation only disqualifies the first title-like line
            // (it would open an indented code block). After a title, an
            // indented line remains a lazy continuation of that title.
            || (!saw_title && leading_whitespace(bare, 0).1 > 3)
        {
            return markdown.to_string();
        }
        saw_title = true;
        offset += line.len();
    }
    markdown.to_string()
}

/// Returns whether `line` starts a block that ends an open definition list.
fn starts_non_definition_block(line: &str) -> bool {
    starts_non_definition_block_with_list_item_at(line, list_item_content_indent(line).is_some(), 0)
}

/// Variant of [`starts_non_definition_block`] for an open paragraph, where a
/// list item must satisfy `CommonMark`'s paragraph-interruption rules.
fn starts_non_definition_block_after_paragraph(line: &str) -> bool {
    starts_non_definition_block_after_paragraph_at(line, 0)
}

fn starts_non_definition_block_after_paragraph_at(line: &str, base_indent: usize) -> bool {
    starts_non_definition_block_with_list_item_at(
        line,
        list_item_interrupts_paragraph(line),
        base_indent,
    )
}

fn relative_leading_whitespace(line: &str, base_indent: usize) -> Option<(usize, usize)> {
    let (indent_bytes, indent) = leading_whitespace(line, 0);
    let relative_indent = if indent >= base_indent {
        indent - base_indent
    } else {
        indent
    };
    (relative_indent <= 3).then_some((indent_bytes, relative_indent))
}

/// Returns the content indent of a paragraph that a list item's content
/// leaves open for lazy continuation, descending through nested list items.
fn list_item_paragraph_term_indent(content: &str, base_indent: usize) -> Option<usize> {
    if is_markdown_blank(content) {
        return None;
    }
    // Wide padding after a list marker leaves its whitespace inside the
    // returned content. The content string starts one column before the
    // item's content indent; five or more columns of whitespace there are
    // four beyond the indent and start an indented code block, so the item
    // has no paragraph that a following dedented line can lazily continue.
    if content.starts_with([' ', '\t']) {
        let (indent_bytes, width) = leading_whitespace(content, base_indent.saturating_sub(1));
        if indent_bytes > 0 && width >= 5 {
            return None;
        }
    }
    // Content indented four columns past the item's content indent starts an
    // indented code block, so the item has no paragraph that a following
    // dedented line can lazily continue.
    relative_leading_whitespace(content, base_indent)?;
    if let Some((_, nested_content_indent, nested_content)) = list_item_content(content) {
        return list_item_paragraph_term_indent(
            nested_content,
            base_indent + nested_content_indent,
        );
    }
    (!starts_non_definition_block_with_list_item_at(content, false, 0)
        && HtmlBlockKind::opens_on(content, true).is_none())
    .then_some(base_indent)
}

fn starts_non_definition_block_with_list_item_at(
    line: &str,
    list_item_starts: bool,
    base_indent: usize,
) -> bool {
    let Some((indent_bytes, _)) = relative_leading_whitespace(line, base_indent) else {
        return false;
    };
    let rest = &line[indent_bytes..];
    // A line dedented below the active container starts at top level, so a
    // fence opener there is measured from column 0 rather than rejected for
    // being less indented than the container.
    let (_, line_indent) = leading_whitespace(line, 0);
    let fence_base_indent = if line_indent < base_indent {
        0
    } else {
        base_indent
    };
    list_item_starts
        || parse_fence_opener_at(line, fence_base_indent).is_some()
        || rest.starts_with('>')
        || is_atx_heading_at(line, base_indent)
        || is_thematic_break_at(line, base_indent)
        || is_footnote_definition_at(line, base_indent)
        || HtmlBlockKind::opens_on_at(line, false, base_indent).is_some()
}

fn is_atx_heading(line: &str) -> bool {
    is_atx_heading_at(line, 0)
}

fn is_atx_heading_at(line: &str, base_indent: usize) -> bool {
    let Some((indent_bytes, _)) = relative_leading_whitespace(line, base_indent) else {
        return false;
    };
    let rest = &line[indent_bytes..];
    let heading_hashes = rest.bytes().take_while(|byte| *byte == b'#').count();
    (1..=6).contains(&heading_hashes)
        && rest[heading_hashes..]
            .chars()
            .next()
            .is_none_or(char::is_whitespace)
}

fn is_only_blank_or_thematic_break(content: &str) -> bool {
    content.split_inclusive('\n').all(|line| {
        let line = line
            .strip_suffix('\n')
            .unwrap_or(line)
            .trim_end_matches('\r');
        is_markdown_blank(line) || is_thematic_break(line)
    })
}

/// Returns whether `content` contains only blocks that should not force a
/// deferred forward reference to be released: blank lines, thematic breaks,
/// link reference definitions, fence blocks (including an incomplete trailing
/// fence), blockquotes, list items, definition items, indented code blocks,
/// table rows, and complete HTML tags. Incomplete trailing lines are ignored
/// until the next chunk completes them.
fn is_only_blank_thematic_break_fence_quote_or_list_blocks(content: &str) -> bool {
    let mut open_fence: Option<FenceMarker> = None;
    for line in content.split_inclusive('\n') {
        if !line.ends_with('\n') {
            break;
        }
        let line = line
            .strip_suffix('\n')
            .unwrap_or(line)
            .trim_end_matches('\r');
        if let Some(fence) = open_fence {
            if line_closes_fence(line, fence) {
                open_fence = None;
            }
            continue;
        }
        if is_markdown_blank(line) || is_thematic_break(line) {
            continue;
        }
        // Hidden link reference definitions do not prove the deferred label
        // will not be defined later.
        if reference_definition_line_end(line).is_some() {
            continue;
        }
        let (quote_depth, _) = strip_blockquote_markers(line, usize::MAX);
        if quote_depth > 0 {
            continue;
        }
        // Indented lines (including indented code and leading-space paragraph
        // continuations) may still be extended by a later reference
        // definition, so they do not prove the deferred label is undefined.
        if leading_whitespace(line, 0).1 >= 1 {
            continue;
        }
        if list_item_content(line).is_some() {
            continue;
        }
        if definition_item_content(line).is_some() {
            continue;
        }
        // A footnote definition is a container block that may hold or precede
        // a later link reference definition, so it does not prove the deferred
        // label is undefined.
        if is_footnote_definition(line) {
            continue;
        }
        if is_complete_html_tag(line) {
            continue;
        }
        if let Some(fence) = parse_fence_opener(line) {
            open_fence = Some(fence);
            continue;
        }
        if is_table_delimiter_line(line) || table_header_cell_count(line).is_some() {
            continue;
        }
        return false;
    }
    true
}

fn is_thematic_break(line: &str) -> bool {
    is_thematic_break_at(line, 0)
}

fn is_thematic_break_at(line: &str, base_indent: usize) -> bool {
    let Some((indent_bytes, _)) = relative_leading_whitespace(line, base_indent) else {
        return false;
    };
    let mut marker = None;
    let mut count = 0usize;
    for ch in line[indent_bytes..].chars() {
        match ch {
            ' ' | '\t' => {}
            '*' | '-' | '_' if marker.is_none_or(|seen| seen == ch) => {
                marker = Some(ch);
                count += 1;
            }
            _ => return false,
        }
    }
    count >= 3
}

fn is_setext_underline(line: &str) -> bool {
    is_setext_underline_at(line, 0)
}

fn is_setext_underline_at(line: &str, base_indent: usize) -> bool {
    let Some((indent_bytes, _)) = relative_leading_whitespace(line, base_indent) else {
        return false;
    };
    let rest = line[indent_bytes..].trim_end_matches([' ', '\t']);
    let Some(marker) = rest.chars().next() else {
        return false;
    };
    matches!(marker, '=' | '-') && rest.chars().all(|ch| ch == marker)
}

/// Returns whether `line` can start a list that interrupts an open paragraph.
/// `CommonMark` allows only non-blank items to interrupt a paragraph, and an
/// ordered list must start at 1.
fn list_item_interrupts_paragraph(line: &str) -> bool {
    let Some((_, _, content)) = list_item_content(line) else {
        return false;
    };
    if is_markdown_blank(content) {
        return false;
    }
    let (indent_bytes, _) = leading_whitespace(line, 0);
    let rest = &line[indent_bytes..];
    let bytes = rest.as_bytes();
    if bytes.first().is_some_and(|byte| byte.is_ascii_digit()) {
        let digits = bytes
            .iter()
            .take_while(|byte| byte.is_ascii_digit())
            .count();
        rest[..digits]
            .parse::<u32>()
            .is_ok_and(|number| number == 1)
    } else {
        true
    }
}

/// Returns `(marker indent, content indent)` when `line` starts a list item.
fn list_item_content_indent(line: &str) -> Option<(usize, usize)> {
    list_item_content(line)
        .map(|(marker_indent, content_indent, _)| (marker_indent, content_indent))
}

/// Returns `(marker indent, content indent, item content)` for a list item.
fn list_item_content(line: &str) -> Option<(usize, usize, &str)> {
    // `CommonMark` gives thematic breaks precedence over list items.
    if is_thematic_break(line) {
        return None;
    }
    let (indent_bytes, indent) = leading_whitespace(line, 0);
    let rest = &line[indent_bytes..];
    let bytes = rest.as_bytes();
    let marker_len = match bytes.first()? {
        b'-' | b'+' | b'*' => {
            if bytes.len() > 1 && !matches!(bytes[1], b' ' | b'\t') {
                return None;
            }
            1
        }
        b'0'..=b'9' => {
            let digits = bytes.iter().take_while(|b| b.is_ascii_digit()).count();
            if digits > 9 {
                return None;
            }
            let delimiter = *bytes.get(digits)?;
            if !matches!(delimiter, b'.' | b')') {
                return None;
            }
            if bytes
                .get(digits + 1)
                .is_some_and(|b| !matches!(b, b' ' | b'\t'))
            {
                return None;
            }
            digits + 1
        }
        _ => return None,
    };
    let after = &rest[marker_len..];
    let (spacing_bytes, spacing) = leading_whitespace(after, indent + marker_len);
    let content = if spacing > 4 {
        after
    } else {
        &after[spacing_bytes..]
    };
    // CommonMark: 5+ spaces after the marker collapse to one column of
    // padding, so the remaining spaces belong to an indented code block. An
    // item whose first line is blank ignores its trailing whitespace, so the
    // following lines are measured against one column of padding: `-   ` keeps
    // the same content indent as `-`.
    let padding = if is_markdown_blank(content) || spacing > 4 {
        1
    } else {
        spacing
    };
    Some((indent, indent + marker_len + padding, content))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FenceMarker {
    character: char,
    length: usize,
    has_info: bool,
    closes_fence: bool,
    base_indent: usize,
}

fn parse_fence_opener(line: &str) -> Option<FenceMarker> {
    parse_fence_opener_at(line, 0)
}

fn parse_fence_opener_at(line: &str, base_indent: usize) -> Option<FenceMarker> {
    parse_fence_opener_at_from(line, base_indent, 0)
}

fn parse_fence_opener_at_from(
    line: &str,
    base_indent: usize,
    start_column: usize,
) -> Option<FenceMarker> {
    let (indent_bytes, indent) = leading_whitespace(line, start_column);
    if indent < base_indent || indent - base_indent > 3 {
        return None;
    }
    let rest = &line[indent_bytes..];
    let character = rest.chars().next()?;
    if character != '`' && character != '~' {
        return None;
    }
    let length = rest.chars().take_while(|c| *c == character).count();
    if length < 3 {
        return None;
    }
    let info_string = &rest[length..];
    if character == '`' && info_string.contains('`') {
        return None;
    }
    Some(FenceMarker {
        character,
        length,
        has_info: !is_markdown_blank(info_string),
        // pulldown-cmark only accepts ASCII spaces after a closing fence.
        closes_fence: info_string.chars().all(|ch| ch == ' '),
        base_indent,
    })
}

fn line_closes_fence(line: &str, opener: FenceMarker) -> bool {
    line_closes_fence_from(line, opener, 0)
}

fn line_closes_fence_from(line: &str, opener: FenceMarker, start_column: usize) -> bool {
    parse_fence_opener_at_from(line, opener.base_indent, start_column).is_some_and(|fence| {
        fence.character == opener.character && fence.length >= opener.length && fence.closes_fence
    })
}

fn visible_width(input: &str) -> usize {
    strip_ansi(input).width()
}

fn strip_html_comments(input: &str) -> Cow<'_, str> {
    if !input.contains("<!--") {
        return Cow::Borrowed(input);
    }

    let mut output = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(start) = rest.find("<!--") {
        output.push_str(&rest[..start]);
        let after_open = &rest[start + 4..];
        let Some(end) = after_open.find("-->") else {
            output.push_str(&rest[start..]);
            return Cow::Owned(output);
        };
        rest = &after_open[end + 3..];
    }
    output.push_str(rest);
    Cow::Owned(output)
}

fn strip_ansi(input: &str) -> String {
    let mut output = String::new();
    let mut chars = input.chars().peekable();

    while let Some(ch) = chars.next() {
        if ch == '\u{1b}' {
            if chars.peek() == Some(&'[') {
                chars.next();
                for next in chars.by_ref() {
                    if next.is_ascii_alphabetic() {
                        break;
                    }
                }
            }
        } else {
            output.push(ch);
        }
    }

    output
}

#[cfg(test)]
mod tests {
    use super::{
        find_stream_safe_boundary, strip_ansi, MarkdownStreamState, Spinner, TerminalRenderer,
        MAX_DEFERRED_BYTES,
    };

    #[test]
    fn renders_markdown_with_styling_and_lists() {
        let terminal_renderer = TerminalRenderer::new();
        let markdown_output = terminal_renderer
            .render_markdown("# Heading\n\nThis is **bold** and *italic*.\n\n- item\n\n`code`");

        assert!(markdown_output.contains("Heading"));
        assert!(markdown_output.contains("• item"));
        assert!(markdown_output.contains("code"));
        assert!(markdown_output.contains('\u{1b}'));
    }

    #[test]
    fn renders_strikethrough_without_styling_following_text() {
        use crossterm::style::Stylize;

        let output = TerminalRenderer::new().render_markdown("~~obsolete~~ current");
        assert_eq!(output, format!("{} current", "obsolete".crossed_out()));
    }

    #[test]
    fn inline_html_and_math_inherit_only_enclosing_inline_styles() {
        use crossterm::style::Stylize;

        let renderer = TerminalRenderer::new();
        for (source, text) in [("<br>", "<br>"), ("$x$", "x"), ("$$y$$", "y")] {
            let output = renderer.render_markdown(&format!("~~***{source}***~~ {source}"));
            let styled = text.bold().italic().crossed_out();
            assert_eq!(output, format!("{styled} {text}"));
        }
    }

    #[test]
    fn footnote_references_inherit_only_enclosing_inline_styles() {
        use crossterm::style::Stylize;

        let output = TerminalRenderer::new().render_markdown("~~***[^old]***~~ [^new]");
        let old = "[old]".bold().italic().crossed_out();
        assert_eq!(output, format!("{old} [new]"));
    }

    #[test]
    fn image_markers_inherit_inline_styles_only_inside_the_span() {
        use crossterm::style::Stylize;

        let renderer = TerminalRenderer::new();
        let output = renderer.render_markdown("~~***![](old.png)***~~ ![](new.png)");
        let color = renderer.color_theme.link;
        let old = "[image:old.png]".with(color).bold().italic().crossed_out();
        let new = "[image:new.png]".with(color);
        assert_eq!(output, format!("{old} {new}"));
    }

    #[test]
    fn strikethrough_applies_only_to_enclosed_inline_code() {
        use crossterm::style::Stylize;

        let renderer = TerminalRenderer::new();
        let output = renderer.render_markdown("~~`old`~~ `new`");
        let color = renderer.color_theme.inline_code;
        let old = "`old`".with(color).crossed_out();
        let new = "`new`".with(color);
        assert_eq!(output, format!("{old} {new}"));
    }

    #[test]
    fn inline_code_inherits_emphasis_and_strong_without_color_changes() {
        use crossterm::style::Stylize;

        let renderer = TerminalRenderer::new();
        let output = renderer.render_markdown("**`a`** ***`b`*** *`c`* `d`");
        let color = renderer.color_theme.inline_code;
        let a = "`a`".with(color).bold();
        let b = "`b`".with(color).bold().italic();
        let c = "`c`".with(color).italic();
        let d = "`d`".with(color);
        assert_eq!(output, format!("{a} {b} {c} {d}"));
    }

    #[test]
    fn streamed_strikethrough_composes_with_strong_text() {
        use crossterm::style::Stylize;

        let renderer = TerminalRenderer::new();
        let mut stream = MarkdownStreamState::default();
        assert!(stream.push(&renderer, "~~**old").is_none());
        let output = stream.push(&renderer, "**~~\n\n").unwrap();
        let expected = "old".bold().crossed_out().with(renderer.color_theme.strong);
        assert_eq!(output, expected.to_string());
    }

    #[test]
    fn renders_links_as_colored_markdown_labels() {
        let terminal_renderer = TerminalRenderer::new();
        let markdown_output =
            terminal_renderer.render_markdown("See [Claw](https://example.com/docs) now.");
        let plain_text = strip_ansi(&markdown_output);

        assert!(plain_text.contains("[Claw](https://example.com/docs)"));
        assert!(markdown_output.contains('\u{1b}'));
    }

    #[test]
    fn blockquote_link_label_preserves_soft_break() {
        let output = TerminalRenderer::new().render_markdown("> See [first\n> second](url) now.");
        assert_eq!(strip_ansi(&output), "│ See [first\n│ second](url) now.");
    }

    #[test]
    fn nested_blockquote_link_label_preserves_hard_break() {
        let output = TerminalRenderer::new().render_markdown(">> [first  \n>> second](url)");
        assert_eq!(strip_ansi(&output), "│ │ [first\n│ │ second](url)");
    }

    #[test]
    fn highlights_fenced_code_blocks() {
        let terminal_renderer = TerminalRenderer::new();
        let markdown_output =
            terminal_renderer.markdown_to_ansi("```rust\nfn hi() { println!(\"hi\"); }\n```");
        let plain_text = strip_ansi(&markdown_output);

        assert!(plain_text.contains("╭─ rust"));
        assert!(plain_text.contains("fn hi"));
        assert!(markdown_output.contains('\u{1b}'));
        assert!(markdown_output.contains("[48;5;236m"));
    }

    #[test]
    fn fence_metadata_preserves_language_highlighting_and_title() {
        let renderer = TerminalRenderer::new();
        let rust = renderer.render_markdown("```rust\nfn main() {}\n```");
        let annotated = renderer.render_markdown("```rust title=main.rs\nfn main() {}\n```");

        assert!(strip_ansi(&annotated).starts_with("╭─ rust title=main.rs\n"));
        assert_eq!(annotated.lines().nth(1), rust.lines().nth(1));
    }

    #[test]
    fn renders_ordered_and_nested_lists() {
        let terminal_renderer = TerminalRenderer::new();
        let markdown_output =
            terminal_renderer.render_markdown("1. first\n2. second\n   - nested\n   - child");
        let plain_text = strip_ansi(&markdown_output);

        assert!(plain_text.contains("1. first"));
        assert!(plain_text.contains("2. second"));
        assert!(plain_text.contains("  • nested"));
        assert!(plain_text.contains("  • child"));
    }

    #[test]
    fn loose_parent_keeps_spacing_after_tight_children() {
        let output =
            TerminalRenderer::new().render_markdown("- parent\n  - child\n  - sibling\n\n- next");
        assert_eq!(
            strip_ansi(&output),
            "• parent\n\n  • child\n  • sibling\n\n• next"
        );
    }

    #[test]
    fn tight_nested_lists_resume_without_extra_blank_lines() {
        let output = TerminalRenderer::new()
            .render_markdown("1. parent\n   - child\n     - leaf\n   - sibling\n2. next\n\nAfter");
        assert_eq!(
            strip_ansi(&output),
            "1. parent\n  • child\n    • leaf\n  • sibling\n2. next\n\nAfter"
        );
    }

    #[test]
    fn headings_with_trailing_newlines_do_not_expand_block_spacing() {
        let output = TerminalRenderer::new().render_markdown("# First&#10;\n\nBody\n\n##\n\nAfter");
        assert_eq!(strip_ansi(&output), "First\n\nBody\n\nAfter");
    }

    #[test]
    fn headings_reuse_existing_block_separators() {
        let output = TerminalRenderer::new().render_markdown("> note\n\n# First\n\n## Second");
        assert_eq!(strip_ansi(&output), "│ note\n\nFirst\n\nSecond");
    }

    #[test]
    fn horizontal_rules_reuse_block_separators() {
        let renderer = TerminalRenderer::new();
        assert_eq!(
            strip_ansi(&renderer.render_markdown("Before\n\n---\n\nAfter")),
            "Before\n\n---\n\nAfter"
        );
        assert_eq!(
            strip_ansi(&renderer.render_markdown("Before\n\n---\n\n- item")),
            "Before\n\n---\n\n• item"
        );
        assert_eq!(
            strip_ansi(&renderer.render_markdown("Before\n\n---\n\n> quote")),
            "Before\n\n---\n\n│ quote"
        );
        assert_eq!(
            strip_ansi(&renderer.render_markdown("Before\n\n---\n\n---\n\nAfter")),
            "Before\n\n---\n\n---\n\nAfter"
        );
        assert_eq!(
            strip_ansi(&renderer.render_markdown("Before\n\n---")),
            "Before\n\n---"
        );
    }

    #[test]
    fn nested_blockquotes_resume_without_extra_blank_lines() {
        let output =
            TerminalRenderer::new().render_markdown("> outer\n> > nested\n>\n> resumed\n\nAfter");
        assert_eq!(
            strip_ansi(&output),
            "│ outer\n\n│ │ nested\n\n│ resumed\n\nAfter"
        );
    }

    #[test]
    fn preserves_blockquote_marker_across_soft_and_hard_breaks() {
        let output = TerminalRenderer::new()
            .render_markdown("> first\n> second  \n> third\n\noutside\nplain");
        let plain = strip_ansi(&output);
        assert_eq!(
            plain
                .lines()
                .filter(|line| !line.is_empty())
                .collect::<Vec<_>>(),
            ["│ first", "│ second", "│ third", "outside", "plain"]
        );
    }

    #[test]
    fn blockquote_entity_newline_preserves_depth() {
        let output = TerminalRenderer::new().render_markdown(">> **first&#10;second**");
        assert_eq!(strip_ansi(&output), "│ │ first\n│ │ second");
    }

    #[test]
    fn blockquote_entity_newline_in_link_has_one_marker() {
        let output = TerminalRenderer::new().render_markdown("> [first&NewLine;second](url)");
        assert_eq!(strip_ansi(&output), "│ [first\n│ second](url)");
    }

    #[test]
    fn blockquote_heading_and_following_paragraph_keep_depth() {
        let output = TerminalRenderer::new().render_markdown(">> # Title\n>> body");
        assert_eq!(strip_ansi(&output).trim(), "│ │ Title\n\n│ │ body");
    }

    #[test]
    fn blockquote_lists_prefix_each_item_once() {
        let renderer = TerminalRenderer::new();
        let tight = renderer.render_markdown("> - first\n> - second");
        assert_eq!(strip_ansi(&tight).trim(), "│ • first\n│ • second");

        let loose = renderer.render_markdown(">> 1. first\n>>\n>> 2. second");
        assert_eq!(strip_ansi(&loose), "│ │ 1. first\n\n│ │ 2. second");
    }

    #[test]
    fn blockquote_tight_definition_list_preserves_depth() {
        let output = TerminalRenderer::new().render_markdown("> term\n> : definition");
        assert_eq!(strip_ansi(&output), "│ term\n│ definition");
    }

    #[test]
    fn nested_blockquote_tight_definition_list_preserves_depth() {
        let output = TerminalRenderer::new().render_markdown(">> term\n>> : definition");
        assert_eq!(strip_ansi(&output), "│ │ term\n│ │ definition");
    }

    #[test]
    fn blockquote_definition_with_nested_quote_has_no_marker_only_line() {
        let output = TerminalRenderer::new().render_markdown("> term\n> : > inner");
        assert_eq!(strip_ansi(&output), "│ term\n│ │ inner");
    }

    #[test]
    fn blockquote_html_prefixes_block_lines_but_not_inline_tags() {
        let renderer = TerminalRenderer::new();
        let output = renderer.render_markdown(">> <div>\n>> text\n>> </div>");
        assert_eq!(strip_ansi(&output), "│ │ <div>\n│ │ text\n│ │ </div>");
        assert_eq!(
            strip_ansi(&renderer.render_markdown("> a <b>word</b>")),
            "│ a <b>word</b>"
        );
    }

    #[test]
    fn blockquote_multiline_inline_html_preserves_depth() {
        let output = TerminalRenderer::new()
            .render_markdown(">> before <span\n>> title='x'>text</span> after");
        assert_eq!(
            strip_ansi(&output),
            "│ │ before <span\n│ │ title='x'>text</span> after"
        );
    }

    #[test]
    fn blockquote_multiline_inline_html_in_link_has_one_marker() {
        let output =
            TerminalRenderer::new().render_markdown("> [a <span\n> title='x'>b</span>](url)");
        assert_eq!(
            strip_ansi(&output),
            "│ [a <span\n│ title='x'>b</span>](url)"
        );
    }

    #[test]
    fn blockquote_multiline_math_preserves_depth() {
        let renderer = TerminalRenderer::new();
        let display = renderer.render_markdown(">> $$a +\n>> b$$");
        assert_eq!(strip_ansi(&display), "│ │ a +\n│ │ b");
        let inline = renderer.render_markdown("> sum $a +\n> b$ here");
        assert_eq!(strip_ansi(&inline), "│ sum a +\n│ b here");
    }

    #[test]
    fn blockquote_multiline_math_in_link_has_one_marker() {
        let output = TerminalRenderer::new().render_markdown("> [sum $a +\n> b$](url)");
        assert_eq!(strip_ansi(&output), "│ [sum a +\n│ b](url)");
    }

    #[test]
    fn blockquote_rules_follow_depth() {
        let renderer = TerminalRenderer::new();
        assert_eq!(strip_ansi(&renderer.render_markdown("> ---")), "│ ---");
        assert_eq!(strip_ansi(&renderer.render_markdown(">> ***")), "│ │ ---");
    }

    #[test]
    fn code_frame_footer_starts_a_new_line_at_eof() {
        let renderer = TerminalRenderer::new();
        for markdown in ["```\nlast", "```\nlast\n", "```\nlast\n```"] {
            let output = renderer.render_markdown(markdown);
            assert_eq!(strip_ansi(&output), "╭─ code\nlast\n╰─");
        }
    }

    #[test]
    fn quoted_code_frame_footer_keeps_depth_at_eof() {
        let output = TerminalRenderer::new().render_markdown(">> ```\n>> last");
        assert_eq!(strip_ansi(&output), "│ │ ╭─ code\n│ │ last\n│ │ ╰─");
    }

    #[test]
    fn blockquote_code_prefixes_frame_and_body() {
        let output = TerminalRenderer::new().render_markdown(">> ```\n>> a\n>> b\n>> ```");
        assert_eq!(strip_ansi(&output), "│ │ ╭─ code\n│ │ a\n│ │ b\n│ │ ╰─");
    }

    #[test]
    fn blockquote_table_prefixes_header_separator_and_rows() {
        let output = TerminalRenderer::new().render_markdown(">> | x |\n>> |---|\n>> | y |");
        assert_eq!(strip_ansi(&output), "│ │ │ x │\n│ │ │───│\n│ │ │ y │");
    }

    #[test]
    fn blockquote_table_link_continuation_gets_quote_depth_once() {
        let output = TerminalRenderer::new()
            .render_markdown(">> | x |\n>> |---|\n>> | [first&#10;second](url) |");
        let plain = strip_ansi(&output);
        assert!(
            plain.ends_with("│ │ │ [first       │\n│ │ │ second](url) │"),
            "{plain}"
        );
    }

    #[test]
    fn aligns_multiline_table_headers_and_uneven_cells() {
        let output = TerminalRenderer::new().render_markdown(
            "| A&#10;字 | B |\n| --- | ---: |\n| x | 12&#10;3 |\n| ab&#10;c | 4 |",
        );
        assert_eq!(
            strip_ansi(&output),
            "│ A  │  B │\n│ 字 │    │\n│────┼────│\n│ x  │ 12 │\n│    │  3 │\n│ ab │  4 │\n│ c  │    │"
        );
    }

    #[test]
    fn directly_nested_blockquote_has_no_marker_only_line() {
        let output = TerminalRenderer::new().render_markdown(">> inner");
        assert_eq!(strip_ansi(&output).trim(), "│ │ inner");
    }

    #[test]
    fn preserves_nested_blockquote_depth() {
        let output = TerminalRenderer::new()
            .render_markdown("> outer\n> > inner\n> > next\n> >\n> > more\n>\n> back\n\noutside");
        let plain = strip_ansi(&output);
        assert_eq!(
            plain
                .lines()
                .filter(|line| !line.is_empty())
                .collect::<Vec<_>>(),
            [
                "│ outer",
                "│ │ inner",
                "│ │ next",
                "│ │ more",
                "│ back",
                "outside"
            ]
        );
    }

    #[test]
    fn preserves_blockquote_marker_across_paragraphs() {
        let output = TerminalRenderer::new().render_markdown("> first\n>\n> second\n\noutside");
        let plain = strip_ansi(&output);
        assert_eq!(
            plain
                .lines()
                .filter(|line| !line.is_empty())
                .collect::<Vec<_>>(),
            ["│ first", "│ second", "outside"]
        );
    }

    #[test]
    fn renders_tables_with_alignment() {
        let terminal_renderer = TerminalRenderer::new();
        let markdown_output = terminal_renderer
            .render_markdown("| Name | Value |\n| ---- | ----- |\n| alpha | 1 |\n| beta | 22 |");
        let plain_text = strip_ansi(&markdown_output);
        let lines = plain_text.lines().collect::<Vec<_>>();

        assert_eq!(lines[0], "│ Name  │ Value │");
        assert_eq!(lines[1], "│───────┼───────│");
        assert_eq!(lines[2], "│ alpha │ 1     │");
        assert_eq!(lines[3], "│ beta  │ 22    │");
        assert!(markdown_output.contains('\u{1b}'));
    }

    #[test]
    fn honors_markdown_column_alignment_in_headers_and_rows() {
        let output = TerminalRenderer::new().render_markdown(
            "| A | B | C |\n| :--- | :---: | ---: |\n| word | wide | 東京 |\n| x | **字** | 7 |",
        );
        assert_eq!(
            strip_ansi(&output).trim(),
            "│ A    │  B   │    C │\n│──────┼──────┼──────│\n│ word │ wide │ 東京 │\n│ x    │  字  │    7 │"
        );
    }

    #[test]
    fn table_tabs_do_not_move_borders_to_terminal_tab_stops() {
        let output = TerminalRenderer::new()
            .render_markdown("| A | B |\n| --- | ---: |\n| a\tb | 1 |\n| abc | 22 |");
        assert_eq!(
            strip_ansi(&output),
            "│ A   │  B │\n│─────┼────│\n│ a b │  1 │\n│ abc │ 22 │"
        );
    }

    #[test]
    fn aligns_styled_table_cells_by_terminal_width() {
        let output = TerminalRenderer::new()
            .render_markdown("| X | Y |\n| --- | --- |\n| **東京** | é |\n| abc | z |");
        assert_eq!(
            strip_ansi(&output).trim(),
            "│ X    │ Y │\n│──────┼───│\n│ 東京 │ é │\n│ abc  │ z │"
        );
    }

    #[test]
    fn stream_boundary_waits_for_a_complete_closing_fence_line() {
        assert_eq!(find_stream_safe_boundary("~~~text\n~~~"), None);
        assert_eq!(find_stream_safe_boundary("~~~text\n~~~more\n\n"), None);
    }

    #[test]
    fn streaming_preserves_indentation_split_from_code() {
        let renderer = TerminalRenderer::new();
        let mut state = MarkdownStreamState::default();
        let intro = state.push(&renderer, "Intro\n\n    ").expect("intro");
        assert_eq!(state.push(&renderer, "example"), None);
        let code = state.flush(&renderer).expect("code");
        assert_eq!(
            strip_ansi(&(intro + &code)),
            strip_ansi(&renderer.render_markdown("Intro\n\n    example"))
        );
    }

    #[test]
    fn streaming_state_waits_for_complete_blocks() {
        let renderer = TerminalRenderer::new();
        let mut state = MarkdownStreamState::default();

        assert_eq!(state.push(&renderer, "# Heading"), None);
        let flushed = state
            .push(&renderer, "\n\nParagraph\n\n")
            .expect("completed block");
        let plain_text = strip_ansi(&flushed);
        assert!(plain_text.contains("Heading"));
        assert!(plain_text.contains("Paragraph"));

        assert_eq!(state.push(&renderer, "```rust\nfn main() {}\n"), None);
        let code = state
            .push(&renderer, "```\n")
            .expect("closed code fence flushes");
        assert!(strip_ansi(&code).contains("fn main()"));
    }

    #[test]
    fn streaming_state_holds_outer_fence_with_nested_inner_fence() {
        let renderer = TerminalRenderer::new();
        let mut state = MarkdownStreamState::default();

        assert_eq!(
            state.push(&renderer, "````markdown\n```rust\nfn inner() {}\n"),
            None,
            "inner triple backticks must not close the outer four-backtick fence"
        );
        assert_eq!(
            state.push(&renderer, "```\n"),
            None,
            "closing the inner fence must not flush the outer fence"
        );
        let flushed = state
            .push(&renderer, "````\n")
            .expect("closing the outer four-backtick fence flushes the buffered block");
        let plain_text = strip_ansi(&flushed);
        assert!(plain_text.contains("fn inner()"));
        assert!(plain_text.contains("```rust"));
    }

    #[test]
    fn streaming_state_distinguishes_backtick_and_tilde_fences() {
        let renderer = TerminalRenderer::new();
        let mut state = MarkdownStreamState::default();

        assert_eq!(state.push(&renderer, "~~~text\n"), None);
        assert_eq!(
            state.push(&renderer, "```\nstill inside tilde fence\n"),
            None,
            "a backtick fence cannot close a tilde-opened fence"
        );
        assert_eq!(state.push(&renderer, "```\n"), None);
        let flushed = state
            .push(&renderer, "~~~\n")
            .expect("matching tilde marker closes the fence");
        let plain_text = strip_ansi(&flushed);
        assert!(plain_text.contains("still inside tilde fence"));
    }

    #[test]
    fn renders_nested_fenced_code_block_preserves_inner_markers() {
        let terminal_renderer = TerminalRenderer::new();
        let markdown_output =
            terminal_renderer.markdown_to_ansi("````markdown\n```rust\nfn nested() {}\n```\n````");
        let plain_text = strip_ansi(&markdown_output);

        assert!(plain_text.contains("╭─ markdown"));
        assert!(plain_text.contains("```rust"));
        assert!(plain_text.contains("fn nested()"));
    }

    #[test]
    fn spinner_advances_frames() {
        let terminal_renderer = TerminalRenderer::new();
        let mut spinner = Spinner::new();
        let mut out = Vec::new();
        spinner
            .tick("Working", terminal_renderer.color_theme(), &mut out)
            .expect("tick succeeds");
        spinner
            .tick("Working", terminal_renderer.color_theme(), &mut out)
            .expect("tick succeeds");

        let output = String::from_utf8_lossy(&out);
        assert!(output.contains("Working"));
    }

    #[test]
    fn streamed_paragraphs_match_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let mut state = MarkdownStreamState::default();
        let mut output = state.push(&renderer, "First.\n\n").unwrap();
        output.push_str(&state.push(&renderer, "**Second.**\n\nLast.").unwrap());
        output.push_str(&state.flush(&renderer).unwrap());
        assert_eq!(
            output,
            renderer.render_markdown("First.\n\n**Second.**\n\nLast.")
        );
    }

    #[test]
    fn streamed_indented_code_preserves_blank_lines() {
        let renderer = TerminalRenderer::new();
        let markdown = "Intro\n\n    first\n\n    second\n\nOutro";
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in ["Intro\n\n", "    first\n\n", "    second\n\n", "Outro"] {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(output, renderer.render_markdown(markdown));
    }

    #[test]
    fn streaming_text_before_code_block_preserves_newline_boundary() {
        let renderer = TerminalRenderer::new();
        let mut state = MarkdownStreamState::default();

        // Simulate streaming: paragraph text arrives in one chunk
        assert_eq!(
            state.push(&renderer, "This is some text."),
            None,
            "incomplete paragraph should not flush"
        );

        // Then code block arrives in the next chunk
        let rendered = state
            .push(&renderer, "\n\n```rust\nfn main() {}\n```\n")
            .expect("fenced block should trigger flush");
        let plain_text = strip_ansi(&rendered);

        // Verify the paragraph text and code block are present
        assert!(plain_text.contains("This is some text."));
        assert!(plain_text.contains("fn main()"));

        // The critical check: there should be a blank line between the paragraph and code block
        // The paragraph ends, then there should be newlines before the code block marker
        let lines: Vec<&str> = plain_text.lines().collect();
        let text_line_idx = lines
            .iter()
            .position(|line| line.contains("This is some text."))
            .expect("find text line");
        // Skip past the text line and find the code block
        let code_marker_idx = lines[text_line_idx + 1..]
            .iter()
            .position(|line| line.contains("╭─ rust"))
            .map(|i| i + text_line_idx + 1);

        // There should be at least one empty line between the text and the code block marker
        if let Some(code_idx) = code_marker_idx {
            assert!(
                code_idx > text_line_idx + 1,
                "there should be spacing between paragraph and code block"
            );
        }
    }

    #[test]
    fn rendering_paragraph_immediately_before_code_block_has_blank_line() {
        let renderer = TerminalRenderer::new();
        let markdown = "This is a paragraph.\n\n```rust\nfn main() {}\n```";
        let output = renderer.markdown_to_ansi(markdown);
        let plain_text = strip_ansi(&output);
        let lines: Vec<&str> = plain_text.lines().collect();

        // Find the paragraph and code block
        let text_idx = lines
            .iter()
            .position(|l| l.contains("This is a paragraph."))
            .expect("find paragraph");
        let code_idx = lines[text_idx + 1..]
            .iter()
            .position(|l| l.contains("╭─ rust"))
            .map(|i| i + text_idx + 1)
            .expect("find code block");

        // There should be at least one blank line between them
        assert!(
            code_idx > text_idx + 1,
            "code block should not immediately follow paragraph"
        );
    }

    #[test]
    fn code_block_ending_with_trailing_text_preserves_spacing() {
        let renderer = TerminalRenderer::new();
        let markdown = "```rust\nfn main() {}\n```\n\nText after.";
        let output = renderer.markdown_to_ansi(markdown);
        let plain_text = strip_ansi(&output);

        // The code block should end with "╰─" followed by blank lines, then text
        assert!(
            plain_text.contains("\u{256d}\u{2500}"),
            "should contain code block close marker"
        );
        assert!(
            plain_text.contains("\n\nText"),
            "should have blank line before text"
        );
    }

    #[test]
    fn streaming_code_block_preserves_trailing_newlines() {
        let renderer = TerminalRenderer::new();
        let mut state = MarkdownStreamState::default();
        let markdown = "Text before.\n\n```rust\nfn test() {}\n```\n\nText after.";

        // Debug: let's check what the code block part alone renders to
        let code_part = "```rust\nfn test() {}\n```\n\nText after.";
        let code_rendered = strip_ansi(&renderer.markdown_to_ansi(code_part));

        // Simulate the streaming at split position 1
        let r1 = state.push(&renderer, "T").map(|s| strip_ansi(&s));
        let r2 = state
            .push(
                &renderer,
                "ext before.\n\n```rust\nfn test() {}\n```\n\nText after.",
            )
            .map(|s| strip_ansi(&s));

        // After r2, the pending should contain the code block part
        let pending_before_r3 = state.pending.clone();

        let r3 = state.flush(&renderer).map(|s| strip_ansi(&s));

        // Combine the results
        let mut full_streamed = String::new();
        if let Some(s) = &r1 {
            full_streamed.push_str(s);
        }
        if let Some(s) = &r2 {
            full_streamed.push_str(s);
        }
        if let Some(s) = &r3 {
            full_streamed.push_str(s);
        }

        let full_rendered = strip_ansi(&renderer.markdown_to_ansi(markdown));

        assert_eq!(full_streamed, full_rendered,
            "Streaming mismatch.\n\nCode part alone renders to: {:?}\nPending before r3: {:?}\n\nBreakdown:\n  r1: {:?}\n  r2: {:?}\n  r3: {:?}\n\nExpected:\n{:?}\n\nGot:\n{:?}",
            code_rendered, pending_before_r3, r1, r2, r3, full_rendered, full_streamed);
    }

    #[test]
    fn streaming_with_split_at_every_byte_position_produces_consistent_output() {
        let renderer = TerminalRenderer::new();
        let markdown = "Text before.\n\n```rust\nfn test() {}\n```\n\nText after.";

        // First, render the full document
        let full_output = renderer.markdown_to_ansi(markdown);
        let full_plain = strip_ansi(&full_output);

        // Now simulate streaming by splitting at different positions
        for split_pos in 1..markdown.len() {
            let mut state = MarkdownStreamState::default();
            let part1 = &markdown[..split_pos];
            let part2 = &markdown[split_pos..];

            // Try to push both parts
            let r1 = state.push(&renderer, part1);
            let r2 = state.push(&renderer, part2);
            let final_r = state.flush(&renderer);

            // Reconstruct the streamed output
            let mut streamed_output = String::new();
            if let Some(out) = r1 {
                streamed_output.push_str(&out);
            }
            if let Some(out) = r2 {
                streamed_output.push_str(&out);
            }
            if let Some(out) = final_r {
                streamed_output.push_str(&out);
            }

            let streamed_plain = strip_ansi(&streamed_output);

            if streamed_plain != full_plain {
                eprintln!("\n=== MISMATCH at split position {} ===", split_pos);
                eprintln!("Part 1: {:?}", part1);
                eprintln!("Part 2: {:?}", part2);
                eprintln!("\nExpected (full):");
                eprintln!("{:?}", full_plain);
                eprintln!("\nGot (streamed):");
                eprintln!("{:?}", streamed_plain);
                eprintln!("\nStreamed rendered output:");
                eprintln!("{:?}", streamed_output);
            }

            assert_eq!(
                streamed_plain, full_plain,
                "streaming with split at position {} produces different output",
                split_pos
            );
        }
    }

    #[test]
    fn stream_boundary_closes_a_crlf_fence() {
        let markdown = "~~~rust\r\nfn main() {}\r\n~~~\r\nmore";
        let after_close = markdown.find("more").expect("tail");
        assert_eq!(find_stream_safe_boundary(markdown), Some(after_close));
    }

    #[test]
    fn link_labels_preserve_enclosing_inline_styles() {
        use crossterm::style::Stylize;

        let renderer = TerminalRenderer::new();
        let output = renderer
            .render_markdown("~~***[Claw](https://example.com)***~~ [plain](https://example.com)");
        let color = renderer.color_theme.link;
        let old = "[Claw](https://example.com)"
            .with(color)
            .bold()
            .italic()
            .crossed_out()
            .underlined();
        let new = "[plain](https://example.com)".with(color).underlined();
        assert_eq!(output, format!("{old} {new}"));
    }

    #[test]
    fn image_markers_do_not_leak_alt_text() {
        use crossterm::style::Stylize;

        let renderer = TerminalRenderer::new();
        let color = renderer.color_theme.link;
        let marker = "[image:diagram.png]".with(color);
        assert_eq!(
            renderer.render_markdown("![diagram](diagram.png)"),
            marker.to_string()
        );
        assert_eq!(
            renderer.render_markdown("![**bold** `code`](diagram.png)"),
            marker.to_string()
        );
        assert_eq!(
            strip_ansi(&renderer.render_markdown("[![alt](img.png)](https://example.com)")),
            "[[image:img.png]](https://example.com)"
        );
    }

    #[test]
    fn html_comments_are_omitted_without_hiding_other_text() {
        let renderer = TerminalRenderer::new();
        let plain = strip_ansi(
            &renderer.render_markdown(
                "Before\n\n<!-- react text separator -->\n\nAfter <thinking>visible</thinking><!-- -->tail",
            ),
        );
        assert!(!plain.contains("<!--"), "{plain}");
        assert!(!plain.contains("-->"), "{plain}");
        assert!(plain.contains("Before"), "{plain}");
        assert!(plain.contains("After"), "{plain}");
        assert!(plain.contains("visible"), "{plain}");
        assert!(plain.contains("tail"), "{plain}");
        assert!(plain.contains("<thinking>"), "{plain}");
        assert!(plain.contains("</thinking>"), "{plain}");

        let mixed =
            strip_ansi(&renderer.render_markdown("<!-- leading --> <div>html stays visible</div>"));
        assert!(!mixed.contains("<!--"), "{mixed}");
        assert!(!mixed.contains("-->"), "{mixed}");
        assert!(mixed.contains("<div>html stays visible</div>"), "{mixed}");

        assert_eq!(renderer.render_markdown("<!-- hidden -->"), "");
        assert_eq!(
            strip_ansi(&renderer.render_markdown("> <!-- hidden -->\n> visible")),
            "│ visible"
        );
        assert!(
            strip_ansi(&renderer.render_markdown("```html\n<!-- keep -->\n```"))
                .contains("<!-- keep -->")
        );
    }

    #[test]
    fn link_labels_preserve_inner_inline_styles() {
        use crossterm::style::Stylize;

        let renderer = TerminalRenderer::new();
        let output = renderer.render_markdown("[**bold**](url)");
        let color = renderer.color_theme.link;
        let opening = "[".with(color).underlined();
        let label = "bold".with(color).bold().underlined();
        let closing = "](url)".with(color).underlined();
        assert_eq!(output, format!("{opening}{label}{closing}"));
    }

    #[test]
    fn markdown_preserves_ascii_punctuation() {
        let renderer = TerminalRenderer::new();
        let source = "\"quoted\" 'single' --flag --- wait... don't";
        assert_eq!(strip_ansi(&renderer.render_markdown(source)), source);
    }

    #[test]
    fn html_blocks_keep_blank_line_before_following_blocks() {
        let renderer = TerminalRenderer::new();
        for (source, expected) in [
            ("<div>hi</div>\n\nafter", "<div>hi</div>\n\nafter"),
            (
                "<div>a</div>\n\n<div>b</div>\n\nAfter",
                "<div>a</div>\n\n<div>b</div>\n\nAfter",
            ),
            ("<div>hi</div>\n\n- item", "<div>hi</div>\n\n• item"),
            ("> <div>hi</div>\n>\n> after", "│ <div>hi</div>\n\n│ after"),
        ] {
            assert_eq!(
                strip_ansi(&renderer.render_markdown(source)),
                expected,
                "source: {source:?}"
            );
        }
    }

    #[test]
    fn multiline_html_comments_are_omitted() {
        let renderer = TerminalRenderer::new();
        for (source, expected) in [
            ("Before\n<!--\nhidden\n-->\nAfter", "Before\n\nAfter"),
            (
                "<!--\nhidden\n-->\n<div>visible</div>",
                "<div>visible</div>",
            ),
        ] {
            let output = renderer.render_markdown(source);
            let plain = strip_ansi(&output);
            assert!(!plain.contains("<!--"), "{plain}");
            assert!(!plain.contains("hidden"), "{plain}");
            assert_eq!(plain, expected, "source: {source:?}");
        }
    }

    #[test]
    fn streamed_multiline_html_comments_span_blank_lines() {
        let renderer = TerminalRenderer::new();
        let markdown = "Before\n\n<!--\nhidden\n\nstill hidden\n-->\n\nAfter";
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in [
            "Before\n\n",
            "<!--\nhidden\n\n",
            "still hidden\n-->\n\n",
            "After",
        ] {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }

        assert_eq!(strip_ansi(&output), "Before\n\nAfter");
        assert_eq!(
            strip_ansi(&output),
            strip_ansi(&renderer.render_markdown(markdown))
        );
    }

    #[test]
    fn streamed_block_endings_match_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        for markdown in [
            "ends with |\n\n",
            "Before\n\n---\n\n",
            "```rust\nfn main() {}\n```\n\n",
            "| A | B |\n| --- | --- |\n| x | y |\n\n",
        ] {
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            if let Some(rendered) = state.push(&renderer, markdown) {
                output.push_str(&rendered);
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(
                output,
                renderer.render_markdown(markdown),
                "markdown: {markdown:?}"
            );
        }

        let markdown = "ends with |\n\nAfter";
        let mut state = MarkdownStreamState::default();
        let mut output = state
            .push(&renderer, "ends with |\n\n")
            .expect("complete block");
        if let Some(rendered) = state.push(&renderer, "After") {
            output.push_str(&rendered);
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(output, renderer.render_markdown(markdown));
    }

    #[test]
    fn nested_fenced_blocks_upgrade_all_enclosing_fences() {
        let renderer = TerminalRenderer::new();
        let markdown = "```markdown\n```rust\n```py\nx\n```\n```\n```";
        let output = strip_ansi(&renderer.render_markdown(markdown));
        assert_eq!(output, "╭─ markdown\n````rust\n```py\nx\n```\n````\n╰─");
    }

    #[test]
    fn streamed_nested_fences_match_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "```markdown\n```rust\nfn x() {}\n```\n```\n\nAfter";
        let expected = renderer.render_markdown(markdown);

        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in [
            "```markdown\n",
            "```rust\n",
            "fn x() {}\n",
            "```\n",
            "```\n\n",
            "After",
        ] {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(output, expected);

        let nested = "```markdown\n```rust\n```py\nx\n```\n```\n```";
        let expected = renderer.render_markdown(nested);
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for ch in nested.chars() {
            let chunk = ch.to_string();
            if let Some(rendered) = state.push(&renderer, &chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(output, expected);
    }

    #[test]
    fn streamed_html_blocks_keep_blank_line_content_literal() {
        let renderer = TerminalRenderer::new();
        for markdown in [
            "<script>\nconst a = 1;\n\n**bold**\n</script>\n\nAfter",
            "<pre>\na\n\n**bold**\n</pre>\n\nAfter",
            "<style>\n.a {}\n\n**bold**\n</style>\n\nAfter",
            "<textarea>\na\n\n**bold**\n</textarea>\n\nAfter",
            "<?php\na\n\n**bold**\n?>\n\nAfter",
            "<!DOCTYPE\nhtml\n\n**bold**\n>\n\nAfter",
            "<![CDATA[\na\n\n**bold**\n]]>\n\nAfter",
        ] {
            let expected = renderer.render_markdown(markdown);
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(output, expected, "markdown: {markdown:?}");
            assert!(
                strip_ansi(&output).contains("**bold**"),
                "markdown: {markdown:?}"
            );
        }
    }

    #[test]
    fn definition_lists_end_with_block_separator() {
        let renderer = TerminalRenderer::new();
        for (source, expected) in [
            ("Term\n: definition\n\nNext", "Term\ndefinition\n\nNext"),
            ("Term\n: def\n\n- item", "Term\ndef\n\n• item"),
            ("Term\n: def\n\n> quote", "Term\ndef\n\n│ quote"),
            ("Term\n: def1\n: def2\n\nNext", "Term\ndef1\ndef2\n\nNext"),
            (
                "Term 1\n: def1\n\nTerm 2\n: def2\n\nNext",
                "Term 1\ndef1\nTerm 2\ndef2\n\nNext",
            ),
        ] {
            assert_eq!(
                strip_ansi(&renderer.render_markdown(source)),
                expected,
                "source: {source:?}"
            );
        }
    }

    #[test]
    fn streamed_definition_lists_match_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "Before\n\nTerm\n: definition\n\nAfter";
        let expected = renderer.render_markdown(markdown);

        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in ["Before\n\n", "Term\n", ": definition\n\n", "After"] {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(output, expected);
    }

    #[test]
    fn streamed_link_reference_definitions_resolve_later_references() {
        let renderer = TerminalRenderer::new();
        for markdown in [
            "[ref]: https://example.com\n\nSee [the docs][ref].",
            "[ref]: https://example.com \"Guide\"\n\nFirst [one][ref]\n\nSecond [two][ref]",
            "[a]: https://a.example\n[b]: https://b.example\n\nUse [a] and [b].\n\nAgain [a][a].",
        ] {
            let expected = renderer.render_markdown(markdown);
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(output, expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_tab_indented_list_continuations_match_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        for markdown in [
            "- a\n\n\tcode\n\nAfter",
            "- a\n\n\t- child\n\nAfter",
            "- a\n\n\t> quote\n\n\tcontinued",
            "-\titem\n\n\tcontinuation",
            "- a\n\n  \t- child",
        ] {
            let expected = strip_ansi(&renderer.render_markdown(markdown));
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_nested_lists_match_one_shot_across_blank_line() {
        let renderer = TerminalRenderer::new();
        for markdown in [
            "- parent\n  - child\n\n  - sibling",
            "- parent\n\n  - child",
            "1. parent\n   1. child\n\n   2. sibling",
        ] {
            let expected = renderer.render_markdown(markdown);
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(
                strip_ansi(&output),
                strip_ansi(&expected),
                "markdown: {markdown:?}"
            );
        }
    }

    #[test]
    fn streamed_wide_list_padding_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        for markdown in [
            "-     code\n\n    more code\n\nAfter",
            "1.     code\n\n   after",
            "-     code\n\n  after",
        ] {
            let expected = strip_ansi(&renderer.render_markdown(markdown));
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_definition_list_continuations_match_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        for markdown in [
            "Term\n: def\n\n    code\n\nAfter",
            "Term\n: def\n\nTerm2\n: def2\n\nAfter",
            "a\n: b\n\n\tc",
            "Term\n: def1\n\n: def2\n\nAfter",
            "Term\n: def\n\n  continuation\n\nAfter",
        ] {
            let expected = strip_ansi(&renderer.render_markdown(markdown));
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_block_tag_html_blocks_match_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        for markdown in [
            "<div>\n```\n```\n- item\n\nAfter",
            "</div>\n```\n```\n# heading\n\nAfter",
            "<table>\n```\n```\n- row\n\n- after",
        ] {
            let expected = strip_ansi(&renderer.render_markdown(markdown));
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_definition_lists_inside_lists_match_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        for markdown in [
            "- outer\n\n  Term\n  : def\n\n  - inner\n\nAfter",
            "- outer\n\n  Term\n  : def\n\n  1. inner\n\nAfter",
            "1. outer\n\n   Term\n   : def\n\n   1. inner\n\nAfter",
        ] {
            let expected = strip_ansi(&renderer.render_markdown(markdown));
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_complete_tag_html_blocks_match_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        for markdown in [
            "<custom-tag>\n```\n```\n- item\n\nAfter",
            "<span>\n```\n```\n- item\n\nAfter",
            "<a href=\"x\">\n```\n```\n- item\n\nAfter",
            "<a title=\"a > b\">\n# heading\n- item\n\nAfter",
            "</custom-tag>\n```\n```\n- item\n\nAfter",
            "<custom-tag />\n**bold**\n\nAfter",
        ] {
            let expected = strip_ansi(&renderer.render_markdown(markdown));
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_inline_complete_tags_do_not_interrupt_paragraphs() {
        let renderer = TerminalRenderer::new();
        for markdown in [
            "para\n<custom>\n```\n\nTerm 2\n",
            "para\n<custom />\n```\n\nTerm 2\n",
            "para\n<span>\n```\n\nTerm 2\n",
            "para\n<a href=\"x\">\n```\n\nTerm 2\n",
            "1. a\n<custom>\n  ```\n\nTerm 2\n",
        ] {
            let expected = strip_ansi(&renderer.render_markdown(markdown));
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_definition_list_after_tab_only_line_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let reproducer = "  code\n\n\t\n  : x\n";
        assert_eq!(strip_ansi(&renderer.render_markdown(reproducer)), "code\nx");
        for markdown in [
            reproducer,
            "  code\n\n\t\n  : x",
            "  code\n\n\t\t\n  : x\n",
            "  code\n\n \t \n  : x\n",
            "  code\n\n\t\n: x\n",
            "  code\n\n\t\n   : x\n",
            "  code\r\n\r\n\t\r\n  : x\r\n",
            "  code\n\n\t\n    : x\n",
        ] {
            let expected = renderer.render_markdown(markdown);
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(output, expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_loose_definition_lists_match_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        for markdown in [
            "a\n\n: def\n\nAfter",
            "Term\n\n: def\n\nAfter",
            "a\nb\n\n: def\n\nAfter",
            "a\n\n: def\n\n: def2\n\nAfter",
            "a\n\n: def1\n\n: def2\n\nAfter",
            "a\n\n: def1\n\n    code\n\n: def2\n\nAfter",
            "a\n\n: def1\n\n  para2\n\n: def2\n\nAfter",
            "a\n\n: def\n\n```\ncode\n```\n\nAfter",
            "a\n\n: def\n\n- item\n\nAfter",
            "a\n\n: def\n\n  - item\n\nAfter",
            "a\n\n: def\n\n  > quote\n\nAfter",
            "a\n\n: def\n\n<div>\nx\n</div>\n\nAfter",
            "a\n\n: def\n  continuation\n\nAfter",
            "a\n\n: def\n\n  continuation\n\nAfter",
            "a\n\n: def\n\nAfter\n: def2\n\nEnd",
            "a\n\n: def\n\n: def2",
            "a\n\n: def",
            "a\n\n: def\n\n",
            "a\n\n: def\n\nb\n\n: def2",
            "a\n\n: \n\nAfter",
            "a\n\n:x\n\nAfter",
            "a\n\n  : def\n\nAfter",
            "a\n\n:def\n\nAfter",
            "a\n\n\n: def\n\nAfter",
            "a\n\n: \n\n: def2\n\nAfter",
            "a\n\n[ref]: https://x\n\n: def\n\n[ref]",
            "a\n\n: def\n\n[ref]: https://x\n\n[ref]",
            "# h\n\n: def\n\nAfter",
            "- item\n\n: def\n\nAfter",
            "> quote\n\n: def\n\nAfter",
            "```\ncode\n```\n\n: def\n\nAfter",
        ] {
            let expected = renderer.render_markdown(markdown);
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(output, expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_ordered_lists_keep_numbering_across_lazy_continuations() {
        let renderer = TerminalRenderer::new();
        assert_eq!(
            strip_ansi(&renderer.render_markdown("1. a\ncontinuation\n\n1. b\n")),
            "1. a\ncontinuation\n\n2. b"
        );
        for markdown in [
            "1. a\ncontinuation\n\n1. b\n",
            "1. first\nwrapped\nline\n\n1. second\n\nAfter\n",
            "2. a\nlazy\n\n1. b\n",
            "1. a\ncontinuation\n\n- b\n",
            "- a\nlazy\n\n1. b\n",
            "1. outer\n   - inner\nlazy\n\n1. next\n",
        ] {
            let expected = strip_ansi(&renderer.render_markdown(markdown));
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_indented_code_stays_intact_after_block_ending_lines() {
        let renderer = TerminalRenderer::new();
        for markdown in [
            "# h\n    code\n\n    more\n",
            "# h\n---\n    code\n\n    more\n",
            "---\n    code\n\n    more\n",
            "<!-- c -->\n    code\n\n    more\n",
            "Title\n=====\n    code\n\n    more\n",
            "<!-- c -->\n</script>\n```\n````\n    - c\n",
            "    <div>\n<br>\n~~~\n~~~\n# h\n",
        ] {
            let expected = strip_ansi(&renderer.render_markdown(markdown));
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_indented_code_after_blockquote_lines_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        assert_eq!(
            strip_ansi(&renderer.render_markdown(">\n    code\n\n    more\n")),
            "╭─ text\ncode\n\nmore\n╰─"
        );
        for markdown in [
            ">\n    code\n\n    more\n",
            "> # h\n    code\n\n    more\n",
            "> ---\n    code\n\n    more\n",
            "> ```\n> ```\n    code\n\n    more\n",
            "> ```\n> code\n> ```\n    code\n\n    more\n",
            "> - a\n    code\n\n    more\n",
            "> > nested\n    code\n\n    more\n",
        ] {
            let expected = renderer.render_markdown(markdown);
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(output, expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_definition_list_fenced_blocks_match_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        for markdown in [
            "Term\n: def\n\n  ```\n  code\n  ```\n    after\n",
            "Term\n\n: def\n\n  ```\n  code\n  ```\n    after\n",
            "Term\n: def\n\n  ```\n  code\n  ```\n\n    after\n",
            "Term\n: def\n\n  ```\n  code\n  ```\n    after\n\nNext\n",
            "Term\n: ```\n  code\n  ```\n\n```\ncode\n```\n",
            "Term\n: ```\n  code\n\n  more\n  ```\n```\ncode\n```\n",
        ] {
            let expected = strip_ansi(&renderer.render_markdown(markdown));
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_list_fence_followed_by_labeled_and_indented_fences_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        for markdown in [
            "- ```\n  code\n  ```\n\n```rust\nfn main() {}\n```\n\n  ```\n  code\n  ```\n",
            "Term\n: ```\n  code\n  ```\n\n```rust\nfn main() {}\n```\n\n  ```\n  code\n  ```\n",
        ] {
            let expected = strip_ansi(&renderer.render_markdown(markdown));
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_list_item_fenced_blocks_match_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        for markdown in [
            "- ```\n  code\n  ```\n\n```\ncode\n```\n",
            "- ```\n  code\n  ```\n```\ncode\n```\n",
            "1. ```\n   code\n   ```\n\n```\ncode\n```\n",
            "  - ```\n    code\n    ```\n\n```\ncode\n```\n",
            "- ```rust\n  fn main() {}\n  ```\n\n```\ncode\n```\n",
            "- ```\n  code\n```\n\nafter\n",
        ] {
            let expected = strip_ansi(&renderer.render_markdown(markdown));
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_empty_blocks_do_not_extend_definition_lists() {
        let renderer = TerminalRenderer::new();
        assert_eq!(
            strip_ansi(&renderer.render_markdown("a\n\n<!-- c -->\n\n: def\n")),
            "a\n\n: def"
        );
        assert_eq!(
            strip_ansi(&renderer.render_markdown("a\n\n> \n\n: def\n")),
            "a\n\n: def"
        );
        for markdown in [
            "a\n\n<!-- c -->\n\n: def\n",
            "a\n\n<!-- c -->\n\n: def\n\nAfter\n",
            "a\n\n> \n\n: def\n",
            "Term\n\n<!-- c -->\n\n: def\n",
            "a\n\n<!--\nhidden\n\nstill hidden\n-->\n\n: def\n",
            "Term\n: def\n\nAfter\n",
        ] {
            let expected = strip_ansi(&renderer.render_markdown(markdown));
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_blockquote_lazy_continuations_do_not_start_html_blocks() {
        let renderer = TerminalRenderer::new();
        for markdown in [
            "> quote\n<custom>\n```text\nfirst\n\nsecond\n```\n",
            "> quote\n</pre>\n```text\nfirst\n\nsecond\n```\n",
            "> - item\n<custom>\n```text\nfirst\n\nsecond\n```\n",
            "> > nested\n<custom>\n```text\nfirst\n\nsecond\n```\n",
            "> # heading\n<custom>\n```text\nfirst\n\nsecond\n```\n",
            "> ---\n<custom>\n```text\nfirst\n\nsecond\n```\n",
            ">\n<custom>\n```text\nfirst\n\nsecond\n```\n",
        ] {
            let expected = strip_ansi(&renderer.render_markdown(markdown));
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_metadata_blocks_match_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        for markdown in [
            "---\ntitle: x\n\nfoo: bar\n---\n\nbody\n",
            "---\ntitle: x\n---\n\nbody\n",
            "---\ntitle: x\n...\n\nbody\n",
            "before\n\n---\ntitle: x\n\nfoo: bar\n---\n\nafter\n",
            "+++\ntitle = \"x\"\n\nfoo = \"y\"\n+++\n\nbody\n",
            "---\ntitle: x\n\nfoo: bar\n---\n",
        ] {
            let expected = strip_ansi(&renderer.render_markdown(markdown));
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_html_blocks_end_with_list_containers() {
        let renderer = TerminalRenderer::new();
        for markdown in [
            "- a\n\n  <div>\n  </div>\n<!--\n\nhidden\n-->\n",
            "- a\n\n  <div>\n  x\n  </div>\n<!--\n\nhidden\n-->\n\nAfter\n",
            "- a\n\n  <div>\n  </div>\n<pre>\n**bold**\n\n*italic*\n</pre>\n",
        ] {
            let expected = strip_ansi(&renderer.render_markdown(markdown));
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_display_math_blocks_match_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        for markdown in [
            "$$\na\n$$\n\nb\n",
            "$$\na + b\nc\n$$\n\nAfter\n",
            "$$\na\n$$\n\n# heading\n",
            "> $$\na\n$$\n\nb\n",
            "$$\r\na\r\n$$\r\n\r\nb\r\n",
            "$$\n  the x\n$$\n\nb\n",
        ] {
            let expected = strip_ansi(&renderer.render_markdown(markdown));
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_empty_footnote_definition_indented_code_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        for markdown in [
            "[^1]:\n    cont\n\n    more\n",
            "para\n[^1]:\n    cont\n\n    more\n",
            "> quote\n[^1]:\n    cont\n\n    more\n",
            "[^1]: \n    cont\n\n    more\n",
            "[^1]:\n    cont\n\n    - item\n\n    more\n",
        ] {
            let expected = strip_ansi(&renderer.render_markdown(markdown));
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_chunks_preserve_trailing_whitespace_before_following_blocks() {
        let renderer = TerminalRenderer::new();
        for markdown in [
            "  <!-- c -->\n\n> lazy continuation\n",
            "<div>\n> \n\nafter\n",
            "a $$\na $$\n\nafter\n",
            "$$\na $$\n\nafter\n",
            "</div>\nline  \n\nafter\n",
            "<div>\n> \n\n",
        ] {
            let expected = strip_ansi(&renderer.render_markdown(markdown));
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_forward_link_reference_definitions_match_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        for markdown in [
            "See [ref].\n\n[ref]: https://example.com\n",
            "See [ref].\n\n[ref]: https://example.com\n\nSee [ref].\n",
            "Before.\n\nSee [ref].\n\n[ref]: https://example.com\n\nAfter [ref].\n",
            "- item\n\nList item [ref].\n\n[ref]: https://example.com\n",
            "> quote\n\nQuoted [ref].\n\n[ref]: https://example.com\n",
            "See [the docs][ref].\n\n[ref]: https://example.com\n",
            "![alt][ref]\n\n[ref]: https://example.com/image.png\n",
            "See [ref][] and [ref].\n\n[ref]: https://example.com \"Guide\"\n",
            "[ref]: https://example.com\n\nSee [ref].\n\n[ref]: https://other.example\n",
            "```\ncode [ref]\n```\n\nSee [ref].\n\n[ref]: https://example.com\n",
            "Use [missing] here.\n\nAfter\n",
        ] {
            let expected = renderer.render_markdown(markdown);
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(output, expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_non_ascii_whitespace_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        for markdown in [
            "a\n\u{00A0}\nb\n",
            "a\n\u{2003}\nb\n",
            "a\n\u{3000}\nb\n",
            "a\n\u{00A0}\n- b\n",
            "a\n\n\u{00A0}\n\nb\n",
            "# h\n\u{00A0}\n    code\n\n    more\n",
            "> a\n\u{00A0}\n    code\n\n    more\n",
            "\u{00A0}\n\nAfter\n",
        ] {
            let expected = renderer.render_markdown(markdown);
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(output, expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_raw_html_end_tags_match_one_shot_case_sensitivity() {
        let renderer = TerminalRenderer::new();
        for markdown in [
            "<script>\na\n</SCRIPT>\n\n**bold**\n\n</script>\nAfter\n",
            "<pre>\na\n</PRE>\n\n**bold**\n\n</pre>\nAfter\n",
            "<style>\na\n</Style>\n\n**bold**\n\n</style>\nAfter\n",
            "<textarea>\na\n</TEXTAREA>\n\n**bold**\n\n</textarea>\nAfter\n",
        ] {
            let expected = renderer.render_markdown(markdown);
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(output, expected, "markdown: {markdown:?}");
            assert!(
                strip_ansi(&output).contains("**bold**"),
                "markdown: {markdown:?}"
            );
        }
    }

    #[test]
    fn streamed_incremental_output_resumes_after_unresolved_brackets() {
        let renderer = TerminalRenderer::new();
        for markdown in [
            "Use a[0] as an index.\n\nNext paragraph.\n\nFinal paragraph.\n",
            "Status: [WIP]\n\nNext paragraph.\n\nFinal paragraph.\n",
            "Items [1] and [2].\n\nNext paragraph.\n\nFinal paragraph.\n",
            "Intro.\n\nUse a[0] here.\n\nNext paragraph.\n\nFinal paragraph.\n",
        ] {
            let expected = renderer.render_markdown(markdown);
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            // The trailing blank line closes the final paragraph at a stream
            // safe boundary before the caller flushes the stream.
            let streamed = format!("{markdown}\n");
            for chunk in streamed.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            for paragraph in ["Next paragraph.", "Final paragraph."] {
                assert!(
                    output.contains(paragraph),
                    "streaming stalled on {paragraph:?} until flush for markdown: {markdown:?}"
                );
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(output, expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_unresolved_brackets_release_at_definition_or_size_limit() {
        let renderer = TerminalRenderer::new();
        // A definition releases the deferred buffer before the caller flushes.
        let markdown =
            "Use a[0] as an index.\n\nNext paragraph.\n\n[0]: /url\n\nFinal paragraph.\n";
        let expected = renderer.render_markdown(markdown);
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        assert!(
            output.contains("Next paragraph."),
            "a later definition must release the deferred buffer before flush"
        );
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(output, expected, "markdown: {markdown:?}");

        // The size limit releases the buffer even when no definition arrives.
        let mut markdown = String::from("Use a[0] as an index.\n");
        while markdown.len() <= MAX_DEFERRED_BYTES {
            markdown.push_str("paragraph text\n\n");
        }
        let expected = renderer.render_markdown(&markdown);
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        assert!(
            !strip_ansi(&output).trim().is_empty(),
            "unresolved bracket must not defer output past {MAX_DEFERRED_BYTES} bytes"
        );
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(output, expected, "markdown: {markdown:?}");
    }

    #[test]
    fn streamed_forward_reference_in_blockquote_before_definition_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        // Variants where the definition arrives while the deferral is still
        // pending resolve before safe-boundary release. Variants with an
        // intervening list/blockquote block trigger release first and keep
        // main's streamed behavior.
        for markdown in [
            "> [ref]\n\npara\n\n[ref]: /url\n",
            "> [ref]\n\npara\n\n[ref]: /url \"t\"\n\nAfter\n",
        ] {
            let expected = strip_ansi(&renderer.render_markdown(markdown));
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_list_fences_end_when_list_container_ends() {
        let renderer = TerminalRenderer::new();
        for markdown in [
            "- ```\nfoo\n  ```\na\n",
            "- ```\nfoo\n  ```\na\n\nb\n",
            "1. ```\nx\n   ```\ny\n",
            "- ```\n[^1]\n  ```\n$$\na\n</custom>\n",
            "- [ ] task\n***\n  ```\ncode\n# heading\n\nmore\n",
        ] {
            let expected = renderer.render_markdown(markdown);
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(output, expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_html_blocks_end_list_containers() {
        let renderer = TerminalRenderer::new();
        for markdown in [
            "- item\n<!-- note -->\n  ```\nfirst\n\nsecond\n  ```\n",
            "- item\n<!--\nnote\n-->\n  ```\nfirst\n\nsecond\n  ```\n",
        ] {
            let expected = renderer.render_markdown(markdown);
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(output, expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_multiline_link_reference_definitions_match_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        for markdown in [
            "See [ref].\n\n[ref]:\n  https://example.com\n",
            "See [docs][ref].\n\n[ref]:\n  https://example.com\n",
            "See [docs][ref].\n\n[ref]:\n  https://example.com\n  \"Title\"\n\nAfter\n",
            "See [ref].\n\n[ref]: https://example.com\n  \"Title\"\n",
            "See [ref].\n\n[ref]:\n  https://example.com\nAfter\n",
            "See [REF].\n\n[ref]:\n  https://example.com\n",
        ] {
            let expected = renderer.render_markdown(markdown);
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(output, expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_definition_list_fence_ends_with_definition_container() {
        let renderer = TerminalRenderer::new();
        for markdown in ["Term\n: def\n  ```\n***\n  ```\n---\n"] {
            let expected = strip_ansi(&renderer.render_markdown(markdown));
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_html_blocks_in_definition_lists_end_with_container() {
        let renderer = TerminalRenderer::new();
        for markdown in [
            "Term\n: text\n  <div>\n  x\n```\ncode\n\n- item\n",
            "Term\n: <div>\n  x\n  </div>\n1. one\n\n2. two\n1. one\n2. two\n",
        ] {
            let expected = renderer.render_markdown(markdown);
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(output, expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_indented_code_stays_intact_after_blockquote_blocks() {
        let renderer = TerminalRenderer::new();
        for markdown in [
            "> </pre>\n> > code\n    code\n\n    more\n",
            "> <div>\n> code\n    code\n\n    more\n",
            "> <custom>\n> code\n    code\n\n    more\n",
            "> ```\n> code\n    code\n\n    more\n",
            "> ~~~\n> code\n    code\n\n    more\n",
            "> <!-- x\n> y\n    code\n\n    more\n",
            "> <!-- x\n> -->\n    code\n\n    more\n",
            "> <?p\n> y\n    code\n\n    more\n",
            "> <script>\n> x\n    code\n\n    more\n",
            "> > ```\n> > code\n    code\n\n    more\n",
            "> > </pre>\n> > code\n    code\n\n    more\n",
        ] {
            let expected = strip_ansi(&renderer.render_markdown(markdown));
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_forward_link_reference_definition_continuations_match_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        for markdown in [
            "See [ref].\n\n[ref]: https://example.com\n    code\n",
            "See [ref].\n\n[ref]: https://example.com\n    code\n\n    more\n",
            "See [ref].\n\n[ref]: https://example.com\n    code\nmore\n\nAfter\n",
            "See [ref].\n\n[ref]: https://example.com\n\tcode\n",
            "See [ref].\n\n[ref]: https://example.com\n    code\n---\n",
        ] {
            let expected = strip_ansi(&renderer.render_markdown(markdown));
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_blockquote_table_followed_by_indented_code_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        for markdown in [
            "> | a |\n> |---|\n> | b |\n    code\n\n    more\n",
            "> > | a |\n> > |---|\n> > | b |\n    code\n\n    more\n",
            "> | a | b |\n> |:---|---:|\n> | 1 | 2 |\n    code\n\n    more\n",
            "> | a |\n> |---|\n> b\n    code\n\n    more\n",
        ] {
            let expected = strip_ansi(&renderer.render_markdown(markdown));
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_closing_fence_with_trailing_tab_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        for markdown in [
            "```\ncode\n```\t\nnext\n",
            "~~~rust\ncode\n~~~\t \nnext\n",
            "```\ncode\n```\t\n\n- item\n",
            "- item\n\n  ```\n  code\n  ```\t\n\nAfter\n",
            "> ```\n> code\n> ```\t\n\nAfter\n",
            "Term\n: ```\n  code\n  ```\t\n\nAfter\n",
            "```\ncode\n```   \n\nAfter\n",
        ] {
            let expected = strip_ansi(&renderer.render_markdown(markdown));
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_list_items_that_cannot_interrupt_paragraphs_match_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        for markdown in [
            "Intro\n2. second\n   ```\ncode\n\nafter\n",
            "Intro\n-\n   ```\ncode\n\nafter\n",
            "Intro\n2. second\n\n   ```\ncode\n\nafter\n",
            "Intro\n2. second\n   ```\ncode\n```\nafter\n",
            "  - nested\n2. two\n\n    code\n]]>\n?>\n   cont\n",
        ] {
            let expected = strip_ansi(&renderer.render_markdown(markdown));
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_table_followed_by_ordered_list_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        for markdown in [
            "| a | b |\n|---|---|\n10. a\n\n    code\r\n[l](u)\n",
            "| a |\n|---|\n2. a\n\n    code\n",
            "| a |\n|---|\n2. a\n\n2. a\n",
            "| a |\n|---|\n| b |\n2. a\n\n    code\n",
            "| a | b |\n|---|---|\n10. a\n\n    code\nnext\n",
        ] {
            let expected = strip_ansi(&renderer.render_markdown(markdown));
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_ordered_list_after_definition_list_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        for markdown in [
            "Title\n: def\n2. b\nb\n\n10. a\n",
            "===\n    more\n  : def\n2. b\n\n10. a\n",
            "Title\n: def\n2. b\nb\n\n10. a\n\nAfter\n",
        ] {
            let expected = strip_ansi(&renderer.render_markdown(markdown));
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_ordered_list_after_quoted_definition_list_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "> ===\n    more\n  : def\n2. b\n\n10. a\n";
        let expected = "\u{2502} ===\n\u{2502} more\n\u{2502} : def\n\n2. b\n\n3. a";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            expected,
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_indented_footnote_definition_does_not_leak_across_chunks() {
        let renderer = TerminalRenderer::new();
        for markdown in [
            "[ref]: https://example.com\n    [^1]: note\n\nb\n",
            "[ref]: https://example.com\n    [^1]: note\n\nb\n\nMore [ref].\n",
            "Before.\n\n[ref]: https://example.com\n    [^1]: note\n\nAfter.\n",
        ] {
            let expected = strip_ansi(&renderer.render_markdown(markdown));
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_blockquote_lazy_list_after_quote_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        for markdown in [
            "> quote\n2. two\n\n    code\n",
            "> quote\nlazy\n2. two\n\n    code\n",
            "> - item\n>   cont\n2. two\n\n    code\n",
            "> quote\n2. two\n\n    code\n\nAfter\n",
        ] {
            let expected = strip_ansi(&renderer.render_markdown(markdown));
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_table_with_escaped_pipe_or_empty_header_cell_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        for markdown in [
            "| a\\|b | c |\n|---|---|\n2. a\n\n    code\n",
            "| a\\|b | c |\n|---|---|\n2. a\n\n    code\nAfter\n",
            "|| a |\n|---|---|\n2. a\n\n    code\n",
            "| | a |\n|---|---|\n2. a\n\n    code\n",
        ] {
            let expected = strip_ansi(&renderer.render_markdown(markdown));
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_forward_reference_after_thematic_break_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        for markdown in [
            "[ref]\n\n***\n   \n[ref]: /url\n",
            "[ref]\n\n***\n[ref]: /url\n",
            "[ref]\n\n---\n   \n[ref]: /url\n",
            "[ref]\n\n___\n\n[ref]: /url\n",
            "[ref]\n\n- - -\n\t\n[ref]: /url\n",
            "[ref]\n\n  ***  \n   \n[ref]: /url\n",
            "See [ref].\n\n***\n   \n[ref]: /url\n",
            "[ref]\n\n***\n   \n[ref]: /url\nAfter\n",
            "[ref]\n\n***\n   \n[ref]: /url\n\nAfter\n",
            "[ref]\n\n***\n   \nAfter\n",
        ] {
            let expected = strip_ansi(&renderer.render_markdown(markdown));
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_metadata_block_after_blockquote_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        for markdown in [
            "> |---|---|\n---\n        deeper\n---\n   \n> cont\n",
            "> |---|---|\n---\n        deeper\n---\n> cont\n",
            "> |---|---|\n---\n        deeper\n---\n\n> cont\n",
            "> q\n---\n    deeper\n---\n   \n> cont\n",
            "> q\n---\n  deeper\n---\n   \n> cont\n",
            "> q\n---\n        deeper\n---\n   \nonce\n",
            "---\n        deeper\n---\n   \n> cont\n",
        ] {
            let expected = strip_ansi(&renderer.render_markdown(markdown));
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_forward_reference_with_indented_continuation_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        for markdown in [
            "[ref]\n\n  cont\n   \n[ref]: /url \"t\"\n",
            "[ref]\n\n  cont\n   \n[ref]: /url\n",
            "[ref]\n\n  cont\n[ref]: /url \"t\"\n",
            "[ref]\n\ncont\n   \n[ref]: /url \"t\"\n",
            "[ref]\n\n  cont\n\n[ref]: /url \"t\"\n",
            "[ref]\n\n cont\n   \n[ref]: /url \"t\"\n",
            "See [ref].\n\n  cont\n   \n[ref]: /url \"t\"\n",
            "[ref]\n\n  cont\n   \n[ref]: /url \"t\"\nAfter\n",
            "[ref]\n\n  cont\n   \n[ref]: /url \"t\"\n\nAfter\n",
        ] {
            let expected = strip_ansi(&renderer.render_markdown(markdown));
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_fences_after_colon_paragraphs_match_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        for markdown in [
            ": def\n  ```\ncode\n\npara\n",
            ": def\n  ```\ncode\n\npara\n  ```\nafter\n",
            ": def\n  ```\ncode\n\n    indented\n",
            "# heading\n\n: note\n  ```\ncode\n\n<div>\n",
            "- item\n\n: note\n  ```\ncode\n\npara\n",
        ] {
            let expected = strip_ansi(&renderer.render_markdown(markdown));
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_blockquote_reference_definition_tab_line_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let reproducer = "> [ref]: /url\n\t\n> | a | b |\n";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(reproducer)),
            "│ | a | b |"
        );
        for markdown in [
            reproducer,
            "> [ref]: /url\n\t\n> text\n",
            "> [ref]: /url\n \t \n> | a | b |\n",
            "> [ref]: /url\n    \n> x\n",
            "> [ref]: /url\n\t\n\n> x\n",
            "> [ref]: /url\n\t\n> x\n\nAfter\n",
            "> [ref]: /url\n\t\n\t\n> x\n",
            "[ref]: /url\n\t\nx\n",
            "[ref]: /url\n\t\n\nx\n",
            ">> [ref]: /url\n\t\n>> x\n",
            "> [ref]: /url\n\n> | a | b |\n",
        ] {
            let expected = strip_ansi(&renderer.render_markdown(markdown));
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_list_reference_definition_tab_line_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let reproducer = "- \n[ref]: /url\n\t\n</p>\n";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(reproducer)),
            "• \n\n</p>"
        );
        for markdown in [
            reproducer,
            "- \n[ref]: /url\n\t\n",
            "- \n[ref]: /url\n\t\nx\n",
            "- \n[ref]: /url\n\t\n\nx\n",
            "- \n[ref]: /url\n\t\n\n\nx\n",
            "- \n[ref]: /url\n\t\n\n</p>\n",
            "- \n[ref]: /url\n\t \n\t\n</p>\n",
            "- item\n[ref]: /url\n\t\n</p>\n",
            "- \n[ref]: /url\n    \n</p>\n",
            "- \n\n[ref]: /url\n\t\n</p>\n",
            "1. \n[ref]: /url\n\t\n</p>\n",
            "> - \n> [ref]: /url\n\t\n> </p>\n",
            "- \n[ref]: /url\n\t\n- after\n",
            "- \n[ref]: /url\n\t\n    code\n",
        ] {
            let expected = strip_ansi(&renderer.render_markdown(markdown));
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_reference_like_line_after_fenced_continuation_is_literal_text_matches_one_shot_rendering(
    ) {
        let renderer = TerminalRenderer::new();
        let markdown = " 1) # h\n\t1. - ```\n    ```# h\n\t ```x<!--\n      ```\n    text\n [z]: /l\n\t\t1. # h\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
    }

    #[test]
    fn streamed_forward_reference_after_definition_continuation_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let reproducer = ": def\n    [ref]: /url\n \n \n- \n[ref]: /url \"t\"\n";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(reproducer)),
            ": def\n[ref](/url): /url\n\n•"
        );
        for markdown in [
            reproducer,
            ": def\n    [ref]: /url\n \n \n- \n[ref]: /url\n",
            ": def\n    [ref]: /url\n \n- \n[ref]: /url \"t\"\n",
            ": def\n    [ref]: /url\n- \n[ref]: /url \"t\"\n",
            ": def\n    [ref]: /url\n \n \n- \n[ref]: /url \"t\"\nAfter\n",
            ": def\n    [ref]: /url\n \n \n- \n[ref]: /url \"t\"\n\nAfter\n",
            ": def\n    [ref]: /url\n \n \n1. \n[ref]: /url \"t\"\n",
            ": def\n    [ref]: /url\n\t\n\t\n- \n[ref]: /url \"t\"\n",
            ": def\n    [ref]: /url\n \n \n- \n[ref]: /url \"t\"\n    code\n",
        ] {
            let expected = strip_ansi(&renderer.render_markdown(markdown));
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_fence_in_list_item_with_unindented_content_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let reproducer = "- \nlabel\n   ```\n</div>\n \n  : more\n";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(reproducer)),
            "• \n\nlabel\n\n╭─ code\n</div>\n\n: more\n╰─"
        );
        for markdown in [
            reproducer,
            "- \nlabel\n   ```\n</div>\n  : more\n",
            "- \nlabel\n   ```\n</div>\n \n  : more\n```\n",
            "- \nlabel\n   ```\n</div>\n\n  : more\n",
            "- \nlabel\n   ```\n</div>\n \n\n  : more\n",
            "- item\n  ```\n</div>\n \n  : more\n",
            "- \nlabel\n   ```\n</div>\n \n  after\n",
            "1. \nlabel\n   ```\n</div>\n \n  : more\n",
            "- \nlabel\n   ~~~\n</div>\n \n  : more\n",
        ] {
            let expected = strip_ansi(&renderer.render_markdown(markdown));
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_reference_definition_before_definition_list_fence_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let reproducer = "[ref]: /url \"t\"\n: term\n  ~~~\n[ref]: /url\n\n<script>\n";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(reproducer)),
            ": term\n\n╭─ code\n[ref]: /url\n\n<script>\n╰─"
        );
        for markdown in [
            reproducer,
            "[ref]: /url \"t\"\n: term\n  ~~~\n[ref]: /url\n\n",
            "[ref]: /url \"t\"\n: term\n  ~~~\n[ref]: /url\n",
            "[ref]: /url \"t\"\n: term\n  ~~~\n\n<script>\n",
            "[ref]: /url \"t\"\n: term\n  ~~~\n<script>\n",
            ": term\n  ~~~\n[ref]: /url\n\n<script>\n",
            "[ref]:\n  https://example.com\n: term\n  ~~~\n[ref]: /url\n\n<script>\n",
            "[ref]: https://example.com\n  \"Title\"\n: term\n  ~~~\n[ref]: /url\n\n<script>\n",
            "[ref]: /url\n\n: term\n  ~~~\n[ref]: /url\n\n<script>\n",
        ] {
            let expected = strip_ansi(&renderer.render_markdown(markdown));
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_fence_after_ordered_list_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let reproducer = "   1. nested\n2) two\n   \n   ```\n: \n";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(reproducer)),
            "1. nested\n\n2. two\n\n╭─ code\n╰─\n\n:"
        );
        for markdown in [
            reproducer,
            "   1. nested\n2) two\n   \n   ```\n",
            "   1. nested\n2. two\n   \n   ```\n: \n",
            "1. nested\n2) two\n\n```\n: \n",
            "   1. nested\n2) two\n   \n   ```\n: \n```\n",
            "   1. nested\n2) two\n   \n   ```text\n: \n",
        ] {
            let expected = strip_ansi(&renderer.render_markdown(markdown));
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_fence_after_thematic_break_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let reproducer = "- - -\n   ```\n> para\n\n[ref]\n";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(reproducer)),
            "---\n\n╭─ code\n> para\n\n[ref]\n╰─"
        );
        for markdown in [
            reproducer,
            "- - -\n   ```\n> para\n\n[ref]",
            "***\n   ```\n> para\n\n[ref]\n",
            "___\n   ```\n> para\n\n[ref]\n",
            "- - -\n```\n> para\n\n[ref]\n",
            "- - -\n   ~~~\n> para\n\n[ref]\n",
            "- - -\n   ```\n> para\n\n[ref]\n```\n",
            "- - -\n   ```\n> para\n\n[ref]\n\nAfter\n",
        ] {
            let expected = strip_ansi(&renderer.render_markdown(markdown));
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_html_block_after_empty_list_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let reproducer = "- \n</pre>\n   ```\n  ```\na\tb\n";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(reproducer)),
            "• \n\n</pre>\n   ```\n  ```\na\tb"
        );
        for markdown in [
            reproducer,
            "- \n</pre>\n   ```\n  ```\n",
            "- \n</pre>\n   ```\n  ```\na\tb\n\nAfter\n",
            "- \n</pre>\n```\n```\na\tb\n",
            "- \n</pre>\n   ~~~\n  ~~~\na\tb\n",
            "1. \n</pre>\n   ```\n  ```\na\tb\n",
            "- \n<span>\n   ```\n  ```\na\tb\n",
            "- \n</custom>\n   ```\n  ```\na\tb\n",
            "> - \n> </pre>\n>    ```\n>   ```\n> a\tb\n",
        ] {
            let expected = strip_ansi(&renderer.render_markdown(markdown));
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_forward_reference_before_tilde_fence_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let reproducer = "[ref] text\n \n  ~~~\n~~~\n[ref]: /url\n";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(reproducer)),
            "[ref](/url) text\n\n╭─ code\n╰─"
        );
        for markdown in [
            reproducer,
            "[ref] text\n \n  ```\n```\n[ref]: /url\n",
            "[ref] text\n\n  ~~~\n~~~\n[ref]: /url\n",
            "[ref] text\n \n  ~~~\ncode\n~~~\n[ref]: /url\n",
            "[ref] text\n \n  ~~~rust\ncode\n~~~\n[ref]: /url\n",
            "[ref] text\n \n  ~~~\n~~~\n\n[ref]: /url\n",
            "[ref] text\n \n  ~~~\n~~~\n[ref]: /url",
            "[ref] text\n \n  ~~~\n~~~\nAfter\n\n[ref]: /url\n",
            "[ref] text\n \n  ~~~\n~~~\nAfter\n",
        ] {
            let expected = strip_ansi(&renderer.render_markdown(markdown));
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_forward_reference_after_blockquote_and_fence_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let reproducer = "[ref]\n  \n  > q\n``` js\n````\n[ref]: /url \"t\"\n";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(reproducer)),
            "[ref](/url)\n\n│ q\n\n╭─ js\n╰─"
        );
        for markdown in [
            reproducer,
            "[ref]\n\n> q\n``` js\n````\n[ref]: /url \"t\"\n",
            "[ref]\n  \n  > q\n\n``` js\n````\n[ref]: /url \"t\"\n",
            "[ref]\n  \n  > q\n``` js\ncode\n````\n[ref]: /url \"t\"\n",
            "[ref]\n  \n  > q\n~~~ js\n~~~~\n[ref]: /url\n",
            "[ref]\n  \n  > q\n``` js\n````\n[ref]: /url \"t\"\nAfter\n",
            "[ref]\n  \n  > q\n``` js\n````\n\n[ref]: /url \"t\"\n",
            "[ref]\n  \n  > a\n  > b\n``` js\n````\n[ref]: /url \"t\"\n",
            "[ref]\n  \n  > q\n``` js\n````\n[ref]: /url \"t\"",
            "[ref]\r\n  \r\n  > q\r\n``` js\r\n````\r\n[ref]: /url \"t\"\r\n",
        ] {
            let expected = strip_ansi(&renderer.render_markdown(markdown));
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_type_7_html_block_after_reference_definition_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let reproducer = "  [ref]: /url\n</script>\n<script>\n \n: \n";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(reproducer)),
            "</script>\n\n<script>\n \n:"
        );
        for markdown in [
            reproducer,
            "[ref]: /url\n</script>\n<script>\n \n: \n",
            "  [ref]: /url\n</script>\n<script>\n \n",
            "  [ref]: /url\n</script>\n<script>\n: \n",
            "  [ref]: /url\n</pre>\n<pre>\n \n: \n",
            "  [ref]: /url\n</style>\n<style>\n \n: \n",
            "  [ref]: /url\n</textarea>\n<textarea>\n \n: \n",
            "  [ref]: /url\n</custom>\n<script>\n \n: \n",
            "  [ref]: /url\n<span>\n<script>\n \n: \n",
            "  [ref]:\n  /url\n</script>\n<script>\n \n: \n",
            "  [ref]: /url\n\n</script>\n<script>\n \n: \n",
        ] {
            let expected = strip_ansi(&renderer.render_markdown(markdown));
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_reference_after_indented_code_line_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let reproducer = "  code\n[ref]: /url\n  \n>\n\n> [ref]\n\n  [ref]: /url\n";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(reproducer)),
            "code\n[ref](/url): /url\n\n│ [ref](/url)"
        );
        for markdown in [
            reproducer,
            "  code\n[ref]: /url\n  \n>\n\n> [ref]\n\n  [ref]: /url",
            "  code\n[ref]: /url\n  \n>\n\n> [ref]\n\n  [ref]: /url\nAfter\n",
            "  code\n[ref]: /url\n  \n>\n\n> [ref]\n\n  [ref]: /url\n\nAfter\n",
            "code\n[ref]: /url\n  \n>\n\n> [ref]\n\n  [ref]: /url\n",
            "   code\n[ref]: /url\n  \n>\n\n> [ref]\n\n  [ref]: /url\n",
            "    code\n[ref]: /url\n  \n>\n\n> [ref]\n\n  [ref]: /url\n",
            "  code\n  [ref]: /url\n  \n>\n\n> [ref]\n\n  [ref]: /url\n",
            "  code\n   [ref]: /url\n  \n>\n\n> [ref]\n\n  [ref]: /url\n",
            "  code\n    [ref]: /url\n  \n>\n\n> [ref]\n\n  [ref]: /url\n",
            "  code\n[ref]: /url\n  \n>\n\n> [ref]\n\n[ref]: /url\n",
            "  code\n[ref]: /url\n  \n>\n\n> [ref]\n\n   [ref]: /url\n",
            "  code\n[ref]: /url\n  \n>\n\n> [ref]\n\n  [ref]: /url\r\n",
            "  code\n[ref]: /url\n\t\n>\n\n> [ref]\n\n  [ref]: /url\n",
            "  code\n[ref]: /url\n  \n>x\n\n> [ref]\n\n  [ref]: /url\n",
            "  code\n[ref]: /url\n  \n> x\n\n> [ref]\n\n  [ref]: /url\n",
            "  code\n[ref]: /url\n  \n- \n\n> [ref]\n\n  [ref]: /url\n",
            "  code\n[ref]: /url\n  \n# h\n\n> [ref]\n\n  [ref]: /url\n",
            "  code\n[ref]: /url\n  \n\n> [ref]\n\n  [ref]: /url\n",
            "  code\n[ref]: /url\n  \n>\n\n[ref]\n\n  [ref]: /url\n",
            "  code\n[ref]: /url\n  \n>\n\n  [ref]: /url\n",
            "  code\n[ref]: /url\n  \n\n  [ref]: /url\n",
            "  code\n[ref]: /url\n  \n>\n\n> [ref]\n[ref]: /url\n",
        ] {
            let expected = strip_ansi(&renderer.render_markdown(markdown));
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_nested_definition_fence_before_outer_fence_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let reproducer = "a\n: def\n  : more\n  ```\n````\n> | a | b |\n";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(reproducer)),
            "a\ndef\nmore\n\n╭─ code\n╰─\n\n╭─ code\n> | a | b |\n╰─"
        );
        for markdown in [
            reproducer,
            "a\n: def\n  ```\n````\n> | a | b |\n",
            "a\n: def\n  : more\n  ~~~\n~~~~\n> | a | b |\n",
            "a\n: def\n  : more\n    : nested\n    ```\n````\n> | a | b |\n",
            "a\n: def\n  : more\n  ```\n  ````\n> | a | b |\n",
            "a\n: def\n  : more\n  ```\n````\n> | a | b |\n````\n",
            "a\n: def\n  : more\n  ```\n````\n> x\n",
        ] {
            let expected = strip_ansi(&renderer.render_markdown(markdown));
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_nested_list_fence_with_tab_line_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let reproducer = "2) two\n  - nested\n   ```\n: \n \na\tb\n";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(reproducer)),
            "2. two\n\n• nested\n\n╭─ code\n: \n\na\tb\n╰─"
        );
        for markdown in [
            reproducer,
            "2) two\n  - nested\n   ```\n: \n \na b\n",
            "2. two\n  - nested\n   ```\n: \n \na\tb\n",
            "1. two\n  - nested\n   ```\n: \n \na\tb\n",
            "2) two\n  - nested\n   ```\ncode\n\nafter\n",
            "2) two\n  - nested\n   ```\ncode\n \nafter\n",
            "2) two\n  - nested\n   ```\n: \na\tb\n",
            "2) two\n  - nested\n   ```\ncode\n```\nafter\n",
            "2) two\n  - nested\n   ~~~\n: \n \na\tb\n",
            "- two\n  - nested\n   ```\n: \n \na\tb\n",
            "2) two\n  - nested\n    ```\n: \n \na\tb\n",
        ] {
            let expected = strip_ansi(&renderer.render_markdown(markdown));
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_empty_list_item_before_fence_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let reproducer = "``` js\n  ```\n- \n   \n  ```\na\n   \ntext\\\n";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(reproducer)),
            "╭─ js\n╰─\n\n• \n\n╭─ code\na\n \ntext\\\n╰─"
        );
        for markdown in [
            reproducer,
            "- \n   \n  ```\na\n   \ntext\\\n",
            "- \n\n  ```\na\n   \ntext\\\n",
            "-\n   \n  ```\na\n   \ntext\\\n",
            "1. \n   \n  ```\na\n   \ntext\\\n",
            "- \n   \n  ```\na\n   \ntext\\\nAfter\n",
            "- \n   \n  ```\na\n   \n  ```\ntext\\\n",
            "- x\n   \n  ```\na\n   \ntext\\\n",
            "- \n   \n  foo\n",
            "- \n  ```\na\n",
        ] {
            let expected = strip_ansi(&renderer.render_markdown(markdown));
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_ordered_list_empty_item_after_whitespace_line_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let reproducer = "\n1.\n  \n1. one\n";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(reproducer)),
            "1. \n2. one"
        );
        for markdown in [
            reproducer,
            "1.\n  \n1. one\n",
            "1. \n  \n1. one\n",
            "1.\n\n1. one\n",
            "-\n  \n- one\n",
            "- \n  \n- one\n",
            "1.\n  \n  two\n",
            "1.\n  \n```\na\n```\n",
        ] {
            let expected = strip_ansi(&renderer.render_markdown(markdown));
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_indented_list_item_after_empty_item_whitespace_line_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let reproducer = "1.\n   \n   1. nested\n";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(reproducer)),
            "1. \n2. nested"
        );
        for markdown in [
            reproducer,
            "1.\n\n   1. nested\n",
            "1. \n   \n   1. nested\n",
            "1.\n   \n   1. nested\nAfter\n",
            "1.\n   \n   1. nested\n\nAfter\n",
            "1.\n   \n   1. nested\n   \n   2. second\n",
            "1.\n   \n   2. nested\n",
            "1.\n   \n 1. one\n",
            "1.\n   \n  1. near\n",
            " 1.\n   \n1. outer\n",
            " 1.\n   \n  1. two\n",
            "-\n  \n - one\n",
            "- \n  \n   - nested\n",
            "1.\n   1. \n      \n1. outer\n",
        ] {
            let expected = strip_ansi(&renderer.render_markdown(markdown));
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
        }

        let markdown = "1.\n   \n   1. nested\n\nAfter\n";
        let mut state = MarkdownStreamState::default();
        let mut pushed = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                pushed.push_str(&rendered);
            }
        }
        assert!(
            strip_ansi(&pushed).contains("nested"),
            "expected nested item to be emitted before flush; pushed: {:?}",
            strip_ansi(&pushed)
        );
    }

    #[test]
    fn streamed_metadata_reference_definition_before_definition_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let reproducer = "---\n[ref]: /url\n---\n[ref]: /url\n\n  : x\n";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(reproducer)),
            "[ref]: /url\n: x"
        );
        for markdown in [
            reproducer,
            "---\n[ref]: /url\n---\n\n  : x\n",
            "---\ntitle: y\n---\n[ref]: /url\n\n  : x\n",
            "---\ntitle: y\n---\n[ref]: /url\n\nbody\n",
            "---\ntitle: y\n---\n[a]: /a\n[b]: /b\n\n  : x\n",
            "---\n[ref]: /url\n---\n[ref]: /url \"t\"\n\n  : x\n",
            "---\n[ref]: /url\n---\n[ref]: /url\n  \"t\"\n\n  : x\n",
            "---\n[ref]: /url\n---\n[ref]: /url\n\n  : x\n\nafter\n",
            "---\n[ref]: /url\n...\n[ref]: /url\n\n  : x\n",
            "---\r\n[ref]: /url\r\n---\r\n[ref]: /url\r\n\r\n  : x\r\n",
            "---\ntitle: y\n---\n[ref]: /url\n\n- item\n",
            "---\ntitle: y\n---\n[ref]: /url\n\n# head\n",
        ] {
            let expected = strip_ansi(&renderer.render_markdown(markdown));
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_html_block_nested_fence_headers_match_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let reproducer = "</div>\n```rust\n   \n~~~\n~~~\n  ```\n";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(reproducer)),
            "</div>\n````rust\n\n╭─ code\n╰─\n\n╭─ code\n╰─"
        );
        for markdown in [
            reproducer,
            "```rust\n   \n~~~\n~~~\n  ```\n",
            "</div>\n```rust\n   \n~~~\n~~~\n  ```\nAfter\n",
            "<div>\n```rust\n   \n~~~\n~~~\n  ```\n",
            "</div>\n```rust\n   \n~~~\n~~~\n```\n",
            "</div>\n```rust\n   \n\n~~~\n~~~\n  ```\n",
            "</div>\n```rust\n   \n~~~~\n~~~~\n  ```\n",
        ] {
            let expected = strip_ansi(&renderer.render_markdown(markdown));
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_stray_nested_fence_in_container_does_not_stall_output() {
        let renderer = TerminalRenderer::new();
        // The second repro has no blank line after its final paragraph, so
        // `Fourth.` is emitted by flush as in main; every paragraph followed by
        // a block break must already be emitted by push.
        for (markdown, pushed_paragraphs) in [
            (
                "<div>\n```\n</div>\n\nNext paragraph.\n\nThird.\n\nFourth.\n\nFifth.\n",
                &["Next paragraph.", "Third.", "Fourth."][..],
            ),
            (
                "- ```\n  x\n\nNext paragraph.\n\nThird.\n\nFourth.\n",
                &["Next paragraph.", "Third."][..],
            ),
        ] {
            let expected = strip_ansi(&renderer.render_markdown(markdown));
            let mut state = MarkdownStreamState::default();
            let mut pushed = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    pushed.push_str(&rendered);
                }
            }
            let pushed_plain = strip_ansi(&pushed);
            for paragraph in pushed_paragraphs {
                assert!(
                    pushed_plain.contains(paragraph),
                    "expected {paragraph:?} to be emitted before flush for {markdown:?}; pushed: {pushed_plain:?}"
                );
            }
            let mut output = pushed;
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_definition_list_html_fence_after_container_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let reproducer = "+ plus\n  : more\n</script>\n  \n  ~~~\n1.\n";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(reproducer)),
            "• \nplus\nmore\n</script>\n\n╭─ code\n╰─\n\n1."
        );
        for markdown in [
            reproducer,
            "+ plus\n  : more\n</script>\n  \n  ~~~\n1.\n\n",
            "+ plus\n  : more\n</script>\n  \n  ~~~\n- one\n",
            "+ plus\n  : more\n</script>\n  \n  ~~~\nAfter\n",
            "- item\n  \n  ~~~\n1.\n",
            "- item\n\n  ~~~\n1.\n",
            "- item\n  ~~~\n1.\n",
            "+ plus\n  : more\n  \n  ~~~\n1.\n",
            "+ plus\n  : more\n</script>\n  \n  ```\n1.\n",
        ] {
            let expected = strip_ansi(&renderer.render_markdown(markdown));
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_footnote_definition_before_list_fence_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let reproducer = "1. item\n[^1]: note\n   ```\n  ~~~\n";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(reproducer)),
            "1. item\n\nnote\n\n╭─ code\n~~~\n╰─"
        );
        for markdown in [
            reproducer,
            "1. item\n[^1]: note\n   ```\n  ~~~",
            "1. item\n[^1]: note\n   ```\n  x\n",
            "1. item\n[^1]: note\n   ````\n  ~~~\n",
            "1. item\n[^1]: note\n   ```\n  ~~~\n\nAfter\n",
            "1. item\n[^1]: note\n\n   ```\n  ~~~\n",
            "1. item\n[^1]: note\n```\n  ~~~\n",
            "1. item\n[^1]: note\n    ```\n  ~~~\n",
            "- item\n[^1]: note\n   ```\n  ~~~\n",
            "para\n[^1]: note\n   ```\n  ~~~\n",
            "1. item\n[^1]: email@example.com\n   ```\n  ~~~\n",
            "1. item\n[^note]: **ordered**\n   ```\n  ~~~\n",
            "1. item\n[^1]:\n   ```\n  ~~~\n",
        ] {
            let expected = strip_ansi(&renderer.render_markdown(markdown));
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_empty_list_nested_item_before_fence_thematic_break_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let reproducer =
            "- \n\n  - nested\n  ```\n***\n<table>\n[^note]: **ordered**\n- [ ] task\n";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(reproducer)),
            "• \n• nested\n\n╭─ code\n***\n<table>\n[^note]: **ordered**\n- [ ] task\n╰─"
        );
        for markdown in [
            reproducer,
            "- \n\n  - nested\n  ```\n***\n<table>\n[^note]: **ordered**\n- [ ] task",
            "- \n\n  - nested\n  ```\n***\n",
            "- \n\n  - nested\n  ```\n***\nAfter\n",
            "- \n\n  - nested\n  ~~~\n***\n",
            "- \n\n  - nested\n  ```\n```\nAfter\n",
            "- \n  \n  - nested\n  ```\n***\n",
            "1.\n\n  1. nested\n  ```\n***\n",
        ] {
            let expected = strip_ansi(&renderer.render_markdown(markdown));
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_footnote_definition_indented_continuation_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let reproducer = "[^1]: email@example.com\n  : more\n\n\ttab\n";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(reproducer)),
            "email@example.com\nmore\n\ntab"
        );
        for markdown in [
            reproducer,
            "[^1]: email@example.com\n  : more\n\n    tab\n",
            "[^1]: email@example.com\n  : more\n\n\ttab",
            "[^1]: email@example.com\n  : more\n\n\ttab\n\nAfter\n",
            "[^1]: email@example.com\n  : more\n\n\ttab\n  : more\n",
            "[^1]: email@example.com\n  : more\n\n\tcode\n    more\n",
            "[^1]: email@example.com\r\n  : more\r\n\r\n\ttab\r\n",
            "Term\n  : more\n\n\ttab\n",
            "[^1]:\n  : more\n\n\ttab\n",
            "[^1]: email@example.com\n: more\n\n\ttab\n",
        ] {
            let expected = strip_ansi(&renderer.render_markdown(markdown));
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_ordered_list_after_container_fence_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let reproducer = "  > quote\n  - item\n2. item\n   ```\n    code\n1.\n\t```\ntext\n";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(reproducer)),
            "│ quote\n\n• item\n\n2. item\n\n╭─ code\n code\n╰─\n\n3. \n\n╭─ code\n╰─\n\ntext"
        );
        for markdown in [
            reproducer,
            "  > quote\n  - item\n2. item\n   ```\n    code\n1.\n\t```\ntext",
            "2. item\n   ```\n    code\n1.\n\t```\ntext\n",
            "1. item\n   ```\n    code\n1.\n\t```\ntext\n",
            "2. item\n   ```\n    code\n1. next\n\t```\ntext\n",
            "2. item\n   ```\n    code\n\n1.\n\t```\ntext\n",
            "2. item\n   ```\n    code\n   ```\n1.\n\t```\ntext\n",
            "2. item\n   ~~~\n    code\n1.\n\t~~~\ntext\n",
            "- item\n   ```\n    code\n- next\n\t```\ntext\n",
        ] {
            let expected = strip_ansi(&renderer.render_markdown(markdown));
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_empty_ordered_list_fence_after_footnote_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let reproducer = "> quote\n[^note]: **ordered**\n1. \n   ```\n[^1]:\n---\n\ttab\n";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(reproducer)),
            "│ quote\n\nordered\n1.\n\n╭─ code\n[^1]:\n---\n tab\n╰─"
        );
        for markdown in [
            reproducer,
            "> quote\n[^note]: **ordered**\n1. \n   ```\n[^1]:\n---\n\ttab",
            "[^note]: **ordered**\n1. \n   ```\n[^1]:\n---\n\ttab\n",
            "1. \n   ```\n[^1]:\n---\n\ttab\n",
            "> quote\n1. \n   ```\n[^1]:\n---\n\ttab\n",
            "> > quote\n[^note]: **ordered**\n1. \n   ```\n[^1]:\n---\n\ttab\n",
            "> quote\n[^note]: **ordered**\n2. \n   ```\n[^1]:\n---\n\ttab\n",
            "> quote\n[^note]: **ordered**\n1. \n   ~~~\n[^1]:\n---\n\ttab\n",
            "> quote\n[^1]:\n1. \n   ```\n[^1]:\n---\n\ttab\n",
            "> quote\n[^note]: **ordered**\n1. \n   ```\n[^1]:\n---\n\ttab\nAfter\n",
        ] {
            let expected = strip_ansi(&renderer.render_markdown(markdown));
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_list_fence_after_paragraph_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let reproducer =
            "para\n- [ ] task\n\t```\n   ~~~\n[^note]: **ordered**\n   ~~~\n2. item\n\t```\n";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(reproducer)),
            "para\n\n• [ ] task\n\n╭─ code\n~~~\n╰─\n\nordered\n\n╭─ code\n2. item\n ````\n╰─"
        );
        for markdown in [
            reproducer,
            "para\n- [ ] task\n\t```\n   ~~~\n[^note]: **ordered**\n   ~~~\n2. item\n\t```",
            "para\n- [ ] task\n\t```\n   ~~~\n[^note]: **ordered**\n   ~~~\n2. item\n\t```\n\n",
            "para\n- [ ] task\n\t```\n   ~~~\n[^note]: **ordered**\n   ~~~\n2. item\n\t```\nAfter\n",
            "para\n- task\n\t```\n   ~~~\n[^note]: **ordered**\n   ~~~\n2. item\n\t```\n",
            "para\n- [ ] task\n\t```\n   ~~~\n[^note]: **ordered**\n   ~~~\n2. item\n\t```\n\nAfter\n",
        ] {
            let expected = strip_ansi(&renderer.render_markdown(markdown));
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_container_fence_nested_rewrite_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let reproducer = "1. item\n- \n   ~~~\n1. item\n   ```\npara\n  ```\n   ~~~\n";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(reproducer)),
            "1. item\n\n• \n\n╭─ code\n╰─\n\n1. item\n\n╭─ code\n╰─\n\npara\n\n╭─ code\n ~~~~\n╰─"
        );
        for markdown in [
            reproducer,
            "1. item\n- \n   ~~~\n1. item\n   ```\npara\n  ```\n   ~~~",
            "1. item\n- \n   ~~~\n1. item\n   ```\npara\n  ```\n   ~~~\nAfter\n",
            "1. item\n- \n   ~~~\n1. item\n   ```\npara\n  ```\n   ~~~\n\nAfter\n",
            "1. item\n- \n   ~~~\n1. item\n   ```\npara\n\n  ```\n   ~~~\n",
            "1. item\n- \n   ~~~\n2. item\n   ```\npara\n  ```\n   ~~~\n",
            "1. item\n- \n   ~~~\n1. next\n   ```\npara\n  ```\n   ~~~\n",
            "1. item\n- x\n   ~~~\n1. item\n   ```\npara\n  ```\n   ~~~\n",
            "1. item\n* \n   ~~~\n1. item\n   ```\npara\n  ```\n   ~~~\n",
            "1. item\n- \n   ```\n1. item\n   ~~~\npara\n  ~~~\n   ```\n",
            "2. item\n- \n   ~~~\n2. item\n   ```\npara\n  ```\n   ~~~\n",
            "1. item\n- \n   ~~~\n1. item\n   ```\ntext\n  ```\n   ~~~\n",
            "1. item\n- \n  ~~~\n1. item\n   ```\npara\n  ```\n  ~~~\n",
        ] {
            let expected = strip_ansi(&renderer.render_markdown(markdown));
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_list_quote_lazy_continuation_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let reproducer = "- [ ] task\n  > quote\ntext\n\n  ```\n";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(reproducer)),
            "• [ ] task\n\n│ quote\n│ text\n\n╭─ code\n╰─"
        );
        for markdown in [
            reproducer,
            "- [ ] task\n  > quote\ntext\n\n  ```",
            "- [ ] task\n  > quote\ntext\n\n  ```\nAfter\n",
            "- task\n  > quote\ntext\n\n  ```\n",
            "- [ ] task\n  > quote\ntext\n\n  x\n",
            "- [ ] task\n  > quote\ntext\n\n",
            "- [ ] task\n  > quote\ntext\n\n  ```\nline\n",
            "- [ ] task\n  > quote\ntext\n\n  > more\n",
            "1. task\n   > quote\ntext\n\n   ```\n",
            "  - task\n    > quote\ntext\n\n    ```\n",
            "- task\n  > quote\nlazy\nmore\n\n  ```\n",
            "- task\n  > > quote\ntext\n\n  ```\n",
            "- task\n  > quote\ntext\n\n  - nested\n",
            "- task\n  > quote\ntext\n\nplain\n",
            "- task\n  > quote\ntext\n\n  ```\n  line\n  ```\n",
        ] {
            let expected = strip_ansi(&renderer.render_markdown(markdown));
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_definition_continuation_after_code_block_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let reproducer = "  text\n- [ ] task\n  ~~~\ntext\n  : more\n    ```\n  : more\n";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(reproducer)),
            "text\n\n• [ ] task\n\n╭─ code\n╰─\n\ntext\nmore\n\n╭─ code\n╰─\n\nmore"
        );
        for markdown in [
            reproducer,
            "  text\n- [ ] task\n  ~~~\ntext\n  : more\n    ```\n: more\n",
            "  text\n- [ ] task\n  ~~~\ntext\n  : more\n    ```\n    : more\n",
            "  text\n- [ ] task\n  ~~~\ntext\n  : more\n    ```\n  : more\nAfter\n",
            "  text\n- [ ] task\n  ```\ntext\n  : more\n    ~~~\n  : more\n",
            "  text\n- [ ] task\n  ~~~\ntext\n  : more\n    ```\n  : more\n  : last\n",
            "text\n  : more\n    ```\n  : more\n",
            "text\n  : more\n  ```\n  : more\n",
            "  text\n- [ ] task\n  ~~~\ntext\n  : more\n    ```\n    code\n    ```\n  : more\n",
            "- [ ] task\n  ~~~\ntext\n  : more\n    ```\n  : more\n",
            "  text\n- [ ] task\n  ~~~\ntext\n  : more\n    ```\n```\n  : more\n",
            "  text\n- [ ] task\n  ~~~\ntext\n  : more\n    ```\n  : more\n    ```\n  : last\n",
            "text\n  : more\n    ```\n  : more\n  : last\n",
            "text\n\n  : more\n\n    ```\n  : more\n",
            "text\n\n  : more\n\n    ```\n  : more\n  : last\n",
            "  text\n- [ ] task\n  ~~~\ntext\n  : more\n    ```\n  : more\n\nAfter\n",
        ] {
            let expected = strip_ansi(&renderer.render_markdown(markdown));
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_metadata_empty_footnote_before_list_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let reproducer = "---\n- item\n---\n[^1]:\n  \n1. \n";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(reproducer)),
            "- item\n1."
        );
        for markdown in [
            reproducer,
            "---\n- item\n---\n[^1]:\n  \n\n1. \n",
            "---\n- item\n---\n[^1]:\n\n1. \n",
            "---\n- item\n---\n[^1]: \n  \n1. \n",
            "---\n- item\n---\n[^1]:\n  \n- item\n",
            "---\n- item\n---\n[^1]:\n  \nfoo\n",
            "---\n- item\n---\n[^1]:\n  \n> quote\n",
            "---\n- item\n---\n[^1]:\n  \n# head\n",
            "---\n- item\n---\n[^1]:\n  \n```\nx\n```\n",
            "---\n- item\n---\n[^1]:\n  \n1. \n\nAfter\n",
            "---\n- item\n---\n[^1]:\n  \n\nfoo\n",
            "---\n- item\n---\n[^1]: note\n  \n1. \n",
            "---\n- item\n---\n[^2]:\n  \n[^1]:\n  \n1. \n",
            "---\n- item\n---\n[ref]: /url\n  \n1. \n",
            "---\n- item\n---\n\n1. \n",
            "---\n- item\n---\n[^1]:\n1. \n",
            "---\r\n- item\r\n---\r\n[^1]:\r\n  \r\n1. \r\n",
        ] {
            let expected = strip_ansi(&renderer.render_markdown(markdown));
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
        }

        let markdown = "---\n- item\n---\n[^1]:\n  \n1. \n\nAfter\n";
        let mut state = MarkdownStreamState::default();
        let mut pushed = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                pushed.push_str(&rendered);
            }
        }
        assert!(
            strip_ansi(&pushed).contains("1."),
            "expected list item to be emitted before flush; pushed: {:?}",
            strip_ansi(&pushed)
        );
    }

    #[test]
    fn streamed_reference_definition_before_metadata_block_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let reproducer = "[ref]: /url\n---\n[ref]: /url\n[^1]:\n<div>\n<div>\n\n---\n";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(reproducer)),
            "[ref]: /url\n[^1]:\n<div>\n<div>"
        );
        for markdown in [
            reproducer,
            "[ref]: /url\n---\n[ref]: /url\n[^1]:\n<div>\n<div>\n\n---",
            "[ref]: /url\n---\n[ref]: /url\n[^1]:\n<div>\n<div>\n\n...",
            "[ref]: /url\n---\n[ref]: /url\n[^1]:\n<div>\n<div>\n\n---\n\nAfter\n",
            "[ref]: /url\n---\ntitle: x\n---\n",
            "[ref]: /url\n[b]: /b\n---\ntitle: x\n---\n",
            "[ref]: /url\n---\n[ref]: /url\n\n---\n",
            "[ref]: /url\n---\nbody\n",
            "[ref]: /url\r\n---\r\n[ref]: /url\r\n[^1]:\r\n<div>\r\n<div>\r\n\r\n---\r\n",
        ] {
            let expected = strip_ansi(&renderer.render_markdown(markdown));
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_list_indented_paragraph_before_container_fence_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let reproducer =
            "2. item\n  \n    text\npara\n   ```\n  ```\n[^note]: **ordered**\n\t```\n";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(reproducer)),
            "2. item\n\ntext\npara\n\n╭─ code\n╰─\n\n╭─ code\n[^note]: **ordered**\n  ```\n╰─"
        );
        for markdown in [
            reproducer,
            "2. item\n  \n    text\npara\n   ```\n  ```\n[^note]: **ordered**\n\t```",
            "2. item\n  \n    text\npara\n   ```\n  ```\n[^note]: **ordered**\n\t```\n\n",
            "2. item\n  \n    text\npara\n   ```\n  ```\n[^note]: **ordered**\n\t```\nAfter\n",
            "1. item\n  \n    text\npara\n   ```\n  ```\n[^note]: **ordered**\n\t```\n",
            "- item\n  \n    text\npara\n   ```\n  ```\n[^note]: **ordered**\n\t```\n",
            "2. item\n\n    text\npara\n   ```\n  ```\n[^note]: **ordered**\n\t```\n",
            "2. item\n  \n    text\npara\n   ```\n  ```\n[^note]: **ordered**\n\t```\n\nAfter\n",
        ] {
            let expected = strip_ansi(&renderer.render_markdown(markdown));
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_two_space_line_after_footnote_comment_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let reproducer = "[^note]: **ordered**\n  <!-- c -->\n  \n  line  \n";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(reproducer)),
            "ordered\n\n  \n\nline"
        );
        for markdown in [
            reproducer,
            "[^note]: **ordered**\n  <!-- c -->\n  \n  line\n",
            "[^note]: **ordered**\n  <!-- c -->\n  \n",
            "[^note]: **ordered**\n  \n  line\n",
            "[^note]: **ordered**\n  \n\nline\n",
            "[^note]: **ordered**\n\n  \n\nline\n",
            "a\n\n  \n\nb\n",
            "a\n\n  \nb\n",
            "a\n  \nb\n",
        ] {
            let expected = strip_ansi(&renderer.render_markdown(markdown));
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_lazy_setext_underline_keeps_list_comment_indent_hidden() {
        let renderer = TerminalRenderer::new();
        let reproducer =
            "- [x] done\n=======\ntext\n    code\n\n  <!-- c -->\n~~~rust\n  <!-- c -->\n";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(reproducer)),
            "• [x] done\n=======\ntext\ncode\n\n╭─ rust\n  <!-- c -->\n╰─"
        );
        for markdown in [
            reproducer,
            "- [x] done\n=======\ntext\n    code\n\n  <!-- c -->\n~~~rust\n  <!-- c -->",
            "- item\n=======\ntext\n    code\n\n  <!-- c -->\n~~~rust\n  <!-- c -->\n",
            "1. done\n=======\ntext\n    code\n\n  <!-- c -->\n~~~rust\n  <!-- c -->\n",
            "- [x] done\n=======\ntext\n\n  <!-- c -->\n```rust\n  <!-- c -->\n",
            "- [x] done\n=======\ntext\n    code\n\n  <!-- c -->\n~~~rust\n  <!-- c -->\n\nAfter\n",
            "- [x] done\n=======\ntext\n    code\n\n    <!-- c -->\n~~~rust\n  <!-- c -->\n",
            "- [x] done\n=======\ntext\n    code\n\n  <!-- c -->\n~~~rust\n  <!-- c -->\n~~~\n\nAfter\n",
            "- [x] done\r\n=======\r\ntext\r\n    code\r\n\r\n  <!-- c -->\r\n~~~rust\r\n  <!-- c -->\r\n",
            "- item\n  ======\n\nafter\n",
            "term\n: def\n=======\ntext\n\n  <!-- c -->\n~~~rust\n  <!-- c -->\n",
        ] {
            let expected = strip_ansi(&renderer.render_markdown(markdown));
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
        }

        let markdown = "- [x] done\n=======\ntext\n    code\n\n  <!-- c -->\n~~~rust\n  <!-- c -->\n~~~\n\nAfter\n";
        let mut state = MarkdownStreamState::default();
        let mut pushed = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                pushed.push_str(&rendered);
            }
        }
        assert!(
            strip_ansi(&pushed).contains("rust"),
            "expected closed fence to be emitted before flush; pushed: {:?}",
            strip_ansi(&pushed)
        );
    }

    #[test]
    fn streamed_indented_list_continuation_before_empty_ordered_item_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let reproducer = "- [x] done\n\t```\nline\\\n    - nested\n1. \n    ~~~\n|---|---|\n";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(reproducer)),
            "• [x] done\n\n╭─ code\n╰─\n\nline\n- nested\n1.\n~~~\n|---|---|"
        );
        for markdown in [
            reproducer,
            "- [x] done\n\t```\nline\\\n    - nested\n1. \n    ~~~\n|---|---|",
            "- [x] done\n\t```\nline\\\n    - nested\n1. \n    ~~~\n|---|---|\nAfter\n",
            "line\\\n    - nested\n1. \n    ~~~\n|---|---|\n",
            "line\n    - nested\n1. \n    ~~~\n|---|---|\n",
            "line\n    - nested\n1. \n    ```\n|---|---|\n",
            "line\n    - nested\n1. \n    ~~~\n|---|---|",
            "line\n    - nested\n1. \n    ~~~\n",
            "line\n    - nested\n1. \n    ~~~\n\nAfter\n",
            "- item\n    - nested paragraph\n1. \n    ~~~\n|---|---|\n",
        ] {
            let expected = strip_ansi(&renderer.render_markdown(markdown));
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_indented_code_with_list_like_content_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let reproducer = "____\n\t```\n\t- item\n    text\n\n\ttab\n    ```\n   ~~~\n";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(reproducer)),
            "---\n\n╭─ text\n```\n- item\ntext\n\ntab\n```\n╰─\n\n╭─ code\n╰─"
        );
        for markdown in [
            reproducer,
            "____\n\t```\n\t- item\n    text\n\n\ttab\n    ```\n   ~~~",
            "____\n\t```\n\t- item\n    text\n\n\ttab\n    ```\n",
            "____\n\t```\n\t- item\n    text\n\n\ttab\n",
            "____\n\t- item\n    text\n\n\ttab\n    ```\n   ~~~\n",
            "____\n\t1. item\n    text\n\n\ttab\n    ```\n   ~~~\n",
            "____\n\t+ item\n    text\n\n\ttab\n    ```\n   ~~~\n",
            "----\n\t* item\n    text\n\n\ttab\n\t~~~\n",
        ] {
            let expected = strip_ansi(&renderer.render_markdown(markdown));
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_indented_code_after_list_blank_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let reproducer = "[^1]:\n- [ ] task\n\n      code\n~~~\n  - [x] done\n";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(reproducer)),
            "• [ ] task\n\n╭─ text\ncode\n╰─\n\n╭─ code\n  - [x] done\n╰─"
        );
        for markdown in [
            reproducer,
            "[^1]:\n- [ ] task\n\n      code\n~~~\n  - [x] done",
            "[^1]:\n- [ ] task\n\n      code\n",
            "[^1]:\n- [ ] task\n\n      code\n~~~\n  - [x] done\n\nAfter\n",
            "[^1]:\n- [ ] task\n\n      code\n~~~\n  - [x] done\n~~~\n",
            "- [ ] task\n\n      code\n~~~\n  - [x] done\n",
            "- task\n\n      code\n",
            "- task\n\n      code\n- next\n",
            "- task\n\n      code\n\nAfter\n",
            "- a\n  - b\n\n      code\n~~~\n  - [x] done\n",
            "[^1]:\n\n      code\n",
        ] {
            let expected = strip_ansi(&renderer.render_markdown(markdown));
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_indented_fence_after_container_block_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let reproducer = "1.\n    ~~~\n1) item\n    ---\n| a | b |\n   ```\n=======\n~~~rust\n";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(reproducer)),
            "1. \n\n╭─ code\n╰─\n\n1. \n\nitem\n\n| a | b |\n\n╭─ code\n=======\n~~~rust\n╰─"
        );
        for markdown in [
            reproducer,
            "1.\n    ~~~\n1) item\n    ---\n| a | b |\n   ```\n=======\n~~~rust",
            "1.\n    ~~~\n1) item\n    ---\n| a | b |\n   ```\n=======\n~~~rust\nAfter\n",
            "1.\n    ~~~\n1) item\n   ---\n| a | b |\n   ```\n=======\n~~~rust\n",
            "1.\n    ~~~\n1) item\n     ---\n| a | b |\n   ```\n=======\n~~~rust\n",
            "1.\n    ~~~\n1) item\n    ===\n| a | b |\n   ```\n=======\n~~~rust\n",
            "1.\n    ~~~\n- item\n    ---\n| a | b |\n   ```\n=======\n~~~rust\n",
            "1.\n    ~~~\n1) item\n    ***\n| a | b |\n   ```\n=======\n~~~rust\n",
            "1.\n    ~~~\n1) item\n    # Heading\n| a | b |\n   ```\n=======\n~~~rust\n",
            "1.\n    ~~~\n1) item\n    ---\n| a | b |\n  ```\n=======\n~~~rust\n",
        ] {
            let expected = strip_ansi(&renderer.render_markdown(markdown));
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_quoted_metadata_opener_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let reproducer = "> ---\n]]>\n____\n\n- [x] done\n---\n<?php\n";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(reproducer)),
            "]]>\n\n---\n\n• [x] done\n\n---\n\n<?php"
        );
        for markdown in [
            reproducer,
            "> ---\n]]>\n____\n\n- [x] done\n---\n<?php",
            "> ---\n]]>\n____\n\n---\n",
            "> ---\n]]>\n____\n\n...\n",
            "> ---\n]]>\n____\n\n+++\n",
            "> +++\n]]>\n____\n\n+++\n",
            "> ---  \n]]>\n____\n\n---\n",
            "> ---\r\n]]>\r\n____\r\n\r\n---\r\n",
            "  > ---\n]]>\n____\n\n---\n",
            "> > ---\n]]>\n____\n\n---\n",
            "> ---\n> x\n\n---\n",
            "> ---\n> x\n\n...\n",
            "> ---\n]]>\n\n...\n",
            "text\n> ---\n]]>\n____\n\n---\n",
            "| a | b |\n> +++\n]]>\n\n> --- \n    code\n+++\n",
            "> ---\n]]>\n____\n\n- [x] done\n",
            "> ---\n---\n\nAfter\n",
        ] {
            let expected = strip_ansi(&renderer.render_markdown(markdown));
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_dedented_fence_after_indented_list_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let reproducer = "  - [ ] task\n~~~rust\n    | a |\n\t~~~\n  ~~~\n> - item\n";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(reproducer)),
            "• [ ] task\n\n╭─ rust\n    | a |\n\t~~~\n╰─\n\n│ • item"
        );
        for markdown in [
            reproducer,
            "  - [ ] task\n~~~rust\n    | a |\n\t~~~\n  ~~~\n> - item",
            "  - [ ] task\n~~~rust\n    | a |\n\t~~~\n  ~~~\n",
            "  - [ ] task\n~~~rust\n    | a |\n\t~~~\n  ~~~\n> - item\nAfter\n",
            "  - [ ] task\n```rust\n    | a |\n\t```\n  ```\n> - item\n",
            "  - [ ] task\n~~~\n    | a |\n\t~~~\n  ~~~\n> - item\n",
            "  - task\n~~~rust\n    | a |\n\t~~~\n  ~~~\n> - item\n",
            "- [ ] task\n~~~rust\n    | a |\n\t~~~\n  ~~~\n> - item\n",
            "  - [ ] task\n# Heading\n> - item\n",
            "  - [ ] task\n> quote\n> - item\n",
        ] {
            let expected = strip_ansi(&renderer.render_markdown(markdown));
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_footnote_list_definition_continuation_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let reproducer = "[^1]:\n2. item\n  \n  : more\n  \n  : more\n```rust\n";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(reproducer)),
            "2. item\n\n: more\n\n: more\n\n╭─ rust\n╰─"
        );
        for markdown in [
            reproducer,
            "[^1]:\n2. item\n  \n  : more\n  \n  : more\n",
            "[^1]:\n2. item\n  \n  : more\n  \n  : more",
            "[^1]:\n2. item\n  \n  : more\n  \n  : more\nAfter\n",
            "[^1]:\n2. item\n\n  : more\n\n  : more\n",
            "[^1]:\n2. item\n  \n  : more\n  \n  : more\n\nAfter\n",
            "[^1]:\n1. item\n  \n  : more\n  \n  : more\n```rust\n",
            "[^note]:\n2. item\n  \n  : more\n  \n  : more\n",
            "[^1]:\n2. item\n  \n: more\n  \n: more\n",
            "[^1]:\n2. item\n  \n    : more\n  \n    : more\n",
            "[^1]:\n2. item\n  \n  : more\n  \n  : more\n```rust\ncode\n```\nAfter\n",
            "[^1]:\n2. item\n  \n  : more\n  \n  : more\r\n",
            "2. item\n  \n  : more\n  \n  : more\n```rust\n",
            "[^1]: note\n2. item\n  \n  : more\n  \n  : more\n```rust\n",
        ] {
            let expected = strip_ansi(&renderer.render_markdown(markdown));
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_quoted_definition_indented_fence_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let reproducer = "> quote\n\t- item\n    text\n  : more\n\t```\n=======\n+ plus\n";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(reproducer)),
            "│ quote\n│ - item\n│ text\n│ : more\n│ ```\n│ =======\n\n• plus"
        );
        for markdown in [
            reproducer,
            "> quote\n  : more\n\t```\n=======\n+ plus\n",
            "> quote\n: more\n\t```\n=======\n+ plus\n",
            "> quote\n\t- item\n    text\n  : more\n\t```\n=======\n+ plus",
            "> quote\n\t- item\n    text\n  : more\n\t```\n=======\n+ plus\n\nAfter\n",
            "> quote\r\n\t- item\r\n    text\r\n  : more\r\n\t```\r\n=======\r\n+ plus\r\n",
            "> quote\n  : more\n=======\n+ plus\n",
            "> quote\n: more\n\t```\n=======\n",
            "> first\n> second\n  : more\n\t```\n=======\n+ plus\n",
        ] {
            let expected = strip_ansi(&renderer.render_markdown(markdown));
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_quoted_tab_fence_continuation_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let reproducer = "\t~~~\n> \t```\n  > : z\n    : def\n  \n\t>\n[ref]: /url\n";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(reproducer)),
            "╭─ text\n~~~\n╰─\n\n│ ╭─ code\n│ : z\n│ ╰─\n\n╭─ text\n: def\n\n>\n╰─"
        );
        for markdown in [
            reproducer,
            "\t~~~\n> \t```\n  > : z\n    : def\n  \n\t>\n",
            "\t~~~\n> \t```\n  > : z\n    : def\n  \n\t>\n[ref]: /url\n\nAfter\n",
            "\t~~~\n>\t```\n  > : z\n    : def\n  \n\t>\n[ref]: /url\n",
            "\t~~~\n> \t~~~\n  > : z\n    : def\n  \n\t>\n[ref]: /url\n",
            "\t~~~\n> \t```\n  > : z\n    : def\n\n\t>\n[ref]: /url\n",
            "\t~~~\n> \t```\n  > : z\n    : def\n  \n\t>\n[ref]: /url",
            "\t~~~\n> \t```\n  > : z\n    : def\n  \n\t>\n[ref]: /url\r\n",
        ] {
            let expected = strip_ansi(&renderer.render_markdown(markdown));
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_metadata_block_after_quoted_fence_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let reproducer = "> \t```\nrelative/path\n> ```\n---\n- \n  \n---\n";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(reproducer)),
            "│ ╭─ code\n│ ╰─\n\nrelative/path\n\n│ ╭─ code\n│ ╰─\n\n-"
        );
        for markdown in [
            reproducer,
            "> \t```\nrelative/path\n> ```\n---\n- \n  \n---",
            "> \t```\nrelative/path\n> ```\n---\n- \n  \n---\nAfter\n",
            "> \t```\nrelative/path\n> ```\n---\n- item\n  \n---\n",
            "> \t```\nrelative/path\n> ```\n---\n- \n---\n",
            "> \t```\nrelative/path\n> ```\n---\n- \n  \n---\n\nAfter\n",
            "> \t```\nrelative/path\n> ```\n---\n[^1]: note\n  \n---\n",
            "> \t```\nrelative/path\n> ```\n---\n\n- \n  \n---\n",
            "> \t```\nrelative/path\n> ```\r\n---\r\n- \r\n  \r\n---\r\n",
            "> ```\nrelative/path\n> ```\n---\n- \n  \n---\n",
            "relative/path\n> ```\n---\n- \n  \n---\n",
            "> \t```\n> ```\n---\n- \n  \n---\n",
            "> \t```\nrelative/path\n> ```\n---\n- \n  \n...\n",
            "> \t```\nrelative/path\n> ```\n---\n- \n  \n---\n> quote\n",
        ] {
            let expected = strip_ansi(&renderer.render_markdown(markdown));
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_metadata_block_inside_list_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let reproducer = "- \n  ---\n    - nested\n  - item\n- [ ] task\n  \n---\n";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(reproducer)),
            "•   - nested\n- item\n• [ ] task\n\n---"
        );
        for markdown in [
            reproducer,
            "- \n  ---\n    - nested\n  - item\n- [ ] task\n  \n---",
            "- \n  ---\n    - nested\n  - item\n- [ ] task\n  \n...\n",
            "- \n  +++\n    - nested\n  - item\n- [ ] task\n  \n+++\n",
            "- \r\n  ---\r\n    - nested\r\n  - item\r\n- [ ] task\r\n  \r\n---\r\n",
            "- \n  ---\n    - nested\n  - item\n- [ ] task\n  \n---\nAfter\n",
            "- \n  ---\n    - nested\n  - item\n- [ ] task\n  \n---\nAfter\n\nLater\n",
            "- item\n\n  ---\n  key: value\n  \n---\nAfter\n",
            "  - \n    ---\n      - nested\n    - item\n  - [ ] task\n    \n---\n",
            "1. \n   ---\n     - nested\n   - item\n2. [ ] task\n   \n---\n",
            "- \n  ---\n  key: value\n  \n---\nAfter\n",
            ": \n  ---\n  key: value\n  \n---\nAfter\n",
            "- \n  ---  \n    - nested\n  - item\n- [ ] task\n  \n---  \n",
        ] {
            let expected = strip_ansi(&renderer.render_markdown(markdown));
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_table_followed_by_indented_code_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let reproducer = "| a | b |\n|---|---|\n    ---\n  \n    - nested\n";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(reproducer)),
            "│ a │ b │\n│───┼───│\n\n╭─ text\n---\n\n- nested\n╰─"
        );
        for markdown in [
            reproducer,
            "| a | b |\n|---|---|\n    ---\n  \n    - nested",
            "| a | b |\r\n|---|---|\r\n    ---\r\n  \r\n    - nested\r\n",
            "| a | b |\n|---|---|\n    ---\n    - nested\n",
            "| a | b |\n|---|---|\n    ---\n  \n    - nested\n\nAfter\n",
            "| a | b |\n|---|---|\n    ---\n  \n    - nested\n1. item\n",
            "| a |\n|---|\n    - nested\n  \n    - more\n",
            "| a |\n|---|\n    # heading\n\n    code\n",
            "| a |\n|---|\n    > quote\n\n    code\n",
            "| a |\n|---|\n        ---\n\n    code\n",
            "| a |\n|---|\n\t- nested\n\n    code\n",
            "| a |\n|---|\n    row\n    row2\n",
            "| a |\n|---|\n    +++\n",
        ] {
            let expected = strip_ansi(&renderer.render_markdown(markdown));
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_unclosed_quoted_metadata_opener_resumes_after_deferred_limit() {
        let renderer = TerminalRenderer::new();
        let mut markdown = String::from("> ---\n]]>\n____\n\n");
        while markdown.len() <= MAX_DEFERRED_BYTES {
            markdown.push_str("paragraph text\n\n");
        }
        let mut state = MarkdownStreamState::default();
        let mut streamed = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                streamed.push_str(&rendered);
            }
        }
        assert!(
            !strip_ansi(&streamed).trim().is_empty(),
            "unclosed quoted metadata opener must not defer output past {MAX_DEFERRED_BYTES} bytes"
        );
        if let Some(rendered) = state.flush(&renderer) {
            streamed.push_str(&rendered);
        }
        assert_eq!(
            strip_ansi(&streamed),
            strip_ansi(&renderer.render_markdown(&markdown))
        );
    }

    #[test]
    fn streamed_tab_blockquote_continuation_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let reproducer = "     ```\n____\n> quote\n\t>\n\t```\n  \n\t> quote\n";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(reproducer)),
            "╭─ text\n ```\n╰─\n\n---\n\n│ quote\n\n╭─ text\n```\n\n> quote\n╰─"
        );
        for markdown in [
            reproducer,
            "     ```\n____\n> quote\n\t>\n\t```\n  \n\t> quote",
            "     ```\r\n____\r\n> quote\r\n\t>\r\n\t```\r\n  \r\n\t> quote\r\n",
            "> quote\n\t>\n\t```\n  \n\t> quote\n",
            "> quote\n  \t>\n\t```\n  \n\t> quote\n",
            "> quote\n \t>\n\t```\n  \n\t> quote\n",
            "> quote\n\t> x\n\t```\n  \n\t> quote\n",
            "> quote\n>\n\t> next\n\nAfter\n",
            "> quote\n>\n\t> next\n",
            "> quote\n\t>\n\t```\n\n\t> quote\n",
            "   >\n\t```\n  \n\t> quote\n",
            "> quote\n\t>\n\t```\n  \n\t> quote\n\nAfter\n",
            "> quote\n    >\n    ```\n  \n    > quote\n",
            "> quote\n   \t>\n\t```\n  \n\t> quote\n",
            "> quote\n\t\t>\n\t```\n  \n\t> quote\n",
            "> quote\n\t > next\n\t```\n  \n\t> quote\n",
            "> # heading\n\t> next\n\nAfter\n",
            "> quote\n- item\n\t> next\n",
            "text\n\t> quote\n\n\t> next\n",
            "> quote\n>\n\n\t> next\n",
        ] {
            let expected = strip_ansi(&renderer.render_markdown(markdown));
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_tab_blockquote_container_dedent_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let reproducer = "1) item\nrelative/path\n\t> >\n|---|---|\n   ~~~\n\t~~~\n```mermaid\n";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(reproducer)),
            "1. item\nrelative/path\n\n|---|---|\n\n╭─ code\n ~~~\n```mermaid\n╰─"
        );
        for markdown in [
            reproducer,
            "1) item\nrelative/path\n\t> >\n|---|---|\n   ~~~\n\t~~~\n```mermaid",
            "1) item\nrelative/path\n\t> >\n|---|---|\n   ~~~\n\t~~~\n```mermaid\r\n",
            "1) item\nrelative/path\n\t> >\n|---|---|\n   ~~~\n\t~~~\n```mermaid\n\nAfter\n",
            "1) item\n\t> >\n|---|---|\n   ~~~\n\t~~~\n```mermaid\n",
            "1) item\nrelative/path\n\t>\n|---|---|\n   ~~~\n\t~~~\n```mermaid\n",
            "- item\nrelative/path\n\t> >\n|---|---|\n   ~~~\n\t~~~\n```mermaid\n",
            "1) item\nrelative/path\n\t> >\n|---|---|\n   ~~~\n\t~~~\n```\n",
            "1) item\nrelative/path\n\t> >\n|---|---|\n   ~~~\n\t~~~\n```rust\n",
        ] {
            let expected = strip_ansi(&renderer.render_markdown(markdown));
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_indented_code_after_empty_list_item_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let reproducer = "  - \n\n    - nested\n  \n    ---\n  - nested\n";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(reproducer)),
            "• \n\n╭─ text\n- nested\n\n---\n╰─\n\n• nested"
        );
        for markdown in [
            reproducer,
            "  - \n\n    - nested\n  \n    ---\n  - nested",
            "  - \r\n\r\n    - nested\r\n  \r\n    ---\r\n  - nested\r\n",
            "  - \n\n    - nested\n\n    ---\n  - nested\n",
            "  - \n  \n    - nested\n  \n    ---\n  - nested\n",
            "  - \n\n    - nested\n  \n    ---\n  - nested\nAfter\n",
            "- \n\n    - nested\n  \n    ---\n- nested\n",
            "  - \n\n    - nested\n  \n    ---\n",
        ] {
            let expected = strip_ansi(&renderer.render_markdown(markdown));
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_tab_indented_code_after_empty_list_item_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let reproducer = "]]>\n  ---\n   - \n\t> >\n\n\t~~~\n";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(reproducer)),
            "]]>\n\n• \n\n╭─ text\n> >\n\n~~~\n╰─"
        );
        for markdown in [
            reproducer,
            "]]>\n  ---\n   - \n\t> >\n\n\t~~~",
            "]]>\r\n  ---\r\n   - \r\n\t> >\r\n\r\n\t~~~\r\n",
            "]]>\n  ---\n   - \n\t> >\n\n\t~~~\n\nAfter\n",
            "  ---\n   - \n\t> >\n\n\t~~~\n",
            "   - \n\t> >\n\n\t~~~\n",
            "   - \n\t> >\n\n\t```\n",
            "   - \n\t> >\n\n\t> quote\n",
            "   - \n\t> >\n\n  not code\n",
            "   - \n\t> >\n\n\n\t~~~\n",
        ] {
            let expected = strip_ansi(&renderer.render_markdown(markdown));
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_fence_after_ordered_list_whitespace_line_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let reproducer = "1. item\n  \t\n|---|---|\n    ~~~\n-->\n";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(reproducer)),
            "1. item\n\n|---|---|\n~~~\n-->"
        );
        for markdown in [
            reproducer,
            "1. item\n  \t\n|---|---|\n    ~~~\n-->",
            "1. item\r\n  \t\r\n|---|---|\r\n    ~~~\r\n-->\r\n",
            "1. item\n  \t\n|---|---|\n    ~~~\n-->\n\nAfter\n",
            "1. item\n  \t\n|---|---|\n    ~~~\n",
        ] {
            let expected = strip_ansi(&renderer.render_markdown(markdown));
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_html_block_after_empty_list_item_code_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let reproducer = "  - \n\t    code\n</pre>\n~~~text\n- item\n# heading\n~~~\n<?xml\n";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(reproducer)),
            "• \n\n╭─ text\ncode\n╰─\n\n</pre>\n~~~text\n- item\n# heading\n~~~\n<?xml"
        );
        for markdown in [
            reproducer,
            "  - \n\t    code\n</pre>\n~~~text\n- item\n# heading\n~~~\n<?xml",
            "  - \r\n\t    code\r\n</pre>\r\n~~~text\r\n- item\r\n# heading\r\n~~~\r\n<?xml\r\n",
            "  - \n\t    code\n</pre>\n~~~\n~~~\n<?xml\n",
            "  - \n\t    code\n</pre>\n<?xml\n",
            "  - \n\t    code\n</div>\n~~~\n~~~\n<?xml\n",
            "  - \n\t    code\n</pre>\n~~~text\n- item\n# heading\n~~~\n",
        ] {
            let expected = strip_ansi(&renderer.render_markdown(markdown));
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_empty_nested_list_items_before_tab_table_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let reproducer = "   - \n    - \n\n\t| a |\n";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(reproducer)),
            "• \n\n╭─ text\n- \n\n| a |\n╰─"
        );
        for markdown in [
            reproducer,
            "   - \n    - \n\n\t| a |",
            "   - \r\n    - \r\n\r\n\t| a |\r\n",
            "   - \n    - \n\n\t| a |\n\nAfter\n",
            "\n   - \n    - \n\n\t| a |\n",
        ] {
            let expected = strip_ansi(&renderer.render_markdown(markdown));
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_blank_line_after_ordered_quote_and_tab_fence_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let reproducer = "1. >\n</pre>\n    - \n\t```\n+++\n";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(reproducer)),
            "1. \n\n</pre>\n    - \n\t```\n+++"
        );
        for markdown in [
            reproducer,
            "1. >\n</pre>\n    - \n\t```\n+++",
            "1. >\r\n</pre>\r\n    - \r\n\t```\r\n+++\r\n",
            "1. >\n</pre>\n    - \n\t```\n+++\n\nAfter\n",
        ] {
            let expected = strip_ansi(&renderer.render_markdown(markdown));
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn render_and_stream_markdown_after_list_reference_definition_do_not_panic() {
        let renderer = TerminalRenderer::new();
        let reproducer = "  - \n    [ref]: /u\n\t\t\n";
        for markdown in [
            reproducer,
            "  - \n    [ref]: /u\n",
            "  - \n    [ref]: /u\n\t\t",
            "  - \n    [ref]: /u\n\n",
            "  - \n    [ref]: /u\n\t\t\n\nAfter\n",
        ] {
            let expected = strip_ansi(&renderer.render_markdown(markdown));
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_fence_after_html_comment_and_indented_fence_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let reproducer = "1. <!--\n</pre>\n~~~text\n  ~~~\n    ***\n";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(reproducer)),
            "1. \n\n<!--\n\n</pre>\n~~~text\n  ~~~\n    ***"
        );
        for markdown in [
            reproducer,
            "1. <!--\n</pre>\n~~~text\n  ~~~\n    ***",
            "1. <!--\r\n</pre>\r\n~~~text\r\n  ~~~\r\n    ***\r\n",
            "1. <!--\n</pre>\n~~~text\n  ~~~\n    ***\n\nAfter\n",
        ] {
            let expected = strip_ansi(&renderer.render_markdown(markdown));
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_inline_html_after_ordered_quote_whitespace_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let reproducer = "1. >\n\t<!--\n  \n  \t\n  </div>\n";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(reproducer)),
            "1. \n\n <!-- \n\n  </div>"
        );
        for markdown in [
            reproducer,
            "1. >\n\t<!--\n  \n  \t\n  </div>",
            "1. >\r\n\t<!--\r\n  \r\n  \t\r\n  </div>\r\n",
            "1. >\n\t<!--\n  \n  \t\n  </div>\n\nAfter\n",
        ] {
            let expected = strip_ansi(&renderer.render_markdown(markdown));
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_list_after_html_inside_list_and_tab_quote_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let reproducer = "   - x\n    <div>\n- item\n  \n\t> y\n";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(reproducer)),
            "• x\n<div>\n\n• item\n\n│ y"
        );
        for markdown in [
            reproducer,
            "   - x\n    <div>\n- item\n  \n\t> y",
            "   - x\r\n    <div>\r\n- item\r\n  \r\n\t> y\r\n",
            "   - x\n    <div>\n- item\n  \n\t> y\n\nAfter\n",
            "\n   - x\n    <div>\n- item\n  \n\t> y\n",
        ] {
            let expected = strip_ansi(&renderer.render_markdown(markdown));
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_tab_only_line_inside_fence_after_nested_list_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "1. > \n\t- \n\t\t- z\n    ```x\n   \n\t\t\npara\n";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            "1. \n\n  • \n    • z\n\n╭─ x\n\n\t\n╰─\n\npara"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(
            strip_ansi(&output),
            strip_ansi(&renderer.render_markdown(markdown))
        );
    }

    #[test]
    fn streamed_tab_dashes_after_ordered_nested_list_whitespace_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "1. - x\nrelative/path\n   \n\t---\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        assert_eq!(expected, "1. \n  \u{2022} x\nrelative/path\n---");
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected);
    }

    #[test]
    fn streamed_paragraph_after_tab_list_and_quote_fence_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let reproducer = "1. \n\t- x\n\t>\ntext\n    ~~~\ntext  \n";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(reproducer)),
            "1. \n  \u{2022} x\n\ntext\n~~~\ntext"
        );
        for markdown in [
            reproducer,
            "1. \n\t- x\n\t>\ntext\n    ~~~\ntext  ",
            "1. \r\n\t- x\r\n\t>\r\ntext\r\n    ~~~\r\ntext  \r\n",
            "1. \n\t- x\n\t>\ntext\n    ~~~\ntext  \n\nAfter\n",
            "\n1. \n\t- x\n\t>\ntext\n    ~~~\ntext  \n",
        ] {
            let expected = strip_ansi(&renderer.render_markdown(markdown));
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_table_row_after_fence_after_ordered_quote_list_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "1. > - \n\t\t- x\na\n    ```x\n| a |\n";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            "1. \n\u{2502}   \u{2022} \n\n\u{256d}\u{2500} text\n - x\n\u{2570}\u{2500}\n\na\n```x\n| a |"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(
            strip_ansi(&output),
            strip_ansi(&renderer.render_markdown(markdown)),
            "streamed output must match one-shot rendering for {markdown:?}"
        );
    }

    #[test]
    fn streamed_ordered_list_numbering_after_empty_nested_item_fence_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "1. - x\n   - \n\t```\n  1. y\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        assert_eq!(
            expected,
            "1. \n  \u{2022} x\n  \u{2022} \n\n\u{256d}\u{2500} code\n\u{2570}\u{2500}\n\n2. y"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected);
    }

    #[test]
    fn streamed_nested_empty_list_after_quote_reference_and_table_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "- > > \n  [z]: /c\n| a |\t|\n   \n   - \n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        assert_eq!(expected, "\u{2022} \n\n| a |\t|\n\n  \u{2022}");
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected);
    }

    #[test]
    fn streamed_indented_close_tag_after_quote_reference_and_list_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "- > \n  [z]: /c\n    - \ntext\n   \n  </div>\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        assert_eq!(expected, "\u{2022} \n\n-\ntext\n\n</div>");
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected);
    }

    #[test]
    fn streamed_dashes_after_quote_and_html_close_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "- > y\n  ---\n--> \n   \n---\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        assert_eq!(expected, "\u{2022} \n\u{2502} y\n\n-->\n\n---");
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected);
    }

    #[test]
    fn streamed_nested_ordered_item_after_quote_fence_and_html_close_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "- > y\n  > \t```\n</pre>\n   \n  1. y\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        assert_eq!(
            expected,
            "\u{2022} \n\u{2502} y\n\u{2502} ```\n\u{2502} </pre>\n\n  1. y"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected);
    }

    #[test]
    fn streamed_table_row_after_footnote_and_tab_fences_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "- > \n    - nested\n    [^1]: x\n\t\t~~~\n\t\t~~~\n| a |\t|\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        assert_eq!(
            expected,
            "\u{2022} \n\n  \u{2022} nested\nx\n~~~\n~~~\n| a |\t|"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected);
    }

    #[test]
    fn streamed_fence_sequence_after_nested_ordered_quote_fence_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "1. >\t```\n| a | b |\n\t```\n   ```\n~~~\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        assert_eq!(
            expected,
            "1. \n\n\u{2502} \u{256d}\u{2500} code\n\u{2502} \u{2570}\u{2500}\n\n| a | b |\n```\n\n\u{256d}\u{2500} code\n~~~\n\u{2570}\u{2500}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected);
    }

    #[test]
    fn streamed_reference_definition_after_nested_ordered_quote_fence_and_close_matches_one_shot_rendering(
    ) {
        let renderer = TerminalRenderer::new();
        let markdown = "1. >\t```\n[x]: /a\n   - x\n\t~~~\n  [z]: /c\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        assert_eq!(
            expected,
            "1. \n\n\u{2502} \u{256d}\u{2500} code\n\u{2502} \u{2570}\u{2500}\n\n\u{2022} x\n~~~\n[z]: /c"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected);
    }

    #[test]
    fn streamed_thematic_break_line_after_nested_list_item_and_ordered_quote_matches_one_shot_rendering(
    ) {
        let renderer = TerminalRenderer::new();
        let markdown = "1. - x\n   ---\n1. > \n  \n---\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        assert_eq!(expected, "1. \n  \u{2022} x\n2. \n\n---");
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected);
    }

    #[test]
    fn streamed_indented_ordered_item_and_fence_after_quote_fence_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "1. > x\n  > \t```\n\t\t1. y\n  \n    ```x\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        assert_eq!(
            expected,
            "1. \n\u{2502} x\n\n\u{2502} \u{256d}\u{2500} text\n\u{2502} ```\n\u{2502} \u{2570}\u{2500}\n\n\u{256d}\u{2500} text\n\t1. y\n\n```x\n\u{2570}\u{2500}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected);
    }

    #[test]
    fn streamed_thematic_break_after_quote_fence_with_indented_dash_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "> \t- x\n      ---\n  > \t```\n\t- \n   \n\t---\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        assert_eq!(
            expected,
            "\u{2502} \u{2022} x\n\u{2502} ---\n\n\u{2502} \u{256d}\u{2500} code\n\u{2502} \u{2570}\u{2500}\n\n\u{256d}\u{2500} text\n- \n\n---\n\u{2570}\u{2500}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected);
    }

    #[test]
    fn streamed_indented_ordered_item_and_fence_after_empty_list_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "   - \n    \n\t\t1. y\n  \n    ```x\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        assert_eq!(
            expected,
            "\u{2022} \n\n\u{256d}\u{2500} text\n\t1. y\n\n```x\n\u{2570}\u{2500}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected);
    }

    #[test]
    fn streamed_indented_dash_and_thematic_break_after_quote_fence_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "> \t- x\n  > \t```\n\t- \n   \n\t---\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        assert_eq!(
            expected,
            "\u{2502} \u{2022} x\n\n\u{2502} \u{256d}\u{2500} code\n\u{2502} \u{2570}\u{2500}\n\n\u{256d}\u{2500} text\n- \n\n---\n\u{2570}\u{2500}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected);
    }

    #[test]
    fn streamed_thematic_break_after_quote_reference_and_fence_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown =
            "> \t```\n\t```x\n  > [z]: /e\n</pre>\n> \t- x\n  > \t```\n\t- \n   \n\t---\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        assert_eq!(
            expected,
            "\u{2502} \u{256d}\u{2500} code\n\u{2502} \u{2570}\u{2500}\n\n\u{256d}\u{2500} text\n```x\n\u{2570}\u{2500}\n\n\u{2502} </pre>\n\n\u{2502} \u{2022} x\n\n\u{2502} \u{256d}\u{2500} code\n\u{2502} \u{2570}\u{2500}\n\n\u{256d}\u{2500} text\n- \n\n---\n\u{2570}\u{2500}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected);
    }

    #[test]
    fn streamed_thematic_break_after_text_reference_and_quote_fence_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "text\n    [z]: /g\n\n> \t```\n\t```x\n  > [z]: /e\n</pre>\n> \t- x\n  > \t```\n\t- \n   \n\t---\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        assert_eq!(
            expected,
            "text\n[z](/e): /g\n\n\u{2502} \u{256d}\u{2500} code\n\u{2502} \u{2570}\u{2500}\n\n\u{256d}\u{2500} text\n```x\n\u{2570}\u{2500}\n\n\u{2502} </pre>\n\n\u{2502} \u{2022} x\n\n\u{2502} \u{256d}\u{2500} code\n\u{2502} \u{2570}\u{2500}\n\n\u{256d}\u{2500} text\n- \n\n---\n\u{2570}\u{2500}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected);
    }

    #[test]
    fn streamed_indented_dash_after_empty_nested_list_item_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let reproducer = "1.\t- \n\t---\n  </div>\n1. - x\n   ---\n1. > \n  \n---\n";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(reproducer)),
            "1. \n  \u{2022} \n\n  </div>\n1. - x\n   ---\n1. > \n\n---"
        );
        for markdown in [
            reproducer,
            "1.\t- \r\n\t---\r\n  </div>\r\n1. - x\r\n   ---\r\n1. > \r\n  \r\n---\r\n",
            "1.\t- \n\t---\ntext\n\n---\n",
            "1. - - \n   ---\ntext\n\n---\n",
        ] {
            let expected = strip_ansi(&renderer.render_markdown(markdown));
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_dash_after_nested_list_and_fence_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "-\t> \n    ~~~\n1. - x\n   ---\n\t```\n---\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        assert_eq!(
            expected,
            "\u{2022} \n\n\u{256d}\u{2500} code\n\u{2570}\u{2500}\n\n1. \n  \u{2022} x\n ```\n\n---"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected);
    }

    #[test]
    fn streamed_repeated_nested_quote_fence_sequence_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "-\t> \n    ~~~\n1. - x\n   ---\n\t```\n---\n\t\t\n  - \n    ~~~\n    x\n  [z]: /l\n-\t> \n    ~~~\n1. - x\n   ---\n\t```\n---\n";
        let expected = "\u{2022} \n\n\u{256d}\u{2500} code\n\u{2570}\u{2500}\n\n1. \n  \u{2022} x\n ````\n\n---\n\n\u{2022} \n\n\u{256d}\u{2500} code\nx\n\u{2570}\u{2500}\n\n\u{2022} \n\n\u{256d}\u{2500} code\n\u{2570}\u{2500}\n\n1. \n  \u{2022} x\n ````\n\n---";
        assert_eq!(strip_ansi(&renderer.render_markdown(markdown)), expected);
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected);
    }

    #[test]
    fn streamed_repeated_unresolved_reference_labels_resolve_against_later_definition() {
        let renderer = TerminalRenderer::new();
        let markdown = "1. - x\n\t[z]: /h\n- > y\n\t[x]: /d\n  \ntext\n    [z]: /g\n\n> \t```\n\t```x\n  > [z]: /e\n</pre>\n> \t- x\n  > \t```\n\t- \n   \n\t---\n";
        let expected = "1. \n  \u{2022} x\n[z](/e): /h\n\n\u{2022} \n\u{2502} y\n\u{2502} [x]: /d\n\ntext\n[z](/e): /g\n\n\u{2502} \u{256d}\u{2500} code\n\u{2502} \u{2570}\u{2500}\n\n\u{256d}\u{2500} text\n```x\n\u{2570}\u{2500}\n\n\u{2502} </pre>\n\n\u{2502} \u{2022} x\n\n\u{2502} \u{256d}\u{2500} code\n\u{2502} \u{2570}\u{2500}\n\n\u{256d}\u{2500} text\n- \n\n---\n\u{2570}\u{2500}";
        assert_eq!(strip_ansi(&renderer.render_markdown(markdown)), expected);
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected);
    }

    #[test]
    fn streamed_single_unresolved_reference_label_resolves_against_later_definition_at_end() {
        let renderer = TerminalRenderer::new();
        let markdown = "  [z]: /c\n- > y\n\t[x]: /d\n  \ntext\n    [z]: /g\n\n> \t```\n\t```x\n  > [z]: /e\n</pre>\n> \t- x\n  > \t```\n\t- \n   \n\t---\n[x]: /a\n";
        let expected = "\u{2022} \n\u{2502} y\n\u{2502} [x](/a): /d\n\ntext\n[z](/c): /g\n\n\u{2502} \u{256d}\u{2500} code\n\u{2502} \u{2570}\u{2500}\n\n\u{256d}\u{2500} text\n```x\n\u{2570}\u{2500}\n\n\u{2502} </pre>\n\n\u{2502} \u{2022} x\n\n\u{2502} \u{256d}\u{2500} code\n\u{2502} \u{2570}\u{2500}\n\n\u{256d}\u{2500} text\n- \n\n---\n\u{2570}\u{2500}";
        assert_eq!(strip_ansi(&renderer.render_markdown(markdown)), expected);
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
    }

    #[test]
    fn streamed_later_reference_definition_after_quote_and_html_block_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "- > y\n\t[x]: /d\n  \ntext\n    [z]: /g\n\n> \t```\n\t```x\n  > [z]: /e\n</pre>\n> \t- x\n  > \t```\n\t- \n   \n\t---\n";
        let expected = "\u{2022} \n\u{2502} y\n\u{2502} [x]: /d\n\ntext\n[z](/e): /g\n\n\u{2502} \u{256d}\u{2500} code\n\u{2502} \u{2570}\u{2500}\n\n\u{256d}\u{2500} text\n```x\n\u{2570}\u{2500}\n\n\u{2502} </pre>\n\n\u{2502} \u{2022} x\n\n\u{2502} \u{256d}\u{2500} code\n\u{2502} \u{2570}\u{2500}\n\n\u{256d}\u{2500} text\n- \n\n---\n\u{2570}\u{2500}";
        assert_eq!(strip_ansi(&renderer.render_markdown(markdown)), expected);
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected);
    }

    #[test]
    fn streamed_indented_ordered_item_and_fence_after_quote_list_and_double_tab_matches_one_shot_rendering(
    ) {
        let renderer = TerminalRenderer::new();
        let markdown = "> \t- x\n> x\n  > \t```\n\t\t1. y\n  \n    ```x\n";
        let expected = "\u{2502} \u{2022} x\n\u{2502} x\n\n\u{2502} \u{256d}\u{2500} code\n\u{2502} \u{2570}\u{2500}\n\n\u{256d}\u{2500} text\n\t1. y\n\n```x\n\u{2570}\u{2500}";
        assert_eq!(strip_ansi(&renderer.render_markdown(markdown)), expected);
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
    }

    #[test]
    fn streamed_indented_thematic_break_after_nested_dash_item_and_blank_matches_one_shot_rendering(
    ) {
        let renderer = TerminalRenderer::new();
        let markdown = "- \t- x\n   \n      ---\n   <div>\n1.\t- \n\t---\n  </div>\n1. - x\n   ---\n1. > \n  \n---\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        assert_eq!(
            expected,
            "\u{2022} \n  \u{2022} x\n\n   <div>\n1.\t- \n\t---\n  </div>\n1. - x\n   ---\n1. > \n\n---"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
    }

    #[test]
    fn streamed_dash_after_ordered_quote_fence_and_indented_div_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "1. >\t```\n   ---\n  - nested\n   <div>\n- \t- x\n   \n      ---\n   <div>\n1.\t- \n\t---\n  </div>\n1. - x\n   ---\n1. > \n  \n---\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        assert_eq!(
            expected,
            "1. \n\n\u{2502} \u{256d}\u{2500} code\n\u{2502} \u{2570}\u{2500}\n\n\u{2022} nested\n\n   <div>\n- \t- x\n\n\u{256d}\u{2500} text\n  ---\n\u{2570}\u{2500}\n\n   <div>\n1.\t- \n\t---\n  </div>\n1. - x\n   ---\n1. > \n\n---"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
    }

    #[test]
    fn streamed_repeated_nested_quote_fences_normalize_earlier_opener_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "- \t- x\n   \n      ---\n   <div>\n1.\t- \n\t---\n  </div>\n1. - x\n   ---\n1. > \n  \n---\n-\t> \n    ~~~\n1. - x\n   ---\n\t```\n---\n\t\t\n  - \n    ~~~\n    x\n  [z]: /l\n-\t> \n    ~~~\n1. - x\n   ---\n\t```\n---\n   \n1. - x\n\t[z]: /h\n- > y\n\t[x]: /d\n  \ntext\n    [z]: /g\n\n> \t```\n\t```x\n  > [z]: /e\n</pre>\n> \t- x\n  > \t```\n\t- \n   \n\t---\n\t```\n-\t> \n    ~~~\n1. - x\n   ---\n\t```\n---\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
    }

    #[test]
    fn streamed_repeated_nested_quote_fences_widen_trailing_fence_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "\t```\n---\n\t\t\n  - \n    ~~~\n    x\n  [z]: /l\n-\t> \n    ~~~\n1. - x\n   ---\n\t```\n---\n   \n1. - x\n\t[z]: /h\n- > y\n\t[x]: /d\n  \ntext\n    [z]: /g\n\n> \t```\n\t```x\n  > [z]: /e\n</pre>\n> \t- x\n  > \t```\n\t- \n   \n\t---\n\t```\n-\t> \n    ~~~\n1. - x\n   ---\n\t```\n---\n-\t> \n    ~~~\n1. - x\n   ---\n\t```\n---\n\t\t\n  - \n    ~~~\n    x\n  [z]: /l\n-\t> \n    ~~~\n1. - x\n   ---\n\t```\n---\n\t```\n---\n\t\t\n  - \n    ~~~\n    x\n  [z]: /l\n-\t> \n    ~~~\n1. - x\n   ---\n\t```\n---\n   \n1. - x\n\t[z]: /h\n- > y\n\t[x]: /d\n  \ntext\n    [z]: /g\n\n> \t```\n\t```x\n  > [z]: /e\n</pre>\n> \t- x\n  > \t```\n\t- \n   \n\t---\n\t```\n-\t> \n    ~~~\n1. - x\n   ---\n\t```\n---\n-\t> \n    ~~~\n1. - x\n   ---\n\t```\n---\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
    }

    #[test]
    fn streamed_nested_dash_item_after_indented_fence_and_leading_space_matches_one_shot_rendering()
    {
        let renderer = TerminalRenderer::new();
        let markdown = "  -   \n\t\t```| a |\n\t\t```\n \t-\t|---|\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        assert_eq!(
            expected,
            "\u{2022} \n\n\u{256d}\u{2500} text\n```| a |\n```\n\u{2570}\u{2500}\n\n  \u{2022} |---|"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
    }

    #[test]
    fn streamed_blockquote_list_tilde_line_after_whitespace_blank_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "> - </pre>\n    > ~~~a\tb\n   \n\t ~~~x| a |\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
    }

    #[test]
    fn streamed_ordered_item_fence_lines_after_html_block_blank_keep_single_text_block_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "  1. - <!--\n          text\n \t- - y\n\t    \t\n\t > ```\t\n\t\t~~~| a |\n \t> ```y\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
    }

    #[test]
    fn streamed_nested_code_item_continuation_before_indented_div_keeps_single_text_block_rendering(
    ) {
        let renderer = TerminalRenderer::new();
        let markdown = "   - - ```\n\t\t[z]: /l\n \t1) # h\n\t ~~~x[z]: /l\n    <div>\n";
        // The four-space indented `<div>` line lazily continues the block
        // opened at the dedented `1) # h` line, so the streamed renderer must
        // keep one text block instead of closing it before `<div>`.
        let expected = "\u{2022} \n  \u{2022} \n\n\u{256d}\u{2500} code\n [z]: /l\n\u{2570}\u{2500}\n\n\u{256d}\u{2500} text\n1) # h\n ~~~x[z]: /l\n<div>\n\u{2570}\u{2500}";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            expected,
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_ordered_item_html_comment_continuation_after_indented_backticks_matches_one_shot_rendering(
    ) {
        let renderer = TerminalRenderer::new();
        let markdown = "  1. ***\n\t\t1) \n \t><!--\n      ```---\n \t># h\n";
        let expected =
            "1. \n---\n\n  1. \n\n\u{256d}\u{2500} text\n><!--\n  ```---\n># h\n\u{2570}\u{2500}";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            expected,
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_blockquote_thematic_break_in_ordered_item_after_tab_dash_matches_one_shot_rendering(
    ) {
        let renderer = TerminalRenderer::new();
        let markdown = " -\ty\n    1. > ---\n \t```a\tb\n---\n";
        let expected = "\u{2022} y\n  1. \n\n\u{256d}\u{2500} a\tb\n\u{2570}\u{2500}\n\n---";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            expected,
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_ordered_item_after_indented_tilde_continuation_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "   - y\n\t\t> </pre>\n\t\t> - | a |\n\t1) \n      ~~~|---|\n \t1.\ty\n";
        let expected = "\u{2022} y\n\n\u{2502} </pre>\n\u{2502} - | a |\n\n\u{256d}\u{2500} text\n1) \n  ~~~|---|\n1.\ty\n\u{2570}\u{2500}";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            expected,
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_nested_ordered_items_dash_after_html_comment_continuation_matches_one_shot_rendering(
    ) {
        let renderer = TerminalRenderer::new();
        let markdown = "  1. - \n\t\t1.\t  \n \t1) |---|\n\t ```-->\n\t---\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        assert_eq!(
            expected,
            "1. \n  \u{2022} \n    1. \n\n\u{256d}\u{2500} text\n1) |---|\n ```-->\n---\n\u{2570}\u{2500}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
    }

    #[test]
    fn streamed_nested_dash_items_tilde_fence_like_line_after_indented_backticks_matches_one_shot_rendering(
    ) {
        let renderer = TerminalRenderer::new();
        let markdown = "   - - \t\n\t     </pre>\n\t1. - \t\n\t ```x\t\n    ~~~```\n";
        let expected = "\u{2022} \n  \u{2022} \n\n  </pre>\n\n\u{256d}\u{2500} text\n1. - \t\n ```x\t\n~~~```\n\u{2570}\u{2500}";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            expected,
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_quote_backticks_after_indented_tilde_continuation_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "   1.\t# h\n\t\t</pre>\n      1.\t# h\n   \t\t~~~\n    > ```<div>\n";
        let expected = "1. \n\nh\n\n</pre>\n\n\u{256d}\u{2500} text\n  1.\t# h\n\t~~~\n> ```<div>\n\u{2570}\u{2500}";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            expected,
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_ordered_item_blockquote_div_after_tilde_continuation_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "  1. > <!--\n    \t</pre>\n    -\t# h\n      ~~~xz\n\t> <div>\n";
        let expected = "1. \n\n\u{2502} <!--\n\n   </pre>\n\n\u{256d}\u{2500} text\n-\t# h\n  ~~~xz\n> <div>\n\u{2570}\u{2500}";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            expected,
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_blockquote_list_items_tilde_line_after_indented_backticks_matches_one_shot_rendering(
    ) {
        let renderer = TerminalRenderer::new();
        let markdown = "   - > <div>\n      > - y\n \t1) # h\n\t ```|---|\n \t~~~x| a |\n";
        let expected = "\u{2022} \n\n\u{2502} <div>\n\u{2502} - y\n\n\u{256d}\u{2500} text\n1) # h\n ```|---|\n~~~x| a |\n\u{2570}\u{2500}";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            expected,
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_blockquote_heading_then_nested_fences_tilde_line_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "  1. z\n      - > y\n      > \t# h\n \t1) z\n\t - - ```\n    ~~~x-->\n";
        let expected = "1. z\n  \u{2022} \n\u{2502} y\n\n\u{2502} \u{256d}\u{2500} text\n\u{2502} # h\n\u{2502} \u{2570}\u{2500}\n\n\u{256d}\u{2500} text\n1) z\n - - ```\n~~~x-->\n\u{2570}\u{2500}";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            expected,
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_table_quote_and_nested_fence_ordered_item_continuation_matches_one_shot_rendering()
    {
        let renderer = TerminalRenderer::new();
        let markdown = "   - |---|\n   \t\t|---|\n    >z\n\t - > x\n      ```xa\tb\n\t1. - <div>\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        assert_eq!(
            expected,
            "\u{2022} \n\u{2502} --- \u{2502}\n\u{2502}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2502}\n\n\u{256d}\u{2500} text\n>z\n - > x\n  ```xa\tb\n1. - <div>\n\u{2570}\u{2500}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_forward_reference_inside_blockquote_list_item_with_trailing_ordered_definition_matches_one_shot_rendering(
    ) {
        let renderer = TerminalRenderer::new();
        let markdown = "  - # h\n\t1.\t```\n   - - |---|\n \t> - [x]: /a\n\t ```| a |\n    ```a\tb\n   1. - ~~~\n\t >|---|\n1. [x]: /a\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        assert!(
            expected.contains("> - [x](/a): /a"),
            "expected resolved shortcut reference in {expected:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
    }

    #[test]
    fn streamed_indented_backtick_info_line_continuation_keeps_single_text_block_matches_one_shot_rendering(
    ) {
        let renderer = TerminalRenderer::new();
        let markdown = " 1. - [x]: /a\n\t\t- - ---\n\t\t    |---|\nx\n\t ```x|---|\n text\n";
        let expected = "1. \n  \u{2022} \n---\n\n\u{256d}\u{2500} text\n  |---|\n\u{2570}\u{2500}\n\nx\n```x|---|\ntext";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            expected,
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_ordered_item_after_blockquote_list_keeps_nested_indent_matches_one_shot_rendering()
    {
        let renderer = TerminalRenderer::new();
        let markdown = "-\t\n\t\t~~~xx\n\t \n  > - z\n \n   1. > y\n";
        let expected = "\u{2022} \n\n\u{256d}\u{2500} text\n  ~~~xx\n\u{2570}\u{2500}\n\n\u{2502}   \u{2022} z\n\n  1. \n\u{2502} y";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            expected,
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_blank_line_before_ordered_tilde_item_keeps_single_text_block_matches_one_shot_rendering(
    ) {
        let renderer = TerminalRenderer::new();
        let markdown = "   > - z\n  > \t---\n          z\n  \n \t1.\t~~~\n";
        let expected = "\u{2502} \u{2022} \n\n\u{2502} z\n\n\u{256d}\u{2500} text\n      z\n\n1.\t~~~\n\u{2570}\u{2500}";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            expected,
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_blank_line_before_indented_definition_keeps_single_text_block_matches_one_shot_rendering(
    ) {
        let renderer = TerminalRenderer::new();
        let markdown = "   > - ```\n\t> \t[x]: /a\n \t-\t[z]: /l\n  \n\t[x]: /a\n";
        let expected = "\u{2502} \u{2022} \n\n\u{2502} \u{256d}\u{2500} code\n\u{2502}  [x]: /a\n\u{2502} \u{2570}\u{2500}\n\n\u{256d}\u{2500} text\n-\t[z]: /l\n\n[x]: /a\n\u{2570}\u{2500}";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            expected,
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_ordered_item_blank_content_after_tilde_line_keeps_single_text_block_matches_one_shot_rendering(
    ) {
        let renderer = TerminalRenderer::new();
        let markdown = "   - > ```\n      1) \n    > \t***\n\t ~~~|---|\n    1) \t\n";
        let expected = "\u{2022} \n\n\u{2502} \u{256d}\u{2500} code\n\u{2502} \u{2570}\u{2500}\n\n  1. \n\n\u{256d}\u{2500} text\n> \t***\n ~~~|---|\n1) \t\n\u{2570}\u{2500}";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            expected,
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_tilde_line_after_backtick_tab_continuation_keeps_single_text_block_matches_one_shot_rendering(
    ) {
        let renderer = TerminalRenderer::new();
        let markdown = "  1. - # h\n\t\t1.   \n\t- - y\n\t ```\t\n\t~~~xx\n";
        let expected = "1. \n  \u{2022} \n\nh\n\n    1. \n\n\u{256d}\u{2500} text\n- - y\n ```\t\n~~~xx\n\u{2570}\u{2500}";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            expected,
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_indented_quote_after_ordered_item_keeps_single_text_block_matches_one_shot_rendering(
    ) {
        let renderer = TerminalRenderer::new();
        let markdown = "  ># h\n \t>[z]: /l\n \t-\t|---|\n\t> - |---|\n\t 1) z\n\n\t\t> |---|\n";
        let expected = "\u{2502} h\n\n\u{2502} \u{2502} - \u{2502} --- \u{2502}\n\u{2502} \u{2502}\u{2500}\u{2500}\u{2500}\u{253c}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2502}\n\n\u{256d}\u{2500} text\n 1) z\n\n\t> |---|\n\u{2570}\u{2500}";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            expected,
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_paragraph_html_metadata_tail_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "para\n1) \n</pre>\n1. - x\n   ---\n1. > \n  \n---\n";
        let expected = "para\n1)\n</pre>\n\n1. \n  \u{2022} x\n2. \n\n---";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            expected,
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_trailing_indented_definition_after_tilde_continuation_keeps_code_content_matches_one_shot_rendering(
    ) {
        let renderer = TerminalRenderer::new();
        let markdown = "- > > \n\t```x\n1) \n\t\t\n   ```\n  [z]: /c\n";
        let expected = "\u{2022} \n\n\u{256d}\u{2500} x\n\u{2570}\u{2500}\n\n1. \n\n\u{256d}\u{2500} code\n[z]: /c\n\u{2570}\u{2500}";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            expected,
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }
    #[test]
    fn streamed_indented_tilde_line_after_fence_sequence_keeps_code_content_matches_one_shot_rendering(
    ) {
        let renderer = TerminalRenderer::new();
        let markdown = "1.\t```\n```x***\n```x\n   ``````\n   ```  \n \t> ~~~</pre>\n";
        let expected = "1. \n\n\u{256d}\u{2500} code\n\u{2570}\u{2500}\n\n\u{256d}\u{2500} x***\n```x\n\u{2570}\u{2500}\n\n\u{256d}\u{2500} code\n > ~~~</pre>\n\u{2570}\u{2500}";
        let one_shot = strip_ansi(&renderer.render_markdown(markdown));
        assert_eq!(one_shot, expected, "one-shot: {markdown:?}");
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_indented_backtick_line_after_blockquote_list_blank_keeps_single_text_block_matches_one_shot_rendering(
    ) {
        let renderer = TerminalRenderer::new();
        let markdown =
            "1. >\t```\n> \t- x\n</pre>\n> \t- x\n> x\n  > \t```\n\t\t1. y\n  \n    ```x\n";
        let expected = "1. \n\n\u{2502} \u{256d}\u{2500} code\n\u{2502} \u{2570}\u{2500}\n\n\u{2502} \u{2022} x\n\u{2502} </pre>\n\u{2502} \u{2022} x\n\u{2502} x\n\n\u{2502} \u{256d}\u{2500} code\n\u{2502} \u{2570}\u{2500}\n\n\u{256d}\u{2500} text\n\t1. y\n\n```x\n\u{2570}\u{2500}";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            expected,
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }
    #[test]
    fn streamed_indented_backtick_info_after_backtick_continuation_keeps_single_text_block_matches_one_shot_rendering(
    ) {
        let renderer = TerminalRenderer::new();
        let markdown =
            "   - > [x]: /a\n      > - | a |\n      > \t***\n    1. - -->\n     ```\n \t```~~~\n";
        let expected = "\u{2022} \n\u{2502}   \u{2022} | a |\n\u{2502} ---\n\n\u{256d}\u{2500} text\n1. - -->\n ```\n```~~~\n\u{2570}\u{2500}";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            expected,
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_indented_thematic_break_after_empty_list_item_renders_like_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "\t```\n---\n\t```\n---\n  [z]: /c\n</pre>\n1.\t- \n\t---\n  </div>\n1. - x\n   ---\n1. > \n  \n---\n";
        let expected = "\u{256d}\u{2500} text\n```\n\u{2570}\u{2500}\n\n\t```\n</pre>\n\n1. \n  \u{2022} \n\n  </div>\n1. - x\n   ---\n1. > \n\n---";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            expected,
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_tab_indented_dash_quote_table_after_blank_renders_list_item_matches_one_shot_rendering(
    ) {
        let renderer = TerminalRenderer::new();
        let markdown = "1. >   \n   > - a\tb\n   >|---|\n  x\n \n\t - > | a |\n";
        let expected = "1. \n│   • a\tb\n│ |---|\n│ x\n\n  • \n│ | a |";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            expected,
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_indented_backtick_info_after_blockquote_definition_starts_code_block_matches_one_shot_rendering(
    ) {
        let renderer = TerminalRenderer::new();
        let markdown = "- > > \n  [z]: /c\n\t\t~~~\ntext  \n\t\t1. y\n  \n    ```x\n";
        let expected = "\u{2022} \n\n~~~\ntext\n1. y\n\n\u{256d}\u{2500} x\n\u{2570}\u{2500}";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            expected,
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_tab_indented_reference_definition_after_html_block_is_suppressed_matches_one_shot_rendering(
    ) {
        let renderer = TerminalRenderer::new();
        let markdown = "1. >\n    [ref]: /u\n    - \n</pre>\n\n\t[x]: /d\n";
        let expected = "1. \n\n-\n</pre>";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            expected,
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_backtick_fence_line_after_ordered_reference_sequence_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "[x]: /a\n2) y\n  \n    ```x\n\t```x\n</pre>\n   \n\t```\n\t```\n";
        let expected = "2) y\n\n\u{256d}\u{2500} text\n````x\n```x\n\u{2570}\u{2500}\n\n</pre>\n\n\u{256d}\u{2500} text\n```\n````\n\u{2570}\u{2500}";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            expected,
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_thematic_break_inside_footnote_definition_keeps_single_text_block_matches_one_shot_rendering(
    ) {
        let renderer = TerminalRenderer::new();
        let markdown = "---\nx\n---\n[ref]: /u\n[^1]:\t\n\t- \n   \n\t---\n";
        let expected = "x\n\n\u{256d}\u{2500} text\n- \n\n---\n\u{2570}\u{2500}";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            expected,
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_inline_tab_footnote_definition_before_thematic_break_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "---\nx\n---\n[ref]: /u\n[^1]:\t\t- \n   \n\t---\n";
        let expected = "x\n\n\u{256d}\u{2500} text\n\t- \n\n---\n\u{2570}\u{2500}";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            expected,
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_blank_line_before_tab_indented_text_keeps_single_text_block_matches_one_shot_rendering(
    ) {
        let renderer = TerminalRenderer::new();
        let markdown = "   > - ```\n   > \ta\tb\n\t1) ***\n\n \ta\tb\n";
        let expected = "\u{2502} \u{2022} \n\n\u{2502} \u{256d}\u{2500} code\n\u{2502}  a\tb\n\u{2502} \u{2570}\u{2500}\n\n\u{256d}\u{2500} text\n1) ***\n\na\tb\n\u{2570}\u{2500}";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            expected,
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_backtick_line_after_ordered_list_blank_keeps_single_text_block_matches_one_shot_rendering(
    ) {
        let renderer = TerminalRenderer::new();
        let markdown = "  > [z]: /e\n+++\n\t\t1. y\n  \n    ```x\n+++\n</pre>\n1. > x\n  > \t```\n\t\t1. y\n  \n    ```x\n";
        let expected = "\u{2502} +++\n\u{2502} 1. y\n\n\u{256d}\u{2500} text\n```x\n\u{2570}\u{2500}\n\n+++\n</pre>\n\n1. \n\u{2502} x\n\n\u{2502} \u{256d}\u{2500} text\n\u{2502} ```\n\u{2502} \u{2570}\u{2500}\n\n\u{256d}\u{2500} text\n\t1. y\n\n```x\n\u{2570}\u{2500}";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            expected,
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_nested_fence_rewrite_after_tab_indented_closer_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "1.\n   ```\n|\n\t```\n   ```\n\t```x\n    ```x\n   ```\n\t```\n-\n   ~~~\n   ~~~\n\t```\n--\n";
        let expected = "1. \n\n\u{256d}\u{2500} code\n\u{2570}\u{2500}\n\n|\n```\n\n\u{256d}\u{2500} code\n ````x\n ```x\n```\n ````\n-\n~~~\n~~~\n `````\n--\n\u{2570}\u{2500}";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            expected,
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_tilde_line_indentation_stripped_like_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown =
            "  > - x\n \t- y\n > \t|---|\n </pre>\n-\t\n \t1. > [x]: /a\n  \n      ~~~-->\n";
        let expected = "\u{2502} \u{2022} x\n\u{2502} - y\n\u{2502} |---|\n\u{2502} </pre>\n\n\u{2022} \n  1. \n\n\u{256d}\u{2500} text\n~~~-->\n\u{2570}\u{2500}";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            expected,
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_tilde_html_block_content_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "<div>\n~~~\n\ntext\n\n```\n```\n~~~\n";
        let expected = "<div>\n~~~~\n\ntext\n\n\u{256d}\u{2500} code\n\u{2570}\u{2500}\n\n\u{256d}\u{2500} code\n\u{2570}\u{2500}";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            expected,
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");

        let reproducer = "   <div>\n~~~\n1. - x\n\t[z]: /h\n- > y\n\t[x]: /d\n  \ntext\n    [z]: /g\n\n> \t```\n\t```x\n  > [z]: /e\n</pre>\n> \t- x\n  > \t```\n\t- \n   \n\t---\n| a |\n\n```\n1. >\t```\n| a | b |\n\t```\n   ```\n~~~\n";
        let one_shot = strip_ansi(&renderer.render_markdown(reproducer));
        assert!(
            one_shot.starts_with("   <div>\n~~~~\n"),
            "one-shot: {reproducer:?}\n{one_shot}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in reproducer.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), one_shot, "streamed: {reproducer:?}");
    }

    #[test]
    fn streamed_indented_list_line_after_unclosed_backtick_fence_line_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "  > -   \n\t1) x\n  > \tz\n </pre>\n   ```---\n ```  \n      - <div>\n";
        let expected = "\u{2502} \u{2022} \n\n\u{256d}\u{2500} text\n1) x\n\u{2570}\u{2500}\n\n\u{2502} \u{256d}\u{2500} text\n\u{2502} z\n\u{2502} \u{2570}\u{2500}\n\n </pre>\n   ```---\n ```  \n      - <div>";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            expected,
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_thematic_break_after_nested_list_item_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "  [z]: /c\n- > y\n\t[x]: /d\n  \ntext\n    [z]: /g\n\n> \t```\n\t```x\n  > [z]: /e\n</pre>\n> \t- x\n  > \t```\n\t- \n   \n\t---\n[x]: /a\n\t[z]: /h\n   - \n</pre>\n1. - x\n   ---\n1. > \n  \n---\n";
        let expected = "\u{2022} \n\u{2502} y\n\u{2502} [x](/a): /d\n\ntext\n[z](/c): /g\n\n\u{2502} \u{256d}\u{2500} code\n\u{2502} \u{2570}\u{2500}\n\n\u{256d}\u{2500} text\n```x\n\u{2570}\u{2500}\n\n\u{2502} </pre>\n\n\u{2502} \u{2022} x\n\n\u{2502} \u{256d}\u{2500} code\n\u{2502} \u{2570}\u{2500}\n\n\u{256d}\u{2500} text\n- \n\n---\n\u{2570}\u{2500}\n\n-\n</pre>\n\n1. \n  \u{2022} x\n2. \n\n---";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            expected,
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_tilde_fence_after_html_block_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        for markdown in [
            "</pre>\n  ~~~\n\t\t\n---\n   \n---\n```\n   ```\n~~~\n",
            "</pre>\n  ~~~\n\t```\n---\n\t\t\n  - \n    ~~~\n    x\n  [z]: /l\n-\t> \n    ~~~\n1. - x\n   ---\n\t```\n---\n   \n1. - x\n\t[z]: /h\n- > y\n\t[x]: /d\n  \ntext\n    [z]: /g\n\n> \t```\n\t```x\n  > [z]: /e\n</pre>\n> \t- x\n  > \t```\n\t- \n   \n\t---\n\t```\n-\t> \n    ~~~\n1. - x\n   ---\n\t```\n---\n```\n1. >\t```\n| a | b |\n\t```\n   ```\n~~~\n",
        ] {
            let one_shot = strip_ansi(&renderer.render_markdown(markdown));
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(strip_ansi(&output), one_shot, "streamed: {markdown:?}");
        }
    }

    #[test]
    fn streamed_thematic_break_in_quoted_list_continuation_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "1. >\t```\n    - \n      ---\n\t```\n---\n";
        let expected = "1. \n\n\u{2502} \u{256d}\u{2500} code\n\u{2502} \u{2570}\u{2500}\n\n  \u{2022} \n\n\u{256d}\u{2500} code\n\u{2570}\u{2500}\n\n---";
        let one_shot = strip_ansi(&renderer.render_markdown(markdown));
        assert_eq!(one_shot, expected, "one-shot: {markdown:?}");
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_forward_reference_in_blockquote_before_list_and_fence_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let reproducer = "> [ref]\n  \n  > q\n1. item\n``` js\n````\n[ref]: /url \"t\"\n";
        let expected = "\u{2502} [ref](/url)\n\n\u{2502} q\n\n1. item\n\n\u{256d}\u{2500} js\n\u{2570}\u{2500}";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(reproducer)),
            expected,
            "one-shot: {reproducer:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in reproducer.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {reproducer:?}");
    }

    #[test]
    fn streamed_forward_reference_in_blockquote_before_tilde_fence_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let reproducer = "> [ref] text\n \n  ~~~\ncode\n~~~\n[ref]: /url\n";
        let expected = "\u{2502} [ref](/url) text\n\n\u{256d}\u{2500} code\ncode\n\u{2570}\u{2500}";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(reproducer)),
            expected,
            "one-shot: {reproducer:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in reproducer.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {reproducer:?}");
    }

    #[test]
    fn streamed_forward_reference_before_indented_code_and_tilde_fence_matches_one_shot_rendering()
    {
        let renderer = TerminalRenderer::new();
        let markdown = "[ref] text\n \n     code\n  ~~~\n~~~\n\n[ref]: /url\n";
        let expected = "[ref](/url) text\n\n\u{256d}\u{2500} text\n code\n\u{2570}\u{2500}\n\n\u{256d}\u{2500} code\n\u{2570}\u{2500}";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            expected,
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_trailing_html_after_tilde_fence_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "  - \t    code\n</pre>\n~~~text\n- item\n# heading\n~~~\n<?xml";
        let expected = "\u{2022} \n\n\u{256d}\u{2500} text\n    code\n\u{2570}\u{2500}\n\n</pre>\n~~~text\n- item\n# heading\n~~~\n<?xml";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            expected,
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_trailing_html_after_wide_padded_list_item_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "   - \t    code\n</pre>\n~~~text\n- item\n# heading\n~~~\n<?xml";
        let expected = "\u{2022} \n\n\u{256d}\u{2500} text\n   code\n\u{2570}\u{2500}\n\n</pre>\n~~~text\n- item\n# heading\n~~~\n<?xml";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            expected,
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_forward_reference_before_table_and_fence_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "[ref]\n \n  > q\n| 1 | 2 |\n``` js\n````\n[ref]: /url \"t\"";
        let expected = "[ref](/url)\n\n\u{2502} q\n\u{2502} | 1 | 2 |\n\n\u{256d}\u{2500} js\n\u{2570}\u{2500}";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            expected,
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_definition_continuation_after_inline_footnote_list_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "[^1]:2. item\n  \n  : more\n  \n  : more\n";
        let expected = "2. item\n\n: more\n\n: more";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            expected,
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_forward_reference_before_second_paragraph_indented_code_matches_one_shot_rendering()
    {
        let renderer = TerminalRenderer::new();
        let markdown =
            "Use a[0] as an index.\n\nNext paragraph.\n\n    code\n[0]: /url\n\nFinal paragraph.\n";
        let expected = "Use a[0](/url) as an index.\n\nNext paragraph.\n\n\u{256d}\u{2500} text\ncode\n\u{2570}\u{2500}\n\nFinal paragraph.";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            expected,
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_forward_reference_before_indented_code_and_definition_item_matches_one_shot_rendering(
    ) {
        let renderer = TerminalRenderer::new();
        let markdown = "[ref] text\n\n    code\n  : more\n  ~~~\n~~~\n\n[ref]: /url\n";
        let expected = "[ref](/url) text\n\n╭─ text\ncode\n╰─\n\n: more\n\n╭─ code\n╰─";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            expected,
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_nested_tilde_fence_in_html_block_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "  > [z]: /e\n   <div>\n~~~\n1. - x\n\t[z]: /h\n- > y\n\t[x]: /d\n  \ntext\n    [z]: /g\n\n   > \t```\n\t```x\n  > [z]: /e\n</pre>\n> \t- x\n  > \t```\n\t- \n   \n\t---\n| a |\n\n```\n1. >\t```\n| a | b |\n\t```\n   ```\n~~~\n";
        let expected = "   <div>\n~~~~\n1. - x\n\t[z]: /h\n- > y\n\t[x]: /d\n\ntext\n[z](/e): /g\n\n\u{2502} \u{256d}\u{2500} code\n\u{2502} \u{2570}\u{2500}\n\n\u{256d}\u{2500} text\n```x\n\u{2570}\u{2500}\n\n\u{2502} </pre>\n\n\u{2502} \u{2022} x\n\n\u{2502} \u{256d}\u{2500} code\n\u{2502} \u{2570}\u{2500}\n\n\u{256d}\u{2500} text\n- \n\n---\n\u{2570}\u{2500}\n\n| a |\n\n\u{256d}\u{2500} code\n1. >\t```\n| a | b |\n\t```\n\u{2570}\u{2500}\n\n\u{256d}\u{2500} code\n\u{2570}\u{2500}";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            expected,
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_rewritten_fence_keeps_trailing_paragraph_in_code_block_matches_one_shot_rendering()
    {
        let renderer = TerminalRenderer::new();
        let markdown =
            "1.\n   ```\n|\n\t```\n   ```\n    ```x\n   ```\n```\n-\n   ~~~\n   ~~~\n\t```\n--\n";
        let expected = "1. \n\n\u{256d}\u{2500} code\n\u{2570}\u{2500}\n\n|\n```\n\n\u{256d}\u{2500} code\n ```x\n```\n```\n-\n~~~\n~~~\n ````\n--\n\u{2570}\u{2500}";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            expected,
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_forward_reference_after_quoted_list_item_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "  [z]: /c\n- > y\t[x]: /d\n  \ntext\n    [z]: /g\n\n> \t```\n\t```x\n  > [z]: /e\n</pre>\n> \t- x\n  \n  > \t```\n\t- \n   \n\t---\n[x]: /a\n";
        let expected = "\u{2022} \n\u{2502} y\t[x](/a): /d\n\ntext\n[z](/c): /g\n\n\u{2502} \u{256d}\u{2500} code\n\u{2502} \u{2570}\u{2500}\n\n\u{256d}\u{2500} text\n```x\n\u{2570}\u{2500}\n\n\u{2502} </pre>\n\n\u{2502} \u{2022} x\n\n\u{2502} \u{256d}\u{2500} text\n\u{2502} ```\n\u{2502} \u{2570}\u{2500}\n\n\u{256d}\u{2500} text\n- \n\n---\n\u{2570}\u{2500}";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            expected,
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_inline_footnote_list_continuation_after_paragraph_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "| a\\|b | c |\n[^1]:2. item\n        ```\n2. a\n\n    code\n";
        let expected = "| a|b | c |\n\n2. item\n```\n\n3. a\n\ncode";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            expected,
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_definition_after_nested_list_fence_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "- ```\n> foo\n- ```\n  ```\n  : more\na\n";
        let expected = "\u{2022} \n\n\u{256d}\u{2500} code\n\u{2570}\u{2500}\n\n\u{2502} foo\n\n\u{2022} \n\n\u{256d}\u{2500} code\n\u{2570}\u{2500}\n\n: more\na";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            expected,
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_forward_reference_across_quoted_fence_and_reference_definition_matches_one_shot_rendering(
    ) {
        let renderer = TerminalRenderer::new();
        let markdown = "  [z]: /c\n- > y\t[x]: /d\n  \ntext\n    [z]: /g\n2. b\n\n> \t```\n  [z]: /c\n  > [z]: /e\n</pre>\n> \t- x\n  \n  > \t```\n\t- \n   \n\t---\n[x]: /a\n";
        let expected = "\u{2022} \n\u{2502} y\t[x](/a): /d\n\ntext\n[z](/c): /g\n2. b\n\n\u{2502} \u{256d}\u{2500} code\n\u{2502} \u{2570}\u{2500}\n\n\u{2502} </pre>\n\n\u{2502} \u{2022} x\n\n\u{2502} \u{256d}\u{2500} text\n\u{2502} ```\n\u{2502} \u{2570}\u{2500}\n\n\u{256d}\u{2500} text\n- \n\n---\n\u{2570}\u{2500}";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            expected,
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_closing_html_tag_after_quoted_tab_list_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = ">   > -   \t1) x\n  > \tz\n </pre>\n   ```---\n ```  \n      - <div>\n";
        let expected = "\u{2502} \u{2502} \u{2022} \n\n\u{2502} \u{2502} \u{256d}\u{2500} text\n\u{2502} \u{2502} 1) x\n\u{2502} \u{2502} \u{2570}\u{2500}\n\n\u{2502} \u{256d}\u{2500} text\n\u{2502} z\n\u{2502} \u{2570}\u{2500}\n\n </pre>\n   ```---\n ```  \n      - <div>";
        let one_shot = strip_ansi(&renderer.render_markdown(markdown));
        assert_eq!(one_shot, expected, "one-shot: {markdown:?}");
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_container_fence_reopened_after_end_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "1. \n  : more\na\n   </pre>\n   ```\n  ```\n   ```\na\tb\n";
        let expected = "1. \n\n: more\na\n</pre>\n\n\u{256d}\u{2500} code\n\u{2570}\u{2500}\n\n\u{256d}\u{2500} code\na\tb\n\u{2570}\u{2500}";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            expected,
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_forward_reference_after_quoted_fence_and_inline_definition_text_matches_one_shot_rendering(
    ) {
        let renderer = TerminalRenderer::new();
        let markdown = "  [z]: /c\n- > y\t[x]: /d\n  \ntext\n    [z]: /g\n2. b\n\n> \t```\n  [z]: /c  > [z]: /e\n</pre>\n> \t- x\n  \n  > \t```\n\t- \n   \n\t---\n[x]: /a\n";
        let expected = "\u{2022} \n\u{2502} y\t[x](/a): /d\n\ntext\n[z](/c): /g\n2. b\n\n\u{2502} \u{256d}\u{2500} code\n\u{2502} \u{2570}\u{2500}\n\n[z](/c): /c  > [z](/c): /e\n</pre>\n\n\u{2502} \u{2022} x\n\n\u{2502} \u{256d}\u{2500} text\n\u{2502} ```\n\u{2502} \u{2570}\u{2500}\n\n\u{256d}\u{2500} text\n- \n\n---\n\u{2570}\u{2500}";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            expected,
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_forward_reference_before_paragraph_quote_and_fence_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown =
            "[ref]\n      code\n| a\\|b | c |\n\npara\n> q\n``` js\n````\n[ref]: /url \"t\"\n";
        let expected = "[ref](/url)\ncode\n| a|b | c |\n\npara\n\n│ q\n\n╭─ js\n╰─";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            expected,
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_footnote_then_ordered_list_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "---\n- item\n---\n[^2]:  [^1]:\n  \n1. \n[^2]:";
        let expected = "- item\n1.";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            expected,
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_chained_empty_footnote_inline_fence_keeps_trailing_line_matches_one_shot_rendering()
    {
        let renderer = TerminalRenderer::new();
        let markdown = "- \n[^2]:  [^1]:   ~~~\n</div>\n \n  : more\n";
        let expected = "\u{2022} \n\n\u{256d}\u{2500} code\n</div>\n\n: more\n\u{2570}\u{2500}";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            expected,
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_footnote_inline_tilde_fence_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let reproducer = "[^1]:~~~\n\n   ~~~\n";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(reproducer)),
            "\u{256d}\u{2500} code\n\n\u{2570}\u{2500}"
        );
        for markdown in [reproducer, "[^1]:~~~\n\n   ~~~\nAfter\n"] {
            let expected = strip_ansi(&renderer.render_markdown(markdown));
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_blockquote_reference_definition_with_lazy_title_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let reproducer =
            "See [docs][ref].\n\n> [ref]:\n>   https://example.com\n  \"Title\"\n\nAfter\n";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(reproducer)),
            "See [docs](https://example.com).\n\nAfter"
        );
        for markdown in [
            reproducer,
            "See [docs][ref].\n\n> [ref]: https://example.com\n> \"Title\"\n\nAfter\n",
            "See [docs][ref].\n\n>> [ref]:\n>>   https://example.com\n   \"Title\"\n\nAfter\n",
        ] {
            let expected = strip_ansi(&renderer.render_markdown(markdown));
            let mut state = MarkdownStreamState::default();
            let mut output = String::new();
            for chunk in markdown.split_inclusive('\n') {
                if let Some(rendered) = state.push(&renderer, chunk) {
                    output.push_str(&rendered);
                }
            }
            if let Some(rendered) = state.flush(&renderer) {
                output.push_str(&rendered);
            }
            assert_eq!(strip_ansi(&output), expected, "markdown: {markdown:?}");
        }
    }

    #[test]
    fn streamed_released_html_tilde_fence_before_indented_fence_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "  > [z]: /e\n   <div>\n~~~\n1. - x\n\t[z]: /h\n- > y\n\t[x]: /d\n  \ntext\n    [z]: /g\n\n     > \t```\n    ~~~\n\t```x\n  > [z]: /e\n</pre>\n> \t- x\n  > \t```\n\t- \n   \n\t---\n| a |\n\n```\n1. >\t```\n| a | b |\n[ref]: https://example.com\n\t```\n   ```\n~~~\n";
        let expected = "   <div>\n~~~~\n1. - x\n\t[z]: /h\n- > y\n\t[x]: /d\n\ntext\n[z](/e): /g\n\n╭─ text\n > \t```\n~~~\n```x\n╰─\n\n│ </pre>\n\n│ • x\n\n│ ╭─ code\n│ ╰─\n\n╭─ text\n- \n\n---\n╰─\n\n| a |\n\n╭─ code\n1. >\t```\n| a | b |\n[ref]: https://example.com\n\t```\n╰─\n\n╭─ code\n╰─";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            expected,
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_reference_definition_before_definition_list_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "a\n\n[ref]: https://x\n    \n: def\n\n[ref]";
        let expected = "a\ndef\n\n[ref](https://x)";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            expected,
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_metadata_indented_reference_definition_before_definition_list_matches_one_shot_rendering(
    ) {
        let renderer = TerminalRenderer::new();
        let markdown = "---\ntitle: y\n---\n[ref]: /url\n    [z]: /g\n\n  : x\n</pre>\n";
        let expected = "title: y\n: x\n</pre>";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            expected,
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_metadata_quoted_empty_footnote_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "---\n- item\n---\n> [^1]:\n  \n> quote\n";
        let expected = "- item\n│ quote";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            expected,
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_quoted_forward_reference_after_paragraphs_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "> [ref]\n\npara\n\npara\n  > [ref]: /url\n";
        let expected = "│ [ref](/url)\n\npara\n\npara";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            expected,
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_quoted_metadata_block_after_nested_quote_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "> > quote\n> ---\n> x\n\n...\n";
        let expected = "│ │ quote\n\n│ x\n\n\n...";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            expected,
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_footnote_indented_fence_before_paragraph_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "2) two\n[^1]:\t\t- \n   ```\n: \n \na b\n";
        let expected = "2. two\n\n\u{256d}\u{2500} text\n\t- \n\u{2570}\u{2500}\n\n\u{256d}\u{2500} code\n: \n\na b\n\u{2570}\u{2500}";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            expected,
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_indented_code_after_lazily_continued_quoted_table_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "  ># h\n \t>[z]: /l\n \t-\t|---|\n\t> - |---|\n\t 1) z\n\n \n\t\t> |---|\n";
        let expected = "\u{2502} h\n\n\u{2502} \u{2502} - \u{2502} --- \u{2502}\n\u{2502} \u{2502}\u{2500}\u{2500}\u{2500}\u{253c}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2502}\n\n\u{256d}\u{2500} text\n 1) z\n\n\n\t> |---|\n\u{2570}\u{2500}";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            expected,
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_html_block_fence_line_before_paragraphs_keeps_widened_opener_matching_one_shot_rendering(
    ) {
        let renderer = TerminalRenderer::new();
        let markdown = "<div>\n~~~\n\n\ntext\n\ntext\n```\n```\n~~~\n";
        let expected = "<div>\n~~~~\n\ntext\n\ntext\n\n\u{256d}\u{2500} code\n\u{2570}\u{2500}\n\n\u{256d}\u{2500} code\n\u{2570}\u{2500}";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            expected,
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_html_block_with_fence_like_content_before_fences_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "<div>\n   ~~~\n> [ref]\n\ntext\n\ntext\n```\n```\n~~~\n";
        let expected = "<div>\n   ~~~~\n> [ref]\n\ntext\n\ntext\n\n\u{256d}\u{2500} code\n\u{2570}\u{2500}\n\n\u{256d}\u{2500} code\n\u{2570}\u{2500}";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            expected,
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_quoted_definition_after_indented_paragraph_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown =
            "Use a[0] as an index.\n\nNext paragraph.\n\n  code\n> [0]: /url\n\nFinal paragraph.\n";
        let expected = "Use a[0](/url) as an index.\n\nNext paragraph.\n\ncode\n\nFinal paragraph.";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            expected,
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_html_block_fence_with_inner_fences_and_carried_list_fence_matches_one_shot_rendering(
    ) {
        let renderer = TerminalRenderer::new();
        let markdown = "- ```\n[x]: /a\n2) y\n  \n>\n\t```x\n    ```x\n</pre>\n   \n\t```\n\t```\n";
        let expected = "\u{2022} \n\n\u{256d}\u{2500} code\n\u{2570}\u{2500}\n\n2) y\n\n\u{256d}\u{2500} text\n````x\n```x\n\u{2570}\u{2500}\n\n</pre>\n\n\u{256d}\u{2500} text\n```\n````\n\u{2570}\u{2500}";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            expected,
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_ordered_list_continues_after_blockquote_lazy_setext_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "> foo\n===\n    more\n  : def\n2. b\n\n10. a\n";
        let expected = "\u{2502} foo\n\u{2502} ===\n\u{2502} more\n\u{2502} : def\n\n2. b\n\n3. a";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            expected,
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_quoted_list_metadata_delimiter_before_rule_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "> - \n>   ---\n    - nested\n  - item\n- [ ] task\n  \n---\n";
        let expected = "\u{2502} \u{2022} \n\n\u{256d}\u{2500} text\n- nested\n\u{2570}\u{2500}\n\n\u{2022} item\n\u{2022} [ ] task\n\n---";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            expected,
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_quoted_list_tab_then_metadata_delimiter_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "> \t- x\n> ---\n]]>\n____\n\n---\n";
        let expected = "\u{2502} \u{2022} x\n\n]]>\n\n---\n\n---";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            expected,
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_carried_open_fence_after_indented_paragraph_line_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "  > [z]: /e\n   <div>\n~~~\n\t[x]: /d\n  \ntext\n    [z]: /g\n\n  ---\n```\n   ```\n~~~\n";
        let expected = "   <div>\n~~~~\n\t[x]: /d\n\ntext\n[z](/e): /g\n\n---\n\n\u{256d}\u{2500} code\n\u{2570}\u{2500}\n\n\u{256d}\u{2500} code\n\u{2570}\u{2500}";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            expected,
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_definition_item_metadata_block_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "|---|---|\n: \n  ---\n  key: value\n  \n---\nAfter\n";
        let expected = "|---|---|\nkey: value\n\n---\n\nAfter";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            expected,
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_chained_footnote_indented_code_list_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "[^1]:[^1]:\t\t- \n2. item\n  \n  \n    : more\n  \n    : more\n";
        let expected = "\u{256d}\u{2500} text\n\t- \n\u{2570}\u{2500}\n\n2. \nitem\nmore\n\nmore";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            expected,
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_quoted_list_fence_then_indented_code_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "   > - ```\n\t> \t[x]: /a\n \t-\t[z]: /l\n  \n  \n\t[x]: /a\n\t[x]: /a\n";
        let expected = "\u{2502} \u{2022} \n\n\u{2502} \u{256d}\u{2500} code\n\u{2502}  [x]: /a\n\u{2502} \u{2570}\u{2500}\n\n\u{256d}\u{2500} text\n-\t[z]: /l\n\n\n[x]: /a\n[x]: /a\n\u{2570}\u{2500}";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            expected,
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_metadata_delimiter_reopens_after_list_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "- \n  +++\n    - nested\n+++\n  - item\n- [ ] task\n  \n+++\n";
        let expected = "\u{2022}   - nested\n\n  - item\n- [ ] task";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            expected,
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_widened_fence_around_tab_closer_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown =
            "1.\n   ```\n|\n\t```\n   ```\n    ```x   ```\n```\n-\n   ~~~\n   ~~~\n\t```\n--\n";
        let expected = "1. \n\n\u{256d}\u{2500} code\n\u{2570}\u{2500}\n\n|\n```\n\n\u{256d}\u{2500} code\n ```x   ```\n```\n-\n~~~\n~~~\n ````\n--\n\u{2570}\u{2500}";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            expected,
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_forward_reference_before_footnote_definition_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "Use a[0] as an index.\n\nNext paragraph.\n\n[^1]:\t\t- \n[0]: /url\n   \nFinal paragraph.\n";
        let expected = "Use a[0](/url) as an index.\n\nNext paragraph.\n\n\u{256d}\u{2500} text\n\t- \n\u{2570}\u{2500}\n\nFinal paragraph.";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            expected,
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_empty_definition_indented_code_then_metadata_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown =
            "|---|---|\n      code\n: \n      - <div>\n  ---\n  key: value\n  \n---\nAfter\n";
        let expected = "|---|---|\ncode\n\n\u{256d}\u{2500} text\n- <div>\n\u{2570}\u{2500}\n\nkey: value\n\n---\n\nAfter";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            expected,
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_quoted_metadata_after_empty_list_items_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "- \n- \n  > ---\n]]>\n____\n\n---\n";
        let expected = "\u{2022} \n\u{2022} \n\n]]>\n\n---\n\n---";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            expected,
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_quoted_ordered_item_metadata_opener_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "> 1.    ---\n     - nested\n   - item\n  > quote\n2. [ ] task\n   \n---\n";
        let expected = "\u{2502} 1. \n\n\u{256d}\u{2500} text\n - nested\n\u{2570}\u{2500}\n\n\u{2022} item\n\n\u{2502} quote\n\n2. [ ] task\n\n---";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            expected,
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_definition_indented_code_then_metadata_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown =
            "|---|---|\n      code\n:       - <div>\n  ---\n  key: value\n  \n---\nAfter\n";
        let expected = "|---|---|\ncode\n\n\u{256d}\u{2500} text\n  - <div>\n\u{2570}\u{2500}\n\nkey: value\n\n---\n\nAfter";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            expected,
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_quoted_empty_footnote_then_fence_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "a\n\n: def\n> [^1]:\n```\ncode\n```\n\nAfter";
        let expected = "a\ndef\n\n\u{2502} \u{256d}\u{2500} code\n\u{2502} \u{2570}\u{2500}\n\ncode\n\n\u{256d}\u{2500} code\n\nAfter\n\u{2570}\u{2500}";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            expected,
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_quoted_metadata_after_quoted_reference_definition_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "> [ref]: /url\n> ---\n[ref]: /url\n[^1]:\n<div>\n\n...";
        let expected = "<div>\n\n...";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            expected,
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_quoted_ordered_item_after_quoted_paragraph_metadata_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown =
            "> ===\n> 1.    ---\n     - nested\n   - item\n  > quote\n2. [ ] task\n   \n---\n";
        let expected = "\u{2502} ===\n\n\u{2502} 1. \n\n\u{256d}\u{2500} text\n - nested\n\u{2570}\u{2500}\n\n\u{2022} item\n\n\u{2502} quote\n\n2. [ ] task\n\n---";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            expected,
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_forward_reference_before_trailing_paragraph_and_fence_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "[ref] text\n \nAfter\n  ~~~\n~~~\nAfter\n\n[ref]: /url\n";
        let expected =
            "[ref](/url) text\n\nAfter\n\n\u{256d}\u{2500} code\n\u{2570}\u{2500}\n\nAfter";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            expected,
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_html_block_fence_like_content_before_list_fence_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "<div>\n   ~~~\n> [ref]\n\ntext\n- ```\ntext\n```\n```\n~~~\n";
        let expected = "<div>\n   ~~~~\n> [ref]\n\ntext\n\n\u{2022} \n\n\u{256d}\u{2500} code\n\u{2570}\u{2500}\n\ntext\n\n\u{256d}\u{2500} code\n\u{2570}\u{2500}\n\n\u{256d}\u{2500} code\n\u{2570}\u{2500}";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            expected,
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_quoted_list_paragraph_delimiter_lookalike_table_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "1. >   \n   > - a\tb\n   >|---|\n   >|---|\n  x\n \n\t - > | a |";
        let expected = "1. \n\u{2502}   \u{2022} a\tb\n\u{2502} |---|\n\u{2502} |---|\n\u{2502} x\n\n  \u{2022} \n\u{2502} | a |";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            expected,
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_repeated_footnote_definition_fence_after_list_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "[^1]:\t\t- \n1. - x\n[^1]:\t\t- \n   ```\n: \n \na b\n";
        let expected = "\u{256d}\u{2500} text\n\t- \n\u{2570}\u{2500}\n\n1. \n  \u{2022} x\n\n\u{256d}\u{2500} text\n\t- \n\u{2570}\u{2500}\n\n\u{256d}\u{2500} code\n: \n\na b\n\u{2570}\u{2500}";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            expected,
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_quoted_metadata_after_lazy_deeper_quote_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "> > quote\n    ```\n  > \tz\n> ---\n> x\n> > quote\n\n...\n";
        let expected = "\u{2502} \u{2502} quote\n\u{2502} \u{2502} ```\n\u{2502} \u{2502} z\n\n\u{2502} x\n> quote\n\n\n...";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            expected,
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_html_block_multiline_paragraph_before_fences_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "<div>\n   ~~~\n> [ref]\n\ntext\ntext\n\ntext\n```\n```\n~~~\n";
        let expected = "<div>\n   ~~~~\n> [ref]\n\ntext\ntext\n\ntext\n\n\u{256d}\u{2500} code\n\u{2570}\u{2500}\n\n\u{256d}\u{2500} code\n\u{2570}\u{2500}";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            expected,
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_forward_reference_before_list_after_fence_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "[ref] text\n \nAfter\n  ~~~\n~~~\nAfter\n   1. item\n\n[ref]: /url\n";
        let expected = "[ref](/url) text\n\nAfter\n\n\u{256d}\u{2500} code\n\u{2570}\u{2500}\n\nAfter\n\n1. item";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            expected,
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_quoted_indented_footnote_then_html_block_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "1. <!--\n> [^1]:\t\t- \n</pre>\n~~~text\n  ~~~\n    ***\n";
        let expected = "1. \n\n<!--\n\n\u{2502} \u{256d}\u{2500} text\n\u{2502} \t- \n\u{2502} \u{2570}\u{2500}\n\n</pre>\n~~~text\n  ~~~\n    ***";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            expected,
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_footnote_inline_metadata_opener_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "[ref]: /url\n[^1]:---\n[ref]: /url[^1]:\n<div>\n<div>\n\n---";
        let expected = "[ref]: /url[^1]:\n<div>\n<div>";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            expected,
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_quoted_footnote_inline_metadata_opener_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "[ref]: /url\n> [^1]:---\n---[ref]: /url[^1]:\n<div>\n \n\n---";
        let expected = "---[ref](/url): /url[1]:\n\n<div>\n\n---";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            expected,
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_html_block_fence_widening_before_list_fence_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown =
            "<div>\n  : more\na\n   ~~~\n> [ref]\n\ntext\n\ntext\n```\n```\n- ```\n~~~\n";
        let expected = "<div>\n  : more\na\n   ~~~~\n> [ref]\n\ntext\n\ntext\n\n\u{256d}\u{2500} code\n\u{2570}\u{2500}\n\n\u{2022} \n\n\u{256d}\u{2500} code\n\u{2570}\u{2500}\n\n\u{256d}\u{2500} code\n\u{2570}\u{2500}";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            expected,
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_quoted_footnote_metadata_after_quoted_reference_definition_matches_one_shot_rendering(
    ) {
        let renderer = TerminalRenderer::new();
        let markdown = "> [ref]: /url\n> [^1]:---\n---[ref]: /url[^1]:\n<div>\n \n---";
        let expected = "---[ref](/url): /url[1]:\n\n<div>\n\n---";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            expected,
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_lazy_quoted_empty_ordered_item_before_list_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "> para\n> 1) \n</pre>\n1. - x\n1. - x\n   ---\n1. > \n  \n---\n";
        let expected = "\u{2502} para\n\u{2502} 1)\n\u{2502} </pre>\n\n1. \n  \u{2022} x\n2. \n  \u{2022} x\n3. \n\n---";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            expected,
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_chained_footnote_inline_list_definition_items_match_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "[^1]:[^1]:2. item\n  \n  : more\n  \n  : more\n```rust\n";
        let expected = "2. item\n\n: more\n\n: more\n\n\u{256d}\u{2500} rust\n\u{2570}\u{2500}";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            expected,
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_quoted_empty_footnote_after_definition_item_fence_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "a\n\n: def\n    > [^1]:\n```\ncode\n```\n\nAfter";
        let expected = "a\ndef\n\n\u{2502} \u{256d}\u{2500} code\n\u{2502} \u{2570}\u{2500}\n\ncode\n\n\u{256d}\u{2500} code\n\nAfter\n\u{2570}\u{2500}";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            expected,
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_indented_footnote_reference_after_metadata_block_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "---\nx\n---\n[ref]: /u\n    [^1]:\t\t- \n   \n---\n";
        let expected = "x\n---";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            expected,
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_container_table_dedented_following_paragraph_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown =
            "   - |---|\n   \t\t|---|\n| a\\|b | c |\n\t - > x\n      ```xa\tb\n\t1. - <div>\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_nested_quote_indented_continuation_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "> \t```\n\t```x\n  > [z]: /e\n</pre>\n> > \t- x\n  > \t```\n\t- \n   \n   \n\t---\n1. - x\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        assert_eq!(
            expected,
            "\u{2502} \u{256d}\u{2500} code\n\u{2502} \u{2570}\u{2500}\n\n\u{256d}\u{2500} text\n```x\n\u{2570}\u{2500}\n\n\u{2502} </pre>\n\n\u{2502} \u{2502} \u{256d}\u{2500} text\n\u{2502} \u{2502} - x\n\u{2502} \u{2502} \u{2570}\u{2500}\n\n\u{2502} \u{256d}\u{2500} text\n\u{2502} ```\n\u{2502} \u{2570}\u{2500}\n\n\u{256d}\u{2500} text\n- \n\n\n---\n\u{2570}\u{2500}\n\n1. \n  \u{2022} x",
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_stale_definition_fence_closer_rewrite_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown =
            "Term\n: ```\n   ```---\n  ```\n\n```rust\nfn main() {}\n```\n\n  ```\n  code\n  ```\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn dbg_223p() {
        use pulldown_cmark::{Options, Parser};
        let options = Options::all() & !Options::ENABLE_SMART_PUNCTUATION;
        for m in [
            "> quote\n> [^1]:---\n",
            "> quote\n> [^1]:---\n---\n",
            "> quote\n> [^1]: text\n",
            "> quote\n> [^1]: text\n\nAfter\n",
            "> quote\n> [^1]:\t- x\n\nAfter\n",
            "> quote\n> [^1]:---\n---[ref]: /url[^1]:\n",
            "> quote\n> ---\n",
            "> quote\n> [^1]:---\n<div>\n \n---\n",
        ] {
            let evs: Vec<String> = Parser::new_ext(m, options)
                .map(|e| format!("{e:?}"))
                .collect();
            eprintln!("DBG223P M={m:?} -> {}", evs.join(" | "));
        }
    }

    #[test]
    fn streamed_quoted_footnote_metadata_after_quoted_paragraph_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "> [ref]: /url\n> quote\n> [^1]:---\n---[ref]: /url[^1]:\n<div>\n \n---";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_ordered_list_after_quoted_footnote_reference_definition_matches_one_shot_rendering()
    {
        let renderer = TerminalRenderer::new();
        let markdown =
            "> [^1]:\n[x]: /a\n2) y\n  \n    ```x\n\t```x\n</pre>\n   \n\t```\n2) y\n\t```\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_sibling_definition_item_after_container_fence_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "text\n   1. item\n\n  : more\n\n  : last\n    ```\n  : more\n  : last\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_definition_list_term_after_reference_definition_indented_blank_matches_one_shot_rendering(
    ) {
        let renderer = TerminalRenderer::new();
        let markdown = "a\n\n[ref]: https://x\n    \n: def\n\n\t```\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_metadata_pluses_list_separator_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "- \n  +++\n   - nested\n+++\n  - item\n- [ ] task\n+++\n \n+++\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_chained_quoted_footnote_fence_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "a\n\n: def\n> [^1]:\n[^2]:\n```\ncode\n```\n\nAfter";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_quoted_reference_definition_setext_underline_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "text\n    [z]: /g\n\n> \t```\n\t```x\n  > [z]: /e\n> ===\n</pre>\n> \t- x\n  > \t```\n\t- \n   \n\t---\n      ~~~\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_nested_quote_lazy_setext_then_ordered_list_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = ">   > quoted\n> ===\n    more\n  : def\n2. b\n\n10. a\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_definition_item_after_indented_footnote_ref_definition_matches_one_shot_rendering()
    {
        let renderer = TerminalRenderer::new();
        let markdown =
            "Before.\n\n[ref]: https://example.com\n    [^1]: note\n    \n  : more\na\nAfter.\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_widened_opener_nested_fence_tracking_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "1.\n   ```\n|\n\t```\n   ```\n     ```x   ```\n```\n-\n- ```\n   ~~~\n   ~~~\n\t```\n--\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_duplicate_reference_definition_keeps_definition_item_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "a\n\n[ref]: https://x\n[ref]: https://x\n    \n: def\n\n[ref]";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_quoted_reference_definition_tab_continuation_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = ">      - x\n    <div>\n- item\n> [ref]:\n\t> y\n\nAfter\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_definition_item_after_blank_line_and_reference_definition_matches_one_shot_rendering(
    ) {
        let renderer = TerminalRenderer::new();
        let markdown = "a\n\n    \n[ref]: https://x\n    \n: def\n    \n[ref]";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_footnote_indented_code_blank_line_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "> quote\n[^1]:  > ```\n    cont\n\n    more\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_metadata_block_definitions_with_continuation_title_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "---\ntitle: y\n  : x\n---\n[ref]: /url\n    [z]: /g\n  \"Title\"\n\n  : x\n<div>\n</pre>\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_list_item_indented_code_then_metadata_opener_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "  - \t    code\n\t---\ntext\n\n---\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_footnote_indented_code_after_html_and_blank_line_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "> [^1]:\n</pre>\n      code\n\n      code\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_quoted_metadata_after_list_item_paragraph_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "- \n- \n     code\n  > ---\n]]>\n    ____\n\n---\n";
        let expected = "\u{2022} \n\u{2022} code\n\n]]>\n____\n\n---";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            expected,
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_loose_definition_list_continuation_after_code_block_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "text\n   1. item\n\n  : more\n\n : last\n    ```\n  : more\n  : last\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_list_continuation_after_quoted_footnote_reference_definition_matches_one_shot_rendering(
    ) {
        let renderer = TerminalRenderer::new();
        let markdown = "> [^1]:\n[x]: /a\n</pre>\n2) y\n  \n    ```x\n\t```x\n</pre>\n  \n   \n\t```\n2) y\n\t```\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_indented_continuation_after_quoted_footnote_reference_definition_matches_one_shot_rendering(
    ) {
        let renderer = TerminalRenderer::new();
        let markdown = "> [^1]:\n [x]: /a\n\t```\n</pre>\n2) y\n  \n    ```x\n\t```x\n</pre>\n  \n   \n\t```\n2) y\n\t```\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_metadata_block_closer_reopen_after_quoted_list_content_matches_one_shot_rendering()
    {
        let renderer = TerminalRenderer::new();
        let markdown = "- \n  +++\n   > quote\n+++\n  - item- [ ] task\n+++\n \n+++\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_footnote_list_item_metadata_block_closer_reopen_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "- [^1]:\t\t- \n  +++\n   > quote\n+++\n  - item- [ ] task\n+++\n \n+++\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_ordered_list_after_chained_quoted_footnote_reference_definitions_matches_one_shot_rendering(
    ) {
        let renderer = TerminalRenderer::new();
        let markdown = "> [^1]:\n[x]: /a\n[x]: /a\n2) y\n  \n    ```x\n\t```x\n</pre>\n   \t```\n2) y\n\t```\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_shallower_reference_definition_closes_nested_quote_before_indented_code_matches_one_shot_rendering(
    ) {
        let renderer = TerminalRenderer::new();
        let markdown = "> > \t```\n  > [z]: /e\n</pre>\n> > \t- x\n  > \t```\n\t- \n   \n   \n   \t---\n1. - x\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_chained_quoted_empty_footnote_fence_holds_trailing_fence_matches_one_shot_rendering(
    ) {
        let renderer = TerminalRenderer::new();
        let markdown = "a\n\n: def\n> [^1]:> [^1]:\n```\n    ~~~\ncode\n```\n\nAfter";
        let expected = "a\ndef\n\n\u{2502} \u{2502} \u{256d}\u{2500} code\n\u{2502} \u{2502} \u{2570}\u{2500}\n\n\u{256d}\u{2500} text\n~~~\n\u{2570}\u{2500}\n\ncode\n\n\u{256d}\u{2500} code\n\nAfter\n\u{2570}\u{2500}";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            expected,
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_quoted_list_lazy_setext_then_definition_and_ordered_list_matches_one_shot_rendering(
    ) {
        let renderer = TerminalRenderer::new();
        let markdown = "> - item\n> ===\n    more\n  : def\n2. b\n  : def\n\n10. a\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_quoted_reference_definition_chain_setext_underline_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "text\n    [z]: /g\n\n> \t```\n\t```x\n  > [z]: /e\n    [z]: /g\n> ===\n</pre>\n> \t- x\n  > \t```\n\t- \n   \n\t---          ~~~\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_three_html_block_paragraphs_before_nested_fences_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "<div>\n   ~~~\n> [ref]\n\ntext\n\ntext\n\ntext\n```\n```\n~~~\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }
    #[test]
    fn streamed_empty_ordered_item_keeps_top_level_fence_open_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "1.\nterm\n   ```\n|\n\t```\n   ```\n     ```x   ```\n```\n-\n- ```\n   ~~~\n   ~~~\n\t```\n--\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_quoted_footnote_nested_fence_before_indented_code_blank_lines_matches_one_shot_rendering(
    ) {
        let renderer = TerminalRenderer::new();
        let markdown = "> quote\n> [^1]:  > ```\n    cont\n\n  \n    more\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_quoted_footnote_paragraph_before_ordered_list_and_nested_fence_tail_matches_one_shot_rendering(
    ) {
        let renderer = TerminalRenderer::new();
        let markdown = "> [^1]:\n| 1 | 2 |\n2) y\n  \n    ```x\n\t```x\n</pre>\n   \n\t```\n2) y\n10. a\n\t```\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_quoted_setext_underline_before_indented_code_and_html_block_matches_one_shot_rendering(
    ) {
        let renderer = TerminalRenderer::new();
        let markdown =
            "> foo\n  > -   \n\t1) x\n  > \tz\n</pre>\n   ```---\n ```  \n     - <div>\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_list_metadata_opener_after_html_block_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown =
            "- \t- x\n   \n      ---\n   <div>\n---\n  \n1.\t- \n\t---  </div>\n1. - x\n   ---\n1. > \n  \n---\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_lazily_quoted_footnote_fence_before_top_level_fence_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "a\n\n: def\n> [^1]:\n```\n> [^1]:\n```\n\nAfter\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }
    #[test]
    fn streamed_html_block_fence_line_before_list_fence_keeps_widened_opener_matches_one_shot_rendering(
    ) {
        let renderer = TerminalRenderer::new();
        let markdown = "<div>\n~~~\n\n\n- ```\ntext\n\ntext\n```\n```\n~~~\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_empty_ordered_item_after_paragraph_keeps_fenced_tail_inside_matches_one_shot_rendering(
    ) {
        let renderer = TerminalRenderer::new();
        let markdown = "|\n1.\n   ```\n|\n\t```\n   ```\n     ```x   ```\n--\n>   https://example.com\n```\n-\n- ```\n   ~~~\n   ~~~\n\t```\n--\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_list_quoted_reference_definition_tab_continuation_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown =
            ">      - x\n>      - x\n    <div>\n- item\n   > [ref]:\n    \t> y\n\nAfter\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_quoted_fence_then_indented_code_then_metadata_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "|---|---|      code\n: \n  > ```\n      - <div>\n  ---\n>   key: value\n  \n---\nAfter\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_loose_definition_list_title_continuation_after_code_block_matches_one_shot_rendering(
    ) {
        let renderer = TerminalRenderer::new();
        let markdown = "text\n   1. item\n\n  : more\n\n  : last\n    ```\n  [z]: /c  > [z]: /e\n  : more\n  : last\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_loose_definition_list_indented_title_lazy_continuation_matches_one_shot_rendering()
    {
        let renderer = TerminalRenderer::new();
        let markdown = "text\n   1. item\n\n  : more\n\n  : last\n    ```\n  [z]: /c  > [z]: /e\n      : more\n  : last\n  : last\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_colon_line_after_empty_ordered_item_keeps_top_level_fence_matches_one_shot_rendering(
    ) {
        let renderer = TerminalRenderer::new();
        let markdown = "1.\n: def\n   ```\n|\n\t```\n   ```\n     ```x   ```\n```\n-\n- ```\n   ~~~\n   ~~~\n\t```\n--\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_container_table_ends_list_before_fence_like_paragraph_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown =
            " 1. - [x]: /a\n\t\t- - ---\n\t    |---|\n\t    |---|\nx\n\t ```x|---|\n text\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_reference_definition_after_empty_definition_before_metadata_matches_one_shot_rendering(
    ) {
        let renderer = TerminalRenderer::new();
        let markdown = "|---|---|\n: \n  [z]: /c\n  ---\n  key: value\n  \n---\nAfter\n\tcode\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_nested_list_after_quoted_empty_footnote_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "- > > [^1]:\n| a |\t|\n   \n   - \n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_table_and_indented_backtick_info_line_keeps_ordered_item_outside_text_block_matches_one_shot_rendering(
    ) {
        let renderer = TerminalRenderer::new();
        let markdown = "| a\\|b | c |\n   - |---|\n\t---\n| a\\|b | c |\n\t - > x\n      ```xa\tb\n\t1. - <div>\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_overindented_container_table_delimiter_keeps_list_continuation_matches_one_shot_rendering(
    ) {
        let renderer = TerminalRenderer::new();
        let markdown = "  - |---|\n   \t\t|---|\n| a\\|b | c |\n\t - > x\n  \n     ```xa\tb\n\t1. - <div>\n[^2]:  [^1]:\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_indented_code_after_list_inside_definition_then_metadata_matches_one_shot_rendering(
    ) {
        let renderer = TerminalRenderer::new();
        let markdown = "|---|---|\n      code\n: \n     - <div>\n      code\n  ---\n    key: value\n  \n---\n      \nAfter\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_definition_list_html_block_after_lazy_footnote_fence_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "a\n\n: def\n    > [^1]:\n```\n   <div>\n> code\n```\n\nAfterAfter";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_quoted_empty_list_item_before_html_block_keeps_fence_like_lines_matches_one_shot_rendering(
    ) {
        let renderer = TerminalRenderer::new();
        let markdown =
            "  > -   \n> \t1) x\n     > \tz\n  > -   \n </pre>\n   ```---\n ```  \n      - <div>\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_metadata_block_hidden_footnote_reference_definition_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "---\n- item\n---\n[^1]:[x]: /a\n  \n1. \n\nAfter\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_repeated_forward_reference_before_quoted_definition_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "See [docs][ref].\n\npara\n\nSee [docs][ref].\npara\n  > [ref]: /url\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_stale_list_fence_before_nested_fences_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "- item\n   ```\n|\n```\n\t```\n   ```\n- \n```\n-\n- ```\n   ~~~\n   ~~~\n\t```\n  > quote\n--\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_fence_closer_after_stale_list_fence_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "1.\n   ```\n|\n```\n\t```\n   ```\n     ```x   ```1.\n```\n-\n- ```\n   ~~~\n   ~~~\n\t```\n--\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_quoted_reference_definition_before_container_metadata_opener_matches_one_shot_rendering(
    ) {
        let renderer = TerminalRenderer::new();
        let markdown = "- - \n  > [z]: /e\n  > ---\n]]>\n____\n\n---\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_quoted_metadata_setext_underline_before_hidden_definition_matches_one_shot_rendering(
    ) {
        let renderer = TerminalRenderer::new();
        let markdown = "> ---\nx\n---\n  [ref]: /u\n---\n>     [^1]:\t\t- \n   \n---\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_lazily_quoted_footnote_chain_before_unclosed_fence_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown =
            "a\n\n: def\n    > [^1]:\n[^2]:\n```\ncode\n```\n\n``` js\n         ---\nAfter";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_shallower_quoted_empty_list_before_html_block_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "  > -   \n  > \tz\n> > quote\n  > -   \n  \t1) x\n  > \tz\n </pre>\n   ```---\n ```  \n***\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_loose_definition_list_html_block_continuation_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "      code\ntext\n   1. item\ntext\n      code\n\n  : more\n\n : last\n    ```\n</pre>\n  : last\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_indented_footnote_definition_in_definition_item_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "a\n \n: def> [^1]:\n    [^2]:\n```\ncode\n```\n> \nAfter";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_loose_definition_list_block_continuation_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown =
            "text\n   1. item\n\nAfter\n\n  : last\n     : last\n    ```\n : more\n  : last\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_quoted_nested_list_after_quoted_empty_footnote_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "- > > [^1]:\n> | a |\t|\n   \n   - \n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_quoted_table_header_after_hidden_reference_definition_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "  ># h\n \t>[z]: /l\n >  \t-\t|---|\n\t> - |---|\n\t 1) z\n\n \n\t```x\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_nested_quoted_list_indented_fence_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "- > > - > >   [z]: /c\ntext  \n\t\t1. y\n  \n    ```x\n";
        let expected = "• \n│ │   • \n│ │ │ │ text\n│ │ │ │ 1. y\n\n╭─ x\n╰─";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            expected,
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_explicit_forward_reference_after_intervening_paragraph_matches_one_shot_rendering()
    {
        let renderer = TerminalRenderer::new();
        let markdown = "See [docs][ref].\n\npara\n\npara\nSee [docs][ref].\n  > [ref]: /url\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_footnote_thematic_break_before_metadata_block_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "[ref]: /url\n[^1]:---\n---\n<div>\n<div>\n\n---\n";
        let expected = "---\n\n<div>\n<div>";
        assert_eq!(
            strip_ansi(&renderer.render_markdown(markdown)),
            expected,
            "one-shot: {markdown:?}"
        );
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_quoted_list_item_after_quoted_table_with_lazy_continuation_matches_one_shot_rendering(
    ) {
        let renderer = TerminalRenderer::new();
        let markdown =
            "1. >        > - a\tb\n   >|---|\n   >|---|\n   > - a\tb\n  x\n \n\t - > | a |";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_hidden_reference_after_nested_quoted_metadata_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "> > ---\nx\n> > ---\n> ---\n[ref]: /u\n---\n>     [^1]:\t\t- \n   \n---\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_quoted_complete_html_tag_lazy_continuation_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown =
            "  > - x\n> </pre>\n</pre>\n </pre>\n> -\t\n \t1. > [x]: /a\n  \n  \n      ~~~-->\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_nested_fence_closer_after_dedented_list_fence_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown =
            "1.\n   ```\n```\n\t```\n     ```\n     ```x   ```\n```\n-\n- ```\n   ~~~\n   ~~~\n \t```\n     ```x   ```\n--\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_quoted_list_lazy_footnote_chain_before_unclosed_fence_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown =
            "a\n\n- > y\n: def\n    > [^1]:\n[^2]:\n```\ncode\n```\n\n``` js\n         ---\nAfter";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_fence_info_line_inside_open_fence_after_definition_item_matches_one_shot_rendering()
    {
        let renderer = TerminalRenderer::new();
        let markdown = "Term\n: ```\n>    ```---\n  ```\n\n   ```rust\nfn main() {}\n```\n\n  ```\n   code\n  ```\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_list_html_block_after_lazy_quoted_footnote_fence_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "a\n\n- item\n    > [^1]:\n```\n   <div>\n```\n\nAfterAfter";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }
    #[test]
    fn streamed_nested_list_after_lazy_quoted_footnote_definition_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "- > > [^1]:\n[^1]: note\n   \n   - \n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_footnote_definition_after_nested_list_keeps_trailing_fence_open_matches_one_shot_rendering(
    ) {
        let renderer = TerminalRenderer::new();
        let markdown = "a\n>  \n1. - x\n: def> [^1]:\n    [^2]:\n```\ncode\n```\n> \nAfter";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }
    #[test]
    fn streamed_lazy_quoted_footnote_fence_content_before_top_level_fence_matches_one_shot_rendering(
    ) {
        let renderer = TerminalRenderer::new();
        let markdown = "a\n\n: def\n    > [^1]:\n``` js\n    > [^1]:\n[^2]:\n```\ncode\n> ```\n\n``` js\n         ---\nAfter";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_stale_container_fence_closer_without_rewrite_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "1.\n   ```\n|\n```\n[^note]: **ordered**\n   ```\n     ```x   ```1.\n   ```\n```\ntext\n-\n- ```\n   ~~~\n   ~~~\n\t```\n--\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }
    #[test]
    fn streamed_quoted_setext_underline_before_tab_indented_code_and_html_block_matches_one_shot_rendering(
    ) {
        let renderer = TerminalRenderer::new();
        let markdown =
            "> foo\n  > -   \n  > \tz\n</pre>\n  > \tz\n   ```---\n ```  \n     - <div>\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }
    #[test]
    fn streamed_quoted_nested_list_empty_footnote_chain_before_table_and_nested_list_matches_one_shot_rendering(
    ) {
        let renderer = TerminalRenderer::new();
        let markdown = "- > > [^1]:\n> - > > [^1]:\n| a |\t|\n   \n   - ";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_indented_code_after_quoted_metadata_opener_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "> > ---\nx\n> > ---\n> ---\n     code\n---\n>     [^1]:\t\t- \n   \n---\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_quoted_list_nested_lazy_footnote_fence_before_html_block_matches_one_shot_rendering(
    ) {
        let renderer = TerminalRenderer::new();
        let markdown = "a\n\n: def\n> \t- x\n>     > [^1]:\n```\n   <div>\n> code\n```\nAfterAfter";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_lazy_quoted_footnote_thematic_break_before_indented_code_matches_one_shot_rendering(
    ) {
        let renderer = TerminalRenderer::new();
        let markdown = "- > > [^1]:\n---\n   \n     code\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }
    #[test]
    fn streamed_footnote_in_definition_item_ends_before_unclosed_fence_matches_one_shot_rendering()
    {
        let renderer = TerminalRenderer::new();
        let markdown = "a\n \n: def> [^1]:\n    [^2]:\n```\ncode\n```\n> \n \n  ~~~\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_list_indented_fence_after_quoted_footnote_reference_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "> [^1]:\n [x]: /a\n>         ```\n</pre>\n2) y\n  \n    ```x\n```x\n</pre>\n  \n   \n\t```\n2) y\n\t```\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_quoted_metadata_lazy_continuation_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown =
            "> ---\n> x\n: def\n---\n      [ref]: /u\n---\n>     [^1]:\t\t- \n   \n---\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_lazy_quoted_setext_after_hidden_reference_definition_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "text\n    [z]: /g\n\n> \t```\n\t```x\n- \n    [z]: /g\n> ===\n</pre>\n> \t- x\n  > \t```\n\t- \n   \n\t---          ~~~\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_quoted_tab_code_after_hidden_definition_before_html_block_matches_one_shot_rendering(
    ) {
        let renderer = TerminalRenderer::new();
        let markdown = "  > -   \n  > \tz\n> > quote\n  > -   \n[ref]: https://example.com\n  > \tz\n </pre>\n   ```---\n ```  \n***\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_definition_quoted_footnote_chain_before_fence_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown =
            "a\n\n: def\n    > [^1]:\n   [^2]:\n```\ncode\n```\n\n``` js\n         ---\n     After";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_lazy_quoted_table_header_after_hidden_definition_before_indented_code_matches_one_shot_rendering(
    ) {
        let renderer = TerminalRenderer::new();
        let markdown =
            "  ># h\n>  \t>[z]: /l\n >  \t-\t|---|\n> \t> - |---|\n\t 1) z\n\n \n\t```x\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_definition_list_after_lazy_quoted_footnote_fence_before_unclosed_top_level_fence_matches_one_shot_rendering(
    ) {
        let renderer = TerminalRenderer::new();
        let markdown = "a\n\n: def\n    > [^1]:\n[^2]:\n```\ncode\n    > [^1]:\n```\n\n ``` js\n         ---After";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_definition_list_footnote_fence_after_lazy_quoted_footnote_before_unclosed_top_level_fence_matches_one_shot_rendering(
    ) {
        let renderer = TerminalRenderer::new();
        let markdown = "a\n\n: def\n    > [^1]:\n> ```\n   [^2]:\n```\ncode\n```\n\n``` js\n         ---\nAfter";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_closed_footnote_metadata_opener_before_footnote_thematic_break_matches_one_shot_rendering(
    ) {
        let renderer = TerminalRenderer::new();
        let markdown = "[^1]:---\n[ref]: /url\n---\n[^1]:---\n---\n| a | b |\n<div>\n\n---\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_definition_list_after_list_dedent_before_paragraph_fence_matches_one_shot_rendering(
    ) {
        let renderer = TerminalRenderer::new();
        let markdown = "      code\ntext\n- item\ntext\n      code\n\n  : more\n\n : last\n    ```\n</pre>\n   > quote\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_lazy_quoted_footnote_inline_html_before_list_fence_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "> [^1]:\n[x]: /a\n</pre>\n</pre>\n2) y\n  \n    ```x\n```x\n</pre>\n>   \n   \n\t```\n2) y\n\t```\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_definition_item_reference_before_footnote_fence_pair_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "a\n\n: def\n    > [^1]:\n[x]: /a\n   [^2]:\n```\ncode\n```\n\n``` js\n```\n \n     After";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_lazy_quoted_footnote_html_block_before_indented_code_and_html_matches_one_shot_rendering(
    ) {
        let renderer = TerminalRenderer::new();
        let markdown = "> [^1]:\n<?xml [x]: /a\n\t```\n</pre>\n2) y\n     ```x\n\t```x\n</pre>\n  \n   \n\t```\n2) y\n\t```\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_inline_quoted_footnote_chain_before_table_and_nested_list_matches_one_shot_rendering(
    ) {
        let renderer = TerminalRenderer::new();
        let markdown = "- > > [^1]:> - > > [^1]:\n| a |\t|\n  \n   - ";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_lazy_quoted_footnote_quoted_inline_html_before_list_fence_matches_one_shot_rendering(
    ) {
        let renderer = TerminalRenderer::new();
        let markdown = "> [^1]:\n[x]: /a\n> </pre>\n</pre>\n2) y\n  \n    ```x\n```x\n</pre>\n>   \n   \n  \t```\n2) y\n\t```\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_nested_fence_breakout_after_ordered_list_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "|\n  \n1.\n   ```\n|\n\t```\n   ```\n     ```x   ```\n--\n>   https://example.com\n```\n-\n- ```\n   ~~~\n````\n   ~~~\n   ```\n\t```\n--\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_quoted_paragraph_after_indented_code_before_metadata_block_matches_one_shot_rendering(
    ) {
        let renderer = TerminalRenderer::new();
        let markdown = "> ---\n       [ref]: /u\n> x\n: def\n---\n       [ref]: /u\n--->     [^1]:\t\t- \n   \n---\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_lazy_quoted_reference_definition_and_tag_before_list_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "> [^1]:\n [x]: /a\n</pre>\n>         ```\n</pre>\n2) y\n  \n     ```x\n```x</pre>\n  \n   \n\t```\n2) y\n\t```\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_unclosed_fence_after_definition_list_footnote_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown =
            "a\n\n: def\n    > [^1]:\ncode\n  [^2]:\n```\ncode\n```\n\n``` js\n         ---\nAfter";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_lazy_quoted_footnote_html_block_then_footnote_fence_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "a\n\n: def\n    > [^1]:\n<!-- c -->\n   [^2]:\n   ```\ncode\n```\n\n``` js\n         ---\nAfter";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_list_lazy_quoted_footnote_html_block_before_indented_code_matches_one_shot_rendering(
    ) {
        let renderer = TerminalRenderer::new();
        let markdown = "- > > [^1]:\n<div>\n   \n     code\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_quoted_reference_definition_lazy_title_before_quoted_setext_html_and_indented_code_matches_one_shot_rendering(
    ) {
        let renderer = TerminalRenderer::new();
        let markdown = "text\n    [z]: /g\n\n> \t```\n\t```x\n  > [z]: /e\n  \"Title\"\n> ===\n</pre>\n> \t- x\n  > \t```\n\t- \n   \n\t---          ~~~\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_definition_list_lazy_quoted_footnote_hidden_definition_fence_and_labeled_fence_matches_one_shot_rendering(
    ) {
        let renderer = TerminalRenderer::new();
        let markdown = "a\n\n: def\n    > [^1]:\n[^2]:\n```\n  > quote\ncode\n    > [^1]:\n```\n\n ``` js\n         ---After";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_quoted_footnote_metadata_opener_before_footnote_metadata_block_matches_one_shot_rendering(
    ) {
        let renderer = TerminalRenderer::new();
        let markdown =
            "[^1]:---\n[ref]: /url\n---\n> [^1]:---\n[^1]:---\n---\n| a | b |\n<div>\n\n---\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_quoted_empty_list_item_after_hidden_reference_definition_before_html_block_matches_one_shot_rendering(
    ) {
        let renderer = TerminalRenderer::new();
        let markdown =
            "  [z]: /c\n  > -   \n\t1) x\n  > \tz\n</pre>\n   ```---\n ```  \n     - <div>\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_html_block_fence_with_info_before_nested_fences_matches_one_shot_rendering() {
        let renderer = TerminalRenderer::new();
        let markdown = "<div>\n~~~text\n> > [ref]\n\ntext\n\ntext\n\ntext\n```\n```\n~~~\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }
    #[test]
    fn streamed_lazy_quoted_footnote_thematic_break_before_tab_quoted_list_item_matches_one_shot_rendering(
    ) {
        let renderer = TerminalRenderer::new();
        let markdown = "- > > [^1]:\n---\n> \t- x\n   \n>      code\n---\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }

    #[test]
    fn streamed_definition_marker_after_nested_list_before_metadata_block_matches_one_shot_rendering(
    ) {
        let renderer = TerminalRenderer::new();
        let markdown =
            "|---|---|      code\n:   > ```\n      - <div>\n: \n  ---\n>   key: value\n  \n---\nAfter\n";
        let expected = strip_ansi(&renderer.render_markdown(markdown));
        let mut state = MarkdownStreamState::default();
        let mut output = String::new();
        for chunk in markdown.split_inclusive('\n') {
            if let Some(rendered) = state.push(&renderer, chunk) {
                output.push_str(&rendered);
            }
        }
        if let Some(rendered) = state.flush(&renderer) {
            output.push_str(&rendered);
        }
        assert_eq!(strip_ansi(&output), expected, "streamed: {markdown:?}");
    }
}
