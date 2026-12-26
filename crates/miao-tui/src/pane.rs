use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use ratatui::buffer::CellDiffOption;
use ratatui::layout::{Alignment, Constraint, Layout, Position, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, Paragraph, Wrap};
use ratatui::Frame;
use unicode_width::UnicodeWidthChar;
use unicode_width::UnicodeWidthStr;

use crate::dialogs::{Dialog, ListDialog, ListKind, PaletteDialog};
use crate::editor::{CompletionKind, Composer, ComposerHint, Editor, Mode};
use crate::lang::Lang;
use crate::session::{
    ApprovalView, Entry, Part, QuestionView, Reasoning, SessionSummary, Transcript,
};
use crate::theme::Theme;
use crate::{markdown, tool};

const SIDEBAR_MIN_WIDTH: u16 = 100;

/// The width the input is painted at on a Session screen: the prose column it
/// sits in, which fills the body, so the caret stays under the text it answers.
fn composer_column(width: u16) -> u16 {
    width
}

/// Where the body splits between the transcript and the sidebar.
///
/// One column of the rule and one empty column left of it sit between the two
/// panes, and [`paint_divider`] owns both.
fn body_columns(area: Rect) -> (Rect, Option<Rect>) {
    if area.width < SIDEBAR_MIN_WIDTH {
        return (area, None);
    }
    // The sidebar owns its rule, so its rectangle starts on the divider column
    // rather than one past it. Leaving that column to neither pane let it keep
    // the terminal's default background — a hairline of a different colour
    // running down the middle of the window, next to text on both sides.
    let split = area.width.saturating_sub(SIDEBAR_WIDTH);
    (
        Rect {
            x: area.x,
            width: split.saturating_sub(2),
            ..area
        },
        Some(Rect {
            x: area.x + split.saturating_sub(1),
            width: SIDEBAR_WIDTH + 1,
            ..area
        }),
    )
}

/// The sidebar's width, matching the TypeScript layout's `width={42}`.
///
/// One of those columns is the hairline this layout draws to separate the two
/// columns; the TypeScript sidebar has no rule and spends the column on
/// content instead, so the same number here gives one column less to read.
const SIDEBAR_WIDTH: u16 = 42;

pub trait Pane {
    fn render(&mut self, frame: &mut Frame, area: Rect);
}

pub struct Shell {
    pub title: TitlePane,
    pub transcript: TranscriptPane,
    pub composer: Composer,
    /// The chrome language: the labels painted around the content. `/lang`
    /// swaps it live; the transcript's own turns keep the language they were
    /// written in.
    lang: Lang,
    /// The row under the composer. It answers "which model, at what cost?"
    /// without opening a dialog, the way the TypeScript status line does.
    pub status: StatusStrip,
    pub panel: Option<Panel>,
    pub sidebar: Option<SidebarPane>,
    /// The armed leader's menu, painted in the status row while it waits.
    pub leader_hint: Option<String>,
    /// The projection behind `transcript.lines`, kept so a theme change can
    /// repaint the same content instead of waiting for the next snapshot.
    last: Option<Transcript>,
    /// A projection that arrived while the reader was scrolled into history.
    /// The engine projects the newest window only, so applying it under a
    /// reader would drop the pages they loaded and clamp the viewport to the
    /// window's end. It is applied when they return to the tail.
    pending_transcript: Option<Transcript>,
    /// The chord that unfolds a tool result, resolved from the live keymap so
    /// the elision line names a key the operator has. `None` means the action
    /// is unbound, and then the line promises no chord at all.
    toggle_chord: Option<String>,
    /// The chord that shows or hides `sidebar`, resolved from the same keymap.
    /// The column paints it as its own last row.
    sidebar_chord: Option<String>,
    /// Whether the operator hid the right column. The strip carries the chord
    /// while it is gone, so hiding it never strands the way back.
    sidebar_hidden: bool,
    /// Where the draft was painted last frame. A pointer inside these cells
    /// selects the composer's text instead of falling through to the transcript.
    composer_text: Option<ComposerText>,
    /// Which surface the pointer's drag belongs to, if one is in flight. The
    /// release copies that surface and no other.
    drag: Option<DragTarget>,
    /// The status strip's clickable ranges, as the last paint laid them out.
    /// Cleared on every paint, so a press can only act on what is on screen.
    footer_hits: Vec<FooterHit>,
    /// The embedded host takes the facts row over: it paints nothing here
    /// while the hits stay, so its synthesized presses still land.
    embedded_footer: bool,
    /// The queued prompts as painted, so a drag can copy the row it covers.
    queued: PaintedCells,
    /// The operator's status-line script output, already reduced to one line.
    /// `None` until the first run finishes; the row is not reserved then.
    status_line: Option<String>,
    /// Live background jobs, timers, and running subagents painted directly
    /// above the composer so ongoing work stays visible without moving the
    /// bottom-anchored input box.
    active_tasks: Vec<ActiveTaskRow>,
}

impl Shell {
    pub fn new(workspace: &Path, theme: Theme) -> Self {
        Self {
            title: TitlePane::new(workspace, theme.clone()),
            transcript: TranscriptPane::new(theme.clone()),
            composer: Composer::new(workspace),
            lang: Lang::En,
            status: StatusStrip::default(),
            panel: None,
            leader_hint: None,
            sidebar: Some(SidebarPane {
                hover_rows: Vec::new(),
                subagents: Vec::new(),
                changes: None,
                mode: None,
                theme,
                session: None,
                usage: None,
                usage_hourly: None,
                quota: None,
                provider: None,
                goal: None,
                plan: None,
                todos: Vec::new(),
                chord: None,
                lang: Lang::En,
                hint_offset: 0,
            }),
            last: None,
            pending_transcript: None,
            toggle_chord: None,
            sidebar_chord: None,
            sidebar_hidden: false,
            composer_text: None,
            drag: None,
            footer_hits: Vec::new(),
            embedded_footer: crate::mtty_state::host_footer_active(),
            queued: PaintedCells::default(),
            status_line: None,
            active_tasks: Vec::new(),
        }
    }

    /// Update the active background tasks tray painted below the composer.
    /// An empty list reserves zero rows.
    pub fn set_active_tasks(&mut self, tasks: Vec<ActiveTaskRow>) {
        self.active_tasks = tasks;
    }

    pub fn active_tasks(&self) -> &[ActiveTaskRow] {
        &self.active_tasks
    }

    /// Paint this text as a row above the facts row. `None` removes the row
    /// again, so a disabled or failed script leaves no gap.
    pub fn set_status_line(&mut self, line: Option<String>) {
        self.status_line = line;
    }

    pub fn status_line(&self) -> Option<&str> {
        self.status_line.as_deref()
    }

    /// Take the facts row over: nothing painted on it, the hits kept.
    pub fn set_embedded_footer(&mut self, on: bool) {
        self.embedded_footer = on;
    }

    /// The facts the embedded host renders, read straight from the strip:
    /// labels only, no cells. The host's row is its own surface, and a press
    /// there arrives as the operator's own chord, so the geometry stays zero.
    /// The facts stay reported while the leader waits: the host has no menu to
    /// paint, and clearing the wire took the state, model, provider and version
    /// chip off screen until the next change.
    pub fn footer_wire(&self) -> Option<Vec<FooterWireSeg>> {
        wire_from_status(&self.status)
    }

    /// The strip fact a press at this position acts on, if the last paint
    /// recorded one there.
    pub fn footer_segment(&self, position: ratatui::layout::Position) -> Option<FooterSegment> {
        self.footer_hits
            .iter()
            .find(|hit| hit.covers(position.y, position.x))
            .map(|hit| hit.segment)
    }

    /// Name the unfold chord the way the operator's keymap spells it. The
    /// projection is repainted so the hint follows a remap without waiting for
    /// the next snapshot.
    pub fn set_toggle_chord(&mut self, chord: Option<String>) {
        if self.toggle_chord == chord {
            return;
        }
        self.toggle_chord = chord;
        if let Some(last) = &self.last {
            let projected = transcript_lines(
                last,
                &self.transcript.theme,
                self.transcript.expanded,
                self.toggle_chord.as_deref(),
            );
            self.transcript.set_rows(projected.rows);
            self.transcript.user_anchors = projected.anchors;
        }
    }

    /// Name the chord that shows or hides the right column the way the
    /// operator's keymap spells it. The column paints it as its own last row,
    /// and the status strip takes it over while the column is hidden.
    pub fn set_sidebar_chord(&mut self, chord: Option<String>) {
        if let Some(sidebar) = self.sidebar.as_mut() {
            sidebar.chord = chord.clone();
        }
        self.sidebar_chord = chord;
    }

    /// Keep the column's chord hint off the row the composer's box ends on.
    ///
    /// A plain terminal paints the facts row under the box, so the hint's own
    /// last row is free and `false` is right. An embedded host hands the
    /// terminal the facts row instead, so the box's bottom edge lands on the
    /// column's last row and the edge cut through the hint's glyphs.
    fn place_sidebar_hint(&mut self) {
        let offset = u16::from(self.embedded_footer);
        if let Some(sidebar) = self.sidebar.as_mut() {
            sidebar.hint_offset = offset;
        }
    }

    /// The chord the strip names while the column is hidden: `None` when the
    /// column is on screen, because then the column itself carries it.
    pub fn hidden_sidebar_chord(&self) -> Option<&str> {
        self.sidebar_hidden
            .then_some(self.sidebar_chord.as_deref())
            .flatten()
    }

    /// Whether the operator hid the right column.
    pub fn sidebar_hidden(&self) -> bool {
        self.sidebar_hidden
    }

    /// Show or hide the right column, returning whether it is now visible. The
    /// transcript takes the whole width while it is gone.
    pub fn toggle_sidebar(&mut self) -> bool {
        self.sidebar_hidden = !self.sidebar_hidden;
        !self.sidebar_hidden
    }

    /// The chrome language the labels paint in.
    pub fn lang(&self) -> Lang {
        self.lang
    }

    /// `/lang` swaps the chrome language live: the composer's placeholder,
    /// the sidebar's labels and a streamed draft's Thinking line re-render in
    /// the picked language without a restart. The transcript's own content
    /// keeps the language its turn was written in.
    pub fn set_lang(&mut self, lang: Lang) {
        if self.lang == lang {
            return;
        }
        self.lang = lang;
        self.transcript.set_lang(lang);
        self.composer.lang = lang;
        if let Some(sidebar) = self.sidebar.as_mut() {
            sidebar.lang = lang;
        }
    }

    pub fn set_transcript(&mut self, transcript: &Transcript) {
        // A reader who scrolled into history keeps the rows they are reading.
        // The engine's projection carries only the newest window, so replacing
        // a longer loaded history here shortened the transcript and clamped the
        // viewport to the window's end — the newest rows. Hold the projection
        // until the reader returns to the tail.
        //
        // A projection that only appends to the loaded entries is not that: it
        // drops no page and puts its rows below the reader. Holding it was how
        // a just-finished answer vanished from a viewport still covering its
        // rows — the commit clears the streamed draft first, so the words were
        // gone from both the draft and the painted transcript until End.
        let only_appends = self
            .last
            .as_ref()
            .is_some_and(|last| Self::appends_to_loaded(last, transcript));
        if !self.transcript.follow && !only_appends {
            self.pending_transcript = Some(transcript.clone());
            return;
        }
        // This projection is newer than anything held, so it supersedes it.
        self.pending_transcript = None;
        self.apply_transcript(transcript);
    }

    /// Paint one projection into the pane and remember it for a theme change.
    fn apply_transcript(&mut self, transcript: &Transcript) {
        let projected = transcript_lines(
            transcript,
            &self.transcript.theme,
            self.transcript.expanded,
            self.toggle_chord.as_deref(),
        );
        self.transcript.set_rows(projected.rows);
        self.transcript.user_anchors = projected.anchors;
        // The scroll offset is clamped by the next paint, against the rows it
        // wrapped. `max_scroll` reads `body`, which still holds the previous
        // frame's rows here: clamping with it shrank a detached reader's offset
        // by the rows an appended projection had not wrapped yet, jumping the
        // viewport back above the answer that had just arrived.
        self.last = Some(transcript.clone());
    }

    /// Whether `incoming` keeps every entry already loaded and only adds to
    /// them: the one projection a detached reader can take without losing a
    /// page they paged in. The engine's window slides above what is loaded,
    /// so anything that does not start with those entries stays held.
    fn appends_to_loaded(loaded: &Transcript, incoming: &Transcript) -> bool {
        incoming.entries.len() >= loaded.entries.len()
            && incoming.entries[..loaded.entries.len()] == loaded.entries[..]
    }

    /// Whether the oldest row is on screen, so scrolling further back has
    /// nothing left to reveal and the next notch should ask for an older page.
    pub fn at_transcript_start(&self) -> bool {
        self.transcript.scroll == 0
    }

    /// Put one page of older history in front of the transcript, keeping the
    /// row the operator was reading where it was.
    pub fn prepend_transcript(&mut self, older: &Transcript) {
        let Some(current) = self.last.as_mut() else {
            return;
        };
        current.prepend(older);
        let projected = transcript_lines(
            current,
            &self.transcript.theme,
            self.transcript.expanded,
            self.toggle_chord.as_deref(),
        );
        let width = self.transcript.width;
        let before = wrap_rows(&self.transcript.rows, width).len();
        self.transcript.set_rows(projected.rows);
        self.transcript.user_anchors = projected.anchors;
        // The new rows all sit above the viewport, so the scroll offset grows
        // by exactly the rows they added at this width.
        let after = wrap_rows(&self.transcript.rows, width).len();
        if width > 0 {
            self.transcript.scroll = self
                .transcript
                .scroll
                .saturating_add(after.saturating_sub(before) as u16);
        }
    }

    /// The operator cleared the Session's context: the painted rows go, one
    /// marker stays, and nothing stale re-enters until the next snapshot.
    pub fn clear_transcript(&mut self) {
        self.transcript.set_rows(vec![Row::plain(Line::from(
            "context cleared · the next prompt starts fresh",
        ))]);
        self.transcript.user_anchors = Vec::new();
        self.transcript.scroll = 0;
        self.transcript.follow = true;
        self.pending_transcript = None;
        self.last = None;
    }

    /// Show what the model is streaming before its message commits. Empty
    /// strings clear it.
    pub fn set_draft(&mut self, parts: &[DraftPart]) {
        self.transcript.set_draft(parts);
    }

    /// Mirror the engine's un-promoted input queue into the transcript tail, so
    /// a submitted prompt is visible for exactly as long as it is queued.
    pub fn set_pending_prompts(&mut self, prompts: &[String]) {
        if self.transcript.pending_prompts == prompts {
            return;
        }
        self.transcript.pending_prompts = prompts.to_vec();
    }

    /// What the queue band above the input shows, the engine's queue first.
    pub fn queued_prompts(&self) -> &[String] {
        &self.transcript.pending_prompts
    }

    /// Whether a newer draft is waiting for its paint slot. The drive loop uses
    /// this to schedule the wake that `set_draft`'s throttle would otherwise
    /// leave unscheduled.
    pub fn draft_pending(&self) -> bool {
        self.transcript.draft_dirty
    }

    /// Name the tool call the run is waiting on; `None` clears it.
    pub fn set_running_tool(&mut self, label: Option<String>) {
        self.transcript.running_tool = label;
    }

    /// Name the compaction pass the run is inside; `None` clears it.
    pub fn set_running_compaction(&mut self, view: Option<CompactionView>) {
        self.transcript.running_compaction = view;
    }

    /// Advance the segment without losing the start time or the scale the pass
    /// started with.
    pub fn update_running_compaction(&mut self, segment: u64, total: u64) {
        match &mut self.transcript.running_compaction {
            Some(view) => {
                view.segment = segment.clamp(1, total.max(1));
                view.total = total.max(1);
            }
            None => {
                self.transcript.running_compaction =
                    Some(CompactionView::new(segment, total, String::new()));
            }
        }
    }

    /// How long the pass has been running; `None` when no pass is named.
    pub fn compaction_elapsed(&self) -> Option<Duration> {
        self.transcript
            .running_compaction
            .as_ref()
            .map(|view| view.since.elapsed())
    }

    /// The pass the run is inside, for a test that asserts a frame set or
    /// cleared it rather than reading the painted row.
    #[cfg(test)]
    pub fn transcript_compaction(&self) -> Option<(u64, u64)> {
        self.transcript
            .running_compaction
            .as_ref()
            .map(|view| (view.segment, view.total))
    }

    /// Where the transcript is scrolled to, in rows from the oldest one. A test
    /// asserts a wheel step exactly instead of inferring it from `following`.
    #[cfg(test)]
    pub fn transcript_scroll(&self) -> u16 {
        self.transcript.scroll
    }

    #[cfg(test)]
    pub fn draft(&mut self) -> &[Row] {
        // A frame would refresh the throttled draft; a test reads it directly.
        self.transcript.refresh_draft(true);
        &self.transcript.draft
    }

    /// The projection behind the rendered lines, for actions that need the
    /// structured transcript rather than its painted form.
    pub fn transcript(&self) -> Option<&Transcript> {
        self.last.as_ref()
    }

    /// The text of the newest assistant reply, for the copy-to-clipboard
    /// action. Tool calls and reasoning are not part of a reply.
    pub fn last_response(&self) -> Option<String> {
        let transcript = self.last.as_ref()?;
        let reply = transcript
            .entries
            .iter()
            .rev()
            .find_map(|entry| match entry {
                Entry::Assistant { parts, .. } => {
                    let text = parts
                        .iter()
                        .filter_map(|part| match part {
                            Part::Text(text) => Some(text.as_str()),
                            _ => None,
                        })
                        .collect::<Vec<_>>()
                        .join("\n\n");
                    (!text.trim().is_empty()).then_some(text)
                }
                Entry::User { .. }
                | Entry::Error { .. }
                | Entry::Interrupted { .. }
                | Entry::Context { .. }
                | Entry::Compacted { .. } => None,
            })?;
        Some(reply)
    }

    /// Show the armed leader's menu in the status row.
    pub fn set_leader_hint(&mut self, hint: Option<String>) {
        self.leader_hint = hint;
    }

    pub fn set_theme(&mut self, theme: Theme) {
        self.title.set_theme(theme.clone());
        self.transcript.theme = theme.clone();
        if let Some(sidebar) = self.sidebar.as_mut() {
            sidebar.theme = theme.clone();
        }
        if let Some(last) = &self.last {
            let projected = transcript_lines(
                last,
                &theme,
                self.transcript.expanded,
                self.toggle_chord.as_deref(),
            );
            self.transcript.set_rows(projected.rows);
            self.transcript.user_anchors = projected.anchors;
        }
    }

    pub fn theme(&self) -> &Theme {
        &self.transcript.theme
    }

    /// Show one status line instead of a transcript: engine failures and other
    /// states where there is no Session content to render.
    pub fn set_message(&mut self, message: &str) {
        let palette = self.transcript.theme.palette;
        self.transcript
            .set_rows(vec![Row::plain(Line::from(Span::styled(
                message.to_string(),
                Style::new().fg(palette.error),
            )))]);
        self.transcript.user_anchors = Vec::new();
        self.transcript.scroll = 0;
        self.transcript.follow = false;
        self.pending_transcript = None;
        self.last = None;
    }

    /// Fold or unfold every tool result and repaint the projection behind the
    /// current lines, so the toggle applies without waiting for a snapshot.
    pub fn toggle_tool_expansion(&mut self) -> bool {
        self.transcript.expanded = !self.transcript.expanded;
        if let Some(last) = &self.last {
            let projected = transcript_lines(
                last,
                &self.transcript.theme,
                self.transcript.expanded,
                self.toggle_chord.as_deref(),
            );
            self.transcript.set_rows(projected.rows);
            self.transcript.user_anchors = projected.anchors;
        }
        self.transcript.expanded
    }

    /// A press inside the draft starts a text selection on it, the queued rows
    /// above it answer next, and anywhere else the press belongs to the
    /// transcript, so one gesture means one source.
    pub fn begin_selection(&mut self, position: Position) -> bool {
        if let Some(text) = self
            .composer_text
            .filter(|text| text.input.contains(position))
        {
            let offset = text.offset(&self.composer.editor, position);
            self.composer.editor.select_from(offset, offset);
            self.drag = Some(DragTarget::Composer);
            return true;
        }
        if self.queued.begin(position) {
            self.drag = Some(DragTarget::Queued);
            return true;
        }
        self.drag = self
            .transcript
            .begin_selection(position)
            .then_some(DragTarget::Transcript);
        self.drag.is_some()
    }

    /// Extend the drag on the surface the press named, so a drag that leaves
    /// the draft still covers the last line it crossed.
    pub fn update_selection(&mut self, position: Position) {
        match self.drag {
            Some(DragTarget::Composer) => {
                if let Some(text) = self.composer_text {
                    let offset = text.offset(&self.composer.editor, position);
                    self.composer.editor.select_to(offset);
                }
            }
            Some(DragTarget::Queued) => self.queued.update(position),
            Some(DragTarget::Transcript) => self.transcript.update_selection(position),
            None => {}
        }
    }

    /// Consume the selection, whichever surface owns it.
    pub fn take_selection(&mut self) -> Option<String> {
        match self.drag.take() {
            Some(DragTarget::Composer) => {
                let text = self.composer.editor.selected_text().map(str::to_string);
                self.composer.editor.clear_selection();
                text
            }
            Some(DragTarget::Queued) => self.queued.take(),
            Some(DragTarget::Transcript) => self.transcript.take_selection(),
            None => None,
        }
    }

    /// A double click: the word under the cell on the transcript. The draft
    /// keeps its drag-only selection, and a press outside the transcript stays
    /// the ordinary press it already was. The claimed surface owns the
    /// release, the way [`Self::begin_selection`] hands the drag over.
    pub fn select_word(&mut self, position: Position) -> bool {
        let selected = self.transcript.select_word_at(position);
        if selected {
            self.drag = Some(DragTarget::Transcript);
        }
        selected
    }

    /// The first transcript cell that starts a word, for a test aiming a
    /// double click at painted text.
    #[cfg(test)]
    pub fn transcript_word_cell(&self) -> Option<Position> {
        self.transcript.first_word_cell()
    }

    /// The painted transcript area, for a test aiming a press at the pane.
    #[cfg(test)]
    pub fn transcript_area(&self) -> Rect {
        self.transcript.area
    }

    pub fn scroll_transcript(&mut self, delta: i32) {
        // Scrolling up detaches from the bottom; new content then lands above
        // the viewport instead of pulling it along. Scrolling back down to the
        // last row re-attaches, so an operator never has to rediscover how to
        // resume following.
        let max = self.transcript.max_scroll();
        let next = (self.transcript.scroll as i32 + delta).clamp(0, max as i32) as u16;
        self.transcript.scroll = next;
        self.transcript.follow = next >= max;
        if self.transcript.follow {
            if let Some(pending) = self.pending_transcript.take() {
                self.apply_transcript(&pending);
            }
        }
    }

    /// How far one page of transcript moves: the painted height less two rows
    /// of overlap, so the line read last stays on screen across the jump.
    pub fn transcript_page(&self) -> i32 {
        (self.transcript.area.height as i32 - 2).max(1)
    }

    /// Jump to the oldest row, the way `Home` reads. Going through
    /// `scroll_transcript` keeps the follow rule in one place: a transcript
    /// short enough to fit still counts as following.
    pub fn scroll_transcript_to_start(&mut self) {
        let scroll = self.transcript.scroll as i32;
        self.scroll_transcript(-scroll);
    }

    /// Follow the newest entry again, as opening a Session must: a scroll in a
    /// previous Session used to leave the next one parked at its oldest rows.
    pub fn follow_transcript(&mut self) {
        self.transcript.follow = true;
        if let Some(pending) = self.pending_transcript.take() {
            self.apply_transcript(&pending);
        }
    }

    /// Whether the transcript is showing its newest rows.
    pub fn following(&self) -> bool {
        self.transcript.follow
    }

    /// The first cell of the draft as last painted, so a test can aim a drag at
    /// it instead of guessing where the box landed.
    #[cfg(test)]
    pub fn draft_cell(&self) -> Option<Position> {
        self.composer_text
            .map(|text| Position::new(text.input.x, text.input.y))
    }

    pub fn set_usage(&mut self, usage: Option<&crate::status::UsageSummary>) {
        if let Some(sidebar) = self.sidebar.as_mut() {
            sidebar.usage = usage.cloned();
        }
    }

    pub fn set_usage_hourly(&mut self, usage: Option<&crate::status::HourlyUsage>) {
        if let Some(sidebar) = self.sidebar.as_mut() {
            sidebar.usage_hourly = usage.cloned();
        }
    }

    /// The Session's delegated children, for the sidebar's subagent block.
    pub fn set_subagents(&mut self, rows: &[crate::event::SubagentRow]) {
        if let Some(sidebar) = self.sidebar.as_mut() {
            sidebar.subagents = rows.to_vec();
        }
        self.transcript.subagents = rows.to_vec();
    }

    pub fn set_quota(&mut self, quota: Option<&crate::status::PlanQuota>) {
        if let Some(sidebar) = self.sidebar.as_mut() {
            if sidebar.quota.as_ref() == quota {
                return;
            }
            sidebar.quota = quota.cloned();
        }
    }

    /// Show the Session's Goal in its own section. It is not a todo list: the
    /// checklist answers "what is this turn doing", the Goal answers "why does
    /// this Session exist and what would prove it done".
    pub fn set_goal(&mut self, goal: Option<&crate::session::GoalView>) {
        if let Some(sidebar) = self.sidebar.as_mut() {
            sidebar.goal = goal.cloned();
        }
    }

    /// Show the Session's pending plan in its own section: the Goal says why
    /// it exists, the plan says how it means to get there, and the checklist
    /// says what this turn is doing.
    pub fn set_plan(&mut self, plan: Option<&crate::session::PlanView>) {
        if let Some(sidebar) = self.sidebar.as_mut() {
            sidebar.plan = plan.cloned();
        }
    }

    pub fn set_todos(&mut self, todos: &[crate::session::TodoView]) {
        if let Some(sidebar) = self.sidebar.as_mut() {
            sidebar.todos = todos
                .iter()
                .map(|todo| crate::session::TodoView {
                    content: todo.content.clone(),
                    status: todo.status.clone(),
                })
                .collect();
        }
    }

    pub fn set_changes(&mut self, changes: Option<(usize, u64, u64)>) {
        if let Some(sidebar) = self.sidebar.as_mut() {
            sidebar.changes = changes;
        }
    }

    pub fn set_mode(&mut self, mode: Option<&str>) {
        if let Some(sidebar) = self.sidebar.as_mut() {
            sidebar.mode = mode.map(str::to_string);
        }
    }

    pub fn set_session(&mut self, session: Option<&SessionSummary>) {
        if let Some(sidebar) = self.sidebar.as_mut() {
            sidebar.session = session.cloned();
        }
    }

    pub fn render(&mut self, frame: &mut Frame) {
        self.render_screen(frame, None);
    }

    /// The landing paints this screen too — the same columns, the same
    /// sidebar, the same composer box and facts row — so the first submit
    /// changes nothing on screen but the words. The header rides in the body
    /// while the transcript has no rows of its own, and the first answer
    /// claims the body from it.
    pub fn render_landing(&mut self, frame: &mut Frame, home: &mut Home) {
        self.render_screen(frame, Some(home));
    }

    fn render_screen(&mut self, frame: &mut Frame, mut landing: Option<&mut Home>) {
        // The strip's hits belong to this paint alone: a frame that lays the
        // row out differently must not leave last paint's ranges reachable,
        // and a wire built from them would repeat every fact per frame.
        self.footer_hits.clear();
        let panel_height = self.panel.as_ref().map_or(0, Panel::height);
        // No air bands around the composer. The box draws its own rules above
        // and below, and the facts row sits directly under it: a spare row on
        // either side was a second gap for a boundary the border already marks.
        // Prompts the engine still holds un-promoted sit straight above the
        // input: the queue depth in the title says how many, these rows say
        // what they are, where the operator typed them.
        // The sidebar owns the right column for the window's whole height, so its
        // rule runs to the last row. The conversation is the other column, and
        // the queue and the box are laid out inside it. The state keeps the
        // box's own title; the facts row below it carries the model, so the
        // conversation still ends where the sidebar's rule does.
        self.place_sidebar_hint();
        let (conversation_area, sidebar_area) = match self.sidebar_hidden {
            true => (frame.area(), None),
            false => body_columns(frame.area()),
        };
        let queued_height = queued_rows(&self.transcript.pending_prompts) as u16;
        let composer_constraint = Constraint::Length(composer_height(
            &self.composer,
            composer_column(conversation_area.width),
            frame.area().height,
        ));
        let tasks_height = active_tasks_rows(&self.active_tasks) as u16;
        // A configured status line owns one row above the facts row. The
        // embedded host already carries the facts itself, so the script row is
        // a plain-terminal treatment: two footers would say different things.
        let script_height = u16::from(self.status_line.is_some() && !self.embedded_footer);
        // The embedded host carries the facts on its own row: the terminal
        // reclaims the line for the conversation and the box keeps its bottom
        // edge. A plain terminal keeps the facts row exactly as it has always
        // been — the two layouts are deliberately different treatments.
        let (
            body_area,
            panel_area,
            queued_area,
            tasks_area,
            composer_area,
            script_area,
            status_area,
        ) = if self.embedded_footer {
            let [body_area, panel_area, queued_area, tasks_area, composer_area] =
                Layout::vertical([
                    Constraint::Min(1),
                    Constraint::Length(panel_height),
                    Constraint::Length(queued_height),
                    Constraint::Length(tasks_height),
                    composer_constraint,
                ])
                .areas(conversation_area);
            (
                body_area,
                panel_area,
                queued_area,
                tasks_area,
                composer_area,
                None,
                None,
            )
        } else {
            let [body_area, panel_area, queued_area, tasks_area, composer_area, script_area, status_area] =
                Layout::vertical([
                    Constraint::Min(1),
                    Constraint::Length(panel_height),
                    Constraint::Length(queued_height),
                    Constraint::Length(tasks_height),
                    composer_constraint,
                    Constraint::Length(script_height),
                    Constraint::Length(1),
                ])
                .areas(conversation_area);
            (
                body_area,
                panel_area,
                queued_area,
                tasks_area,
                composer_area,
                Some(script_area),
                Some(status_area),
            )
        };
        // The landing header is the transcript's first block, not a separate
        // screen. The first answer appends below it and later rows scroll it
        // up, so submitting does not clear the page or replace the welcome.
        if let Some(home) = landing.as_mut() {
            let header = home.header_rows(&self.status);
            self.transcript.set_header(header);
        }
        self.transcript.render(frame, body_area);
        if let (Some(sidebar), Some(sidebar_area)) = (self.sidebar.as_mut(), sidebar_area) {
            sidebar.provider = self.status.provider.clone();
            sidebar.render(frame, sidebar_area);
        }
        if let Some(panel) = self.panel.as_ref() {
            panel.render(frame, panel_area, self.lang, &self.transcript.theme);
        }
        render_queued(
            frame,
            queued_area,
            &self.transcript.pending_prompts,
            &self.transcript.theme,
        );
        // The queued rows are read back so a drag copies the text it covered,
        // and the highlight lands on the same cells. Snapshotting refreshes the
        // cells only: the drag's anchor has to survive the frames drawn between
        // a press and its release. An empty queue keeps no cells, so a press on
        // the band falls through to the transcript.
        if self.transcript.pending_prompts.is_empty() {
            self.queued.clear();
        } else {
            self.queued.snapshot(frame, queued_area);
            self.queued.paint(frame);
        }
        render_active_tasks(
            frame,
            tasks_area,
            &self.active_tasks,
            self.lang,
            &self.transcript.theme,
        );
        self.composer_text =
            render_composer(frame, composer_area, &self.composer, &self.transcript.theme);
        // The facts get their own row under the box: the state is the box's
        // title, while the model and any exception the run raised are read as
        // one line the border no longer has to carry.
        if let Some(status_area) = status_area {
            render_composer_status(
                frame,
                status_area,
                &self.status,
                self.leader_hint.as_deref(),
                &mut self.footer_hits,
                &self.transcript.theme,
            );
        }
        // The operator's own row: one line, plain text, drawn above the facts
        // so it reads as an addition to the status area rather than a second
        // composer.
        if let (Some(area), Some(line)) = (script_area, self.status_line.as_deref()) {
            frame.render_widget(
                Paragraph::new(Line::from(Span::styled(
                    line.to_string(),
                    Style::new().fg(self.transcript.theme.palette.text_muted),
                ))),
                area,
            );
        }
        // The rule separates the columns; it is not part of either one. Paint it
        // last, after every pane, together with the empty column left of it: no
        // pane prints there, so nothing can leave a gap in the divider or tint
        // it with that row's colour. That is what a Windows terminal showed as
        // a broken rule with green remnants in it. The rule is a frame edge, so
        // it takes the border colour the composer's box does: `text_muted` is
        // the colour of secondary text, and read as a white line down the page.
        if let Some(area) = sidebar_area {
            let style = Style::new()
                .fg(self.transcript.theme.palette.border)
                .bg(self.transcript.theme.palette.background);
            paint_divider(frame.buffer_mut(), area, style);
        }
    }
}

/// The two cells the divider is painted with.
///
/// `│` draws one rule: the terminal fonts' ink is taller than the line box,
/// so consecutive rows connect. ASCII `|` is only as tall as the ascent, and
/// the gap at every cell boundary reads as a dashed line.
///
/// The trailing space is part of the cell's symbol so that the buffer declares
/// the rule two columns wide. `│` is East Asian Ambiguous — one column to
/// `unicode-width`, two to a CJK console — and a console that lays it out over
/// two cells must not then receive a write for the second one: that write
/// covers half the glyph, which is what broke the rule before #3406. Declaring
/// two cells makes the diff skip the second one, while the trailing space
/// paints it on a terminal that lays the glyph out one column wide. Nothing is
/// laid out over either cell, so the rule is solid on both.
const DIVIDER_RULE: &str = "│ ";

/// Paint the divider column and the empty column left of it.
///
/// [`body_columns`] lays no pane out over the column left of the rule, so no
/// glyph sits beside it. A terminal that lays a character out two columns wide
/// where `unicode-width` counts one — the East Asian Ambiguous symbols the
/// transcript prints, on a CJK console — would otherwise let a glyph in that
/// last column cover the rule's cell. The gutter itself is sent only when it
/// changes: such a glyph ends in it, and rewriting the cell would erase the
/// glyph's first half with it.
///
/// The rule is marked [`CellDiffOption::AlwaysUpdate`]: ratatui sends only
/// cells that changed, so a terminal that dropped that row (a resize, a host
/// renderer) would otherwise keep the gap forever. Every frame carries it,
/// which heals such a row on the next draw.
fn paint_divider(buffer: &mut ratatui::buffer::Buffer, area: Rect, style: Style) {
    if area.x == 0 {
        return;
    }
    for y in area.y..area.y + area.height {
        buffer[(area.x - 1, y)]
            .set_symbol(" ")
            .set_style(Style::new().bg(style.bg.unwrap_or(Color::Reset)));
        buffer[(area.x, y)]
            .set_symbol(DIVIDER_RULE)
            .set_style(style)
            .set_diff_option(CellDiffOption::AlwaysUpdate);
    }
}

pub struct TitlePane {
    label: String,
    status: Option<String>,
    /// The status reports a problem with the run (for example, the engine
    /// stopped reporting) rather than routine activity.
    status_alert: bool,
    theme: Theme,
}

impl TitlePane {
    fn new(workspace: &Path, theme: Theme) -> Self {
        let name = workspace
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| workspace.display().to_string());
        Self {
            label: format!(" {name} · {} · v{}", git_branch(workspace), crate::VERSION),
            status: None,
            status_alert: false,
            theme,
        }
    }
}

fn git_branch(workspace: &Path) -> String {
    // `git rev-parse --abbrev-ref HEAD` costs a process at startup; the answer
    // is one file read. A linked worktree keeps `.git` as a file that names
    // its gitdir, so both shapes are read here.
    let dot_git = workspace.join(".git");
    let git_dir = if dot_git.is_dir() {
        dot_git
    } else {
        std::fs::read_to_string(&dot_git)
            .ok()
            .and_then(|line| {
                let path = Path::new(line.trim().strip_prefix("gitdir: ")?);
                Some(if path.is_absolute() {
                    path.to_path_buf()
                } else {
                    workspace.join(path)
                })
            })
            .unwrap_or(dot_git)
    };
    let Ok(head) = std::fs::read_to_string(git_dir.join("HEAD")) else {
        return "no git".to_string();
    };
    // A detached HEAD prints "HEAD" in git's own words; the label keeps saying
    // that instead of inventing a short id of its own.
    match head.trim().strip_prefix("ref: ") {
        Some(reference) => reference
            .strip_prefix("refs/heads/")
            .unwrap_or(reference)
            .to_string(),
        None => "HEAD".to_string(),
    }
}

impl TitlePane {
    pub fn set_status(&mut self, status: Option<String>) {
        self.status = status;
    }

    pub fn set_status_alert(&mut self, alert: bool) {
        self.status_alert = alert;
    }

    #[cfg(test)]
    pub fn status(&self) -> Option<&str> {
        self.status.as_deref()
    }

    #[cfg(test)]
    pub fn status_alert(&self) -> bool {
        self.status_alert
    }

    fn set_theme(&mut self, theme: Theme) {
        self.theme = theme;
    }
}

impl Pane for TitlePane {
    fn render(&mut self, frame: &mut Frame, area: Rect) {
        let palette = self.theme.palette;
        // The header names what this screen is: the workspace and branch carry
        // the body colour so the eye has an anchor at the top, while the status
        // stays quiet and colour is reserved for the state that needs the
        // operator (`status_alert`).
        let style = Style::new().fg(palette.text).bg(palette.background);
        let mut spans = vec![Span::styled(format!("{} ", self.label), style)];
        if let Some(status) = &self.status {
            let color = match self.status_alert {
                true => palette.warning,
                false => palette.text_muted,
            };
            spans.push(Span::styled(
                format!("· {status} "),
                Style::new().fg(color).bg(palette.background),
            ));
        }
        frame.render_widget(Paragraph::new(Line::from(spans)), area);
    }
}

/// A compaction pass the run is inside. The tail row needs the scale, the start
/// time and the payload the engine reported so a long summary says what it is
/// reading instead of only that something is running.
#[derive(Debug, Clone)]
pub struct CompactionView {
    pub segment: u64,
    pub total: u64,
    pub since: Instant,
    pub detail: String,
}

impl CompactionView {
    pub fn new(segment: u64, total: u64, detail: String) -> Self {
        Self {
            segment: segment.max(1),
            total: total.max(1),
            since: Instant::now(),
            detail,
        }
    }
}

pub struct TranscriptPane {
    theme: Theme,
    /// The chrome language a streamed draft's Thinking line paints in. The
    /// transcript's committed rows keep the language their turn ran in.
    lang: Lang,
    /// The projection's rows, unwrapped. A frame wraps them once per width
    /// into `body` and paints only its viewport, so a keystroke costs the
    /// window rather than the whole Session.
    rows: Vec<Row>,
    /// The streamed answer that the next projection replaces. Kept apart from
    /// `rows` so a projection can drop it in one assignment.
    draft_source: Option<Vec<DraftPart>>,
    draft: Vec<Row>,
    /// A delta arrived and `draft` has not been rebuilt yet.
    draft_dirty: bool,
    draft_built: Option<Instant>,
    /// The transcript rows already wrapped into `body`, and the width they
    /// were wrapped at. `body_ends[i]` is how long `body` is after wrapping
    /// row `i`, so a projection that changes only its tail drops the wrapped
    /// rows after the change and keeps the rest.
    body: Vec<Line<'static>>,
    /// The landing header as the first rows of `body`. It scrolls with the
    /// conversation instead of being replaced by the first projection, so the
    /// welcome does not vanish (and the screen does not look cleared) when the
    /// first answer arrives.
    header: Vec<Row>,
    header_body_len: usize,
    header_width: Option<u16>,
    body_rows: usize,
    body_ends: Vec<usize>,
    body_width: Option<u16>,
    /// The streamed draft wrapped to `width`, cached against its version.
    draft_rows: Vec<Line<'static>>,
    width: u16,
    draft_version: u64,
    draft_rows_built: u64,
    /// How many logical rows `render` has wrapped, so a test can prove an
    /// appended projection rewraps only its tail.
    #[cfg(test)]
    wrapped_rows_for_tests: usize,
    /// What the operator typed that the engine still holds un-promoted, in
    /// admission order. The shell paints these as rows right above the input:
    /// while a busy turn holds an input in its queue the only signal used to be
    /// the "1 queued" count, which reads as a lost message.
    pending_prompts: Vec<String>,
    scroll: u16,
    /// Follow the tail while new projections arrive. Any manual scroll clears
    /// it, so reading history is not interrupted by committed events.
    follow: bool,
    /// Row-flow position of each operator prompt and its first line, so a
    /// scrolled-back viewport names the question its top row belongs to.
    user_anchors: Vec<(usize, String)>,
    /// A tool the run has started but not finished. It streams into the tail
    /// as the spinner row the TS transcript keeps under the running step.
    running_tool: Option<String>,
    /// Delegated Sessions still working, one block each. They ride the tail
    /// while the operator follows it, above the single running-tool row.
    subagents: Vec<crate::event::SubagentRow>,
    /// A compaction pass the run is inside. It has no tool call to name, and a
    /// pass visible only in the status strip left a reader watching a
    /// transcript that never moved.
    running_compaction: Option<CompactionView>,
    /// Tool results render at their folded budget unless this is on.
    expanded: bool,
    /// The transcript's inner area from the last frame, in screen coordinates.
    /// Mouse selection is expressed in the same space so a drag copies exactly
    /// the cells the operator sees.
    area: Rect,
    /// Anchor and head of the current drag, in screen coordinates.
    selection: Option<(Position, Position)>,
    /// Symbols of the last rendered frame, one row of cells per line. Wide
    /// characters own their first cell and leave the continuation empty, so a
    /// column index is a screen column.
    rendered: Vec<Vec<String>>,
    /// Table hover payload per wrapped body line, aligned with `body`.
    body_meta: Vec<Option<TableHover>>,
    /// Table rows the pointer can reach on the last frame, in screen
    /// coordinates. Rebuilt every frame from `mouse` position and the wrapped
    /// rows, so moving off a table clears the tip without stored state.
    table_hover: Vec<TableHoverRow>,
}

/// How long a streamed draft may lag the deltas that arrived. Re-parsing a long
/// answer per token is quadratic; 20 refreshes a second are indistinguishable
/// from more.
pub(crate) const DRAFT_REFRESH: Duration = Duration::from_millis(50);

impl TranscriptPane {
    /// Whether nothing has been projected into the pane yet. The landing
    /// paints its header into the body only while the transcript has no rows
    /// of its own; the first projection claims the body from the header.
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty() && self.draft.is_empty()
    }

    fn new(theme: Theme) -> Self {
        Self {
            theme,
            lang: Lang::En,
            rows: Vec::new(),
            draft_source: None,
            draft: Vec::new(),
            draft_dirty: false,
            draft_built: None,
            body: Vec::new(),
            header: Vec::new(),
            header_body_len: 0,
            header_width: None,
            body_rows: 0,
            body_ends: Vec::new(),
            body_width: None,
            draft_rows: Vec::new(),
            width: 0,
            draft_version: 0,
            draft_rows_built: 0,
            #[cfg(test)]
            wrapped_rows_for_tests: 0,
            pending_prompts: Vec::new(),
            scroll: 0,
            follow: true,
            user_anchors: Vec::new(),
            running_tool: None,
            subagents: Vec::new(),
            running_compaction: None,
            expanded: false,
            area: Rect::default(),
            selection: None,
            rendered: Vec::new(),
            body_meta: Vec::new(),
            table_hover: Vec::new(),
        }
    }

    /// Replace the projection's rows. Only the rows that changed invalidate
    /// their wrapped output; an appended turn keeps the history already
    /// wrapped instead of re-wrapping the whole Session.
    fn set_rows(&mut self, rows: Vec<Row>) {
        let keep = self
            .rows
            .iter()
            .zip(&rows)
            .take_while(|(old, new)| old == new)
            .count();
        self.body_rows = self.body_rows.min(keep);
        self.body_ends.truncate(self.body_rows);
        self.body.truncate(
            self.body_ends
                .last()
                .copied()
                .unwrap_or(self.header_body_len),
        );
        self.body_meta.truncate(self.body.len());
        self.rows = rows;
    }

    /// Install the landing header as the transcript's first block. The header
    /// is part of the scrollable body: the first answer appends below it and
    /// later rows push it up, the way Claude Code keeps its welcome with the
    /// conversation instead of switching pages.
    pub fn set_header(&mut self, header: Vec<Row>) {
        if self.header == header {
            return;
        }
        self.header = header;
        self.header_width = None;
        self.body.clear();
        self.body_meta.clear();
        self.body_ends.clear();
        self.body_rows = 0;
        self.body_width = None;
    }

    /// The active children, one block each: a title, the live run clock and
    /// token count, then the tail of that child's tool calls. More than three
    /// children fold into a count so the dashboard cannot own the whole screen.
    fn subagent_lines(&self, width: u16, now: u64) -> Vec<Line<'static>> {
        let palette = self.theme.palette;
        let running = self
            .subagents
            .iter()
            .filter(|row| row.busy)
            .collect::<Vec<_>>();
        if running.is_empty() {
            return Vec::new();
        }
        let frame = SPINNER_FRAMES[(now / 160) as usize % SPINNER_FRAMES.len()];
        let mut lines = Vec::new();
        for (index, row) in running.iter().take(3).enumerate() {
            if index > 0 {
                lines.push(Line::from(""));
            }
            let kind = match row.explore {
                true => "EXPLORE",
                false => "TASK",
            };
            lines.push(Line::from(vec![
                Span::styled(format!("{frame} "), Style::new().fg(palette.text_muted)),
                Span::styled(
                    format!("{kind} "),
                    Style::new().fg(palette.accent).add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    fit(&row.title, width.saturating_sub(10) as usize),
                    Style::new().fg(palette.text),
                ),
            ]));
            let age = row
                .started_at_ms
                .map(|started| Self::subagent_age(now.saturating_sub(started)))
                .unwrap_or_else(|| "running".into());
            let mut live = self
                .lang
                .tf("subagents.live", &[&age, &Self::token_count(row.tokens)]);
            if row.stalled {
                let idle = row
                    .idle_ms
                    .map(Self::subagent_age)
                    .unwrap_or_else(|| "?".into());
                live.push_str(&format!(
                    " · {}",
                    self.lang.tf("subagents.stalled", &[&idle])
                ));
            }
            lines.push(Line::from(Span::styled(
                format!("  {live}"),
                Style::new().fg(match row.stalled {
                    true => palette.warning,
                    false => palette.text_muted,
                }),
            )));
            let start = row.tools.len().saturating_sub(3);
            for tool in &row.tools[start..] {
                let current = matches!(tool.state.as_str(), "planned" | "dispatched");
                let detail = match tool.detail.is_empty() {
                    true => tool.name.clone(),
                    false => format!("{} {}", Self::tool_verb(&tool.name), tool.detail),
                };
                lines.push(Line::from(Span::styled(
                    format!("  {}", fit(&detail, width.saturating_sub(4) as usize)),
                    match current {
                        true => Style::new().fg(palette.accent),
                        false => Style::new().fg(palette.text_muted),
                    },
                )));
            }
        }
        if running.len() > 3 {
            let more = self
                .lang
                .tf("subagents.more", &[&(running.len() - 3).to_string()]);
            lines.push(Line::from(Span::styled(
                format!("  {more}"),
                Style::new().fg(palette.text_muted),
            )));
        }
        lines
    }

    fn subagent_age(ms: u64) -> String {
        let seconds = ms / 1000;
        match seconds {
            0..=59 => format!("{seconds}s"),
            60..=3599 => format!("{}m {:02}s", seconds / 60, seconds % 60),
            _ => format!("{}h {:02}m", seconds / 3600, (seconds % 3600) / 60),
        }
    }

    fn token_count(tokens: u64) -> String {
        match tokens {
            1_000_000.. => format!("{:.1}M", tokens as f64 / 1_000_000.0),
            1_000.. => format!("{:.1}k", tokens as f64 / 1_000.0),
            _ => tokens.to_string(),
        }
    }

    fn tool_verb(name: &str) -> &'static str {
        match name {
            "read_file" | "read_image" => "READ",
            "grep" => "SEARCH",
            "glob" => "GLOB",
            "list_files" => "LIST",
            "bash" | "run_command" => "BASH",
            "task" => "TASK",
            "codegraph_explore" => "EXPLORE",
            _ => "TOOL",
        }
    }

    /// Record what the model is streaming. The lines are rendered on the next
    /// frame at most `DRAFT_REFRESH` apart instead of once per delta.
    fn set_draft(&mut self, parts: &[DraftPart]) {
        if parts.is_empty() {
            self.draft_source = None;
            self.draft.clear();
            self.draft_rows.clear();
            self.draft_dirty = false;
            self.draft_version += 1;
            return;
        }
        self.draft_source = Some(parts.to_vec());
        self.draft_dirty = true;
    }

    /// The largest scrollable row offset. Wrapped rows, because that is what
    /// the viewport scrolls; the logical lines are a fallback before the first
    /// frame.
    fn max_scroll(&self) -> u16 {
        let rows = match self.body.len() + self.draft_rows.len() {
            0 => self.rows.len(),
            rows => rows,
        };
        // `render` parks the tail at `rows - viewport`, so that is the largest
        // offset a scroll may reach. Clamping at `rows - 1` used to leave a
        // wheel scrolling back towards the newest turn short of the tail, and
        // `follow` then stayed off until the operator overscrolled. Before the
        // first frame the viewport is unknown and the logical lines are the
        // fallback.
        rows.saturating_sub(self.area.height as usize) as u16
    }

    /// `/lang` re-labels a streamed draft: the Thinking line is the only
    /// chrome text here, so a switch rebuilds it in the picked language.
    fn set_lang(&mut self, lang: Lang) {
        if self.lang == lang {
            return;
        }
        self.lang = lang;
        // `refresh_draft` skips an up-to-date draft, so mark one in flight
        // stale or its old-language label would survive the switch.
        if self.draft_source.is_some() {
            self.draft_dirty = true;
        }
        self.refresh_draft(true);
    }

    fn refresh_draft(&mut self, force: bool) {
        if !self.draft_dirty {
            return;
        }
        if !force
            && self
                .draft_built
                .is_some_and(|at| at.elapsed() < DRAFT_REFRESH)
        {
            return;
        }
        self.draft = draft_lines(
            self.draft_source.as_deref().unwrap_or(&[]),
            &self.theme,
            self.lang,
            now_ms(),
        );
        self.draft_dirty = false;
        self.draft_built = Some(Instant::now());
        self.draft_version += 1;
    }
}

impl Pane for TranscriptPane {
    fn render(&mut self, frame: &mut Frame, area: Rect) {
        let palette = self.theme.palette;
        self.refresh_draft(false);
        // The transcript fills its column edge to edge: the composer below it
        // starts on the window's first column and the sidebar's rule sits on
        // this column's last one, so an inset here left the text floating
        // between two edges that the rows around it touch.
        let content = area;
        let resized = content.width != self.width;
        if self.body_width != Some(content.width) || self.header_width != Some(content.width) {
            self.body.clear();
            self.body_meta.clear();
            self.body_ends.clear();
            self.body_rows = 0;
            self.body_width = Some(content.width);
            self.header_width = Some(content.width);
            self.header_body_len = 0;
            if !self.header.is_empty() {
                let wrapped = wrap_rows(&self.header, content.width);
                self.header_body_len = wrapped.len();
                self.body.extend(wrapped);
                self.body_meta
                    .extend(std::iter::repeat_n(None, self.header_body_len));
            }
        }
        while self.body_rows < self.rows.len() {
            let (wrapped, meta) = {
                let row = &self.rows[self.body_rows];
                wrap_rows_meta(std::slice::from_ref(row), content.width)
            };
            self.body.extend(wrapped);
            self.body_meta.extend(meta);
            self.body_ends.push(self.body.len());
            self.body_rows += 1;
            #[cfg(test)]
            {
                self.wrapped_rows_for_tests += 1;
            }
        }
        if resized || self.draft_version != self.draft_rows_built {
            self.draft_rows = wrap_rows(&self.draft, content.width);
            self.draft_rows_built = self.draft_version;
        }
        self.width = content.width;
        let viewport = area.height as usize;
        let draft_end = self.body.len() + self.draft_rows.len();
        let rows = draft_end;
        if self.follow {
            self.scroll = rows.saturating_sub(viewport) as u16;
        } else {
            // A detached reader keeps their offset across a projection that
            // only grew the transcript; a shorter one still has to settle on
            // the last full viewport instead of a window running past the end.
            self.scroll = self.scroll.min(rows.saturating_sub(viewport) as u16);
        }
        let start = (self.scroll as usize).min(rows.saturating_sub(1));
        let mut visible = (start..rows)
            .take(viewport)
            .map(|row| match row < self.body.len() {
                true => self.body[row].clone(),
                false => self.draft_rows[row - self.body.len()].clone(),
            })
            .collect::<Vec<_>>();
        let mut visible_meta = (start..rows)
            .take(viewport)
            .map(|row| match row < self.body.len() {
                true => self.body_meta.get(row).cloned().flatten(),
                false => None,
            })
            .collect::<Vec<_>>();
        // Active delegated Sessions ride the tail as one block each. They sit
        // above the single running-tool row, so the host row still answers
        // "what is this Session doing" while the blocks answer "what are its
        // children doing".
        if self.follow {
            for line in self.subagent_lines(content.width, now_ms()) {
                if visible.len() == viewport {
                    visible.remove(0);
                    visible_meta.remove(0);
                }
                visible.push(line);
                visible_meta.push(None);
            }
        }
        // The call in flight rides the tail as one spinner row. It takes the
        // bottom slot from the oldest visible row, so the newest output stays
        // on screen with the step that is still working.
        if let Some(label) = self.running_tool.as_ref().filter(|_| self.follow) {
            if visible.len() == viewport {
                visible.remove(0);
                visible_meta.remove(0);
            }
            let frame = SPINNER_FRAMES[(now_ms() / 160) as usize % SPINNER_FRAMES.len()];
            // This row never passes the wrapper that clips completed rows, so
            // it clips itself: a long in-flight call used to ride the tail
            // across the divider into the sidebar. "{frame} running " is ten
            // display cells.
            let label = fit(label, (content.width as usize).saturating_sub(10));
            visible.push(Line::from(Span::styled(
                format!("{frame} running {label}"),
                Style::new().fg(palette.text_muted),
            )));
            visible_meta.push(None);
        }
        // A compaction pass is the other work with no tool call to name: the
        // summary runs on its own model calls, and a transcript that never
        // moved while it happened read as a stalled turn.
        if let Some(view) = self.running_compaction.as_ref().filter(|_| self.follow) {
            if visible.len() == viewport {
                visible.remove(0);
                visible_meta.remove(0);
            }
            let frame = SPINNER_FRAMES[(now_ms() / 160) as usize % SPINNER_FRAMES.len()];
            let elapsed = duration_ms(view.since.elapsed().as_millis() as u64);
            let mut label = format!(
                "compacting context {}/{} · {elapsed}",
                view.segment, view.total
            );
            if !view.detail.is_empty() {
                label.push_str(" · ");
                label.push_str(&view.detail);
            }
            let label = fit(&label, (content.width as usize).saturating_sub(2));
            visible.push(Line::from(Span::styled(
                format!("{frame} {label}"),
                Style::new().fg(palette.text_muted),
            )));
            visible_meta.push(None);
        }
        // Scrolling back loses the question a view belongs to: the viewport's
        // first row names the nearest prompt at or above it, painted over that
        // row the way a sticky header is. The prompt's own first row needs no
        // reminder, so the marker starts one row past it.
        if !self.follow && start < self.body.len() {
            if let Some((_, prompt)) = self.user_anchors.iter().rev().find(|(row, _)| *row < start)
            {
                let first = prompt.lines().next().unwrap_or_default();
                if !first.is_empty() {
                    let width = (content.width as usize).saturating_sub(2);
                    visible[0] = Line::from(Span::styled(
                        format!("❯ {}", fit(first, width.saturating_sub(2))),
                        Style::new().fg(palette.primary),
                    ))
                    .style(Style::new().bg(palette.surface));
                    visible_meta[0] = None;
                }
            }
        }
        // A row that carries its own background is a panel band: padding it to
        // the pane's edge paints the block the way a box background would,
        // instead of a grey smear that stops at the last character.
        let width = content.width as usize;
        for line in &mut visible {
            if line.style.bg.is_some() {
                let used = line.width();
                if used < width {
                    // A band pads in its own ink: a diff row's tint must stay
                    // the row's green or red all the way to the edge, not fade
                    // into the panel surface mid-block.
                    let ink = line.style.bg.unwrap_or(palette.surface);
                    line.spans
                        .push(Span::styled(" ".repeat(width - used), Style::new().bg(ink)));
                }
            }
        }
        // Borderless, like the TypeScript layout this mirrors: a frame around
        // the transcript only steals columns from the text.
        self.table_hover = visible_meta
            .iter()
            .enumerate()
            .filter_map(|(index, meta)| {
                let meta = meta.as_ref()?;
                Some(TableHoverRow {
                    row: content.y + index as u16,
                    span: (
                        content.x + meta.offset,
                        content.x + meta.offset + meta.width.saturating_sub(1),
                    ),
                    header: meta.header.clone(),
                    cells: meta.cells.clone(),
                })
            })
            .collect();
        frame.render_widget(
            Paragraph::new(visible).style(Style::new().fg(palette.text).bg(palette.background)),
            content,
        );
        self.area = content;
        // Only a drag reads the cells back, so an idle frame does not copy the
        // viewport into strings.
        if self.selection.is_some() {
            self.snapshot(frame, content);
            self.paint_selection(frame, content);
        }
    }
}

/// One piece of the streaming answer, in the order the engine produced it.
///
/// A provider turn interleaves prose and tool calls; keeping them in separate
/// fields painted every call after every paragraph, which is not the order the
/// work happened in and is not the order the committed message will show.
#[derive(Debug, Clone)]
pub enum DraftPart {
    Reasoning(String),
    Text(String),
    Call { name: String, arguments: String },
}

/// A projected transcript line plus its wrap behavior, mirroring the TS
/// layout's container model: `hang` is the display-cell width of the leading
/// prefix (the `● ` bullet, the `┃` user panel edge) that stays painted on
/// every wrapped row, so the text wraps inside the width that remains — the
/// way the TS markdown box wraps inside its padded container. `keep` is the
/// leading slice of that prefix that is structural and survives on every
/// continuation unchanged (the user panel's `┃` edge); the rest of the prefix
/// is blanked on continuations, the way the TS `❯` marker leads only the first
/// row. `wrap: false` is TS `wrapMode="none"`: the row is clipped to the
/// width, never folded.
#[derive(Clone, PartialEq)]
pub struct Row {
    pub(crate) line: Line<'static>,
    pub(crate) hang: u16,
    pub(crate) keep: u16,
    pub(crate) wrap: bool,
    /// A table row's structure: the pane lays it out at the width it has
    /// instead of folding the pre-painted line. `None` for prose.
    pub(crate) table: Option<markdown::TableMeta>,
}

impl Row {
    /// A full-width wrapping row with no hanging prefix.
    pub(crate) fn plain(line: Line<'static>) -> Self {
        Self {
            line,
            hang: 0,
            keep: 0,
            wrap: true,
            table: None,
        }
    }

    /// A row whose text wraps under a fixed leading prefix that continuations
    /// blank out (the `● ` bullet, the `❯` marker column).
    fn hung(line: Line<'static>, hang: u16) -> Self {
        Self {
            line,
            hang,
            keep: 0,
            wrap: true,
            table: None,
        }
    }

    /// Like [`Row::hung`], but the first `keep` cells of the prefix are
    /// structural and repeat on every continuation (the `┃` panel edge).
    fn hung_with_edge(line: Line<'static>, hang: u16, keep: u16) -> Self {
        Self {
            line,
            hang,
            keep,
            wrap: true,
            table: None,
        }
    }

    /// A row that clips instead of folding (`wrapMode="none"`).
    fn clipped(line: Line<'static>) -> Self {
        Self {
            line,
            hang: 0,
            keep: 0,
            wrap: false,
            table: None,
        }
    }

    /// A table row: `line` carries the hanging prefix only, and the table
    /// metadata supplies the cells at wrap time.
    fn table_hung(line: Line<'static>, table: markdown::TableMeta, hang: u16) -> Self {
        Self {
            line,
            hang,
            keep: 0,
            wrap: false,
            table: Some(table),
        }
    }
}

/// The display width of a line's leading indentation.
///
/// Tool rows are indented by design: a header opens with its state glyph and a
/// result with the `  │ ` gutter. Wrapped as plain text, a continuation started
/// at column zero and `  │ line` read as two unrelated rows — which is
/// what made a narrow pane look like the prose wrapped early. The continuation
/// hangs under the indent the row was projected with instead.
fn tool_row_shape(line: &Line<'static>) -> (u16, u16) {
    // Every tool row is projected with a fixed prefix: `● ` for a header,
    // `  │ ` for a result body, `  ⎿ ` for a one-line summary. That prefix is
    // what continuations must stay inside — and the drawn part of it (`●`, `│`,
    // `⎿`) is structural, so it repeats instead of being blanked.
    //
    // Blanking it turned a wrapped command output into text starting at column
    // three with no gutter, which is the "all piled into one block" an operator
    // sees on a long line: the box edges vanished exactly on the rows that
    // needed them most.
    let Some(first) = line.spans.first() else {
        return (0, 0);
    };
    // Display cells, not chars: the gutter glyphs (`│`, `⎿`) are one cell each,
    // but counting them as chars is how a wide glyph shifted the prefix.
    let prefix = first.content.as_ref();
    let spaces = prefix.chars().take_while(|c| *c == ' ').count();
    if spaces == 0 {
        // `● ` — the two-cell marker column hangs, and the bullet repeats.
        return (2, 2);
    }
    // The whole prefix is drawn again on continuations: the leading blanks,
    // the gutter glyph, and the blank after it. Tool rows are projected as
    // `  │ <text>` / `  ⎿ <text>` (and `● <text>`), so the prefix is the
    // leading blank run plus exactly one glyph plus the blank following it.
    let leading = prefix.len() - prefix.trim_start().len();
    let rest = &prefix[leading..];
    let glyph = rest.chars().next().map(|c| c.len_utf8()).unwrap_or(0);
    let after_glyph = &rest[glyph..];
    let separator = after_glyph.len() - after_glyph.trim_start().len();
    let hang = prefix[..leading + glyph + separator]
        .width()
        .min(u16::MAX as usize) as u16;
    (hang, hang)
}

/// Split styled lines into rows no wider than `width` display cells, so the
/// transcript is wrapped once per width instead of once per frame. Breaks
/// prefer the last blank on the row, like the word wrapping it replaces, and
/// only a word longer than the row is cut mid-word. Styles and alignment
/// survive the split; a wide character never straddles a row.
#[cfg(test)]
fn wrap_lines(lines: &[Line<'static>], width: u16) -> Vec<Line<'static>> {
    let rows: Vec<Row> = lines.iter().cloned().map(Row::plain).collect();
    wrap_rows(&rows, width)
}

/// Wrap projected rows to `width` display cells, honoring each row's hanging
/// prefix and clip mode.
fn wrap_rows(rows: &[Row], width: u16) -> Vec<Line<'static>> {
    wrap_rows_meta(rows, width).0
}

/// The cells a clipped table row still holds, and the screen cells the table
/// occupies, so the app can show the whole row while the pointer is on it.
#[derive(Clone)]
pub struct TableHover {
    pub header: Vec<String>,
    pub cells: Vec<String>,
    pub offset: u16,
    pub width: u16,
}

/// One table row the pointer can reach: its screen row, the columns the table
/// occupies, and the full cells the line had to clip.
#[derive(Clone)]
pub struct TableHoverRow {
    pub row: u16,
    pub span: (u16, u16),
    pub header: Vec<String>,
    pub cells: Vec<String>,
}

/// Wrap rows and, per emitted line, keep the table row it came from.
fn wrap_rows_meta(rows: &[Row], width: u16) -> (Vec<Line<'static>>, Vec<Option<TableHover>>) {
    let width = width.max(1) as usize;
    let mut out = Vec::with_capacity(rows.len());
    let mut hover = Vec::with_capacity(rows.len());
    for row in rows {
        if let Some(table) = &row.table {
            let available = width.saturating_sub(row.hang as usize).max(4);
            let rendered = layout_table(table, available);
            let mut spans = row.line.spans.clone();
            spans.push(Span::styled(rendered.text, table.style));
            out.push(Line::from(spans).style(row.line.style));
            hover.push(match table.kind {
                markdown::TableKind::Rule => None,
                markdown::TableKind::Header => Some(TableHover {
                    header: Vec::new(),
                    cells: table.cells.clone(),
                    offset: row.hang,
                    width: rendered.width as u16,
                }),
                markdown::TableKind::Body => Some(TableHover {
                    header: table.header.clone(),
                    cells: table.cells.clone(),
                    offset: row.hang,
                    width: rendered.width as u16,
                }),
            });
            continue;
        }
        wrap_plain_row(row, width, &mut out);
        hover.resize(out.len(), None);
    }
    (out, hover)
}

/// The non-table path of [`wrap_rows_meta`], unchanged from the wrapper it
/// came out of.
fn wrap_plain_row(row: &Row, width: usize, out: &mut Vec<Line<'static>>) {
    // Blank rows are spacing, not content: they pass through untouched.
    if row.line.spans.is_empty() {
        out.push(row.line.clone());
        return;
    }
    let cells = row
        .line
        .spans
        .iter()
        .flat_map(|span| {
            span.content
                .chars()
                .map(move |character| (character, span.style))
        })
        .collect::<Vec<_>>();
    if !row.wrap {
        // A clipped row keeps its start and drops the overflow, the way
        // TS `wrapMode="none"` never folds a status line.
        let mut used = 0;
        let mut end = 0;
        while end < cells.len() {
            let cell = cells[end].0.width().unwrap_or(0);
            if used + cell > width {
                break;
            }
            used += cell;
            end += 1;
        }
        out.push(row_from(&cells[..end], &row.line));
        return;
    }
    // `hang` is a display-cell width while `cells` holds one entry per
    // char, so a prefix measured across wide characters can ask for more
    // entries than the row carries; clamp so the slices below stay in
    // range instead of panicking on CJK-heavy rows.
    let hang = (row.hang as usize)
        .min(width.saturating_sub(1))
        .min(cells.len());
    if hang == 0 || cells_width(&cells) <= width {
        if hang == 0 {
            out.extend(wrap_cells(&cells, width, &row.line));
        } else {
            out.push(row_from(&cells, &row.line));
        }
        return;
    }
    // Container model: the prefix stays fixed on every row and the text
    // wraps inside the width that remains. The first row reuses the
    // projected prefix verbatim; continuation rows keep the structural
    // leading slice (`keep`, the `┃` panel edge) and blank the rest to the
    // prefix's trailing style, which is where the TS text element starts
    // its wrapped lines.
    let prefix = &cells[..hang];
    let text = &cells[hang..];
    if text.is_empty() {
        // The clamped prefix swallowed the whole row: keeping it beats
        // dropping it, which is what an empty chunk list would do.
        out.push(row_from(&cells, &row.line));
        return;
    }
    let budget = width - hang;
    let blank = prefix
        .last()
        .map(|(_, style)| (' ', *style))
        .unwrap_or((' ', Style::new()));
    let keep = (row.keep as usize).min(hang);
    let mut first = true;
    for chunk in chunk_cells(text, budget) {
        let line = match first {
            true => {
                first = false;
                row_from(prefix.iter().chain(chunk.iter()), &row.line)
            }
            false => row_from(
                prefix[..keep]
                    .iter()
                    .chain(std::iter::repeat_n(&blank, hang - keep))
                    .chain(chunk.iter()),
                &row.line,
            ),
        };
        out.push(line);
    }
}

/// One table line painted to `available` display cells.
struct RenderedTable {
    text: String,
    width: usize,
}

fn layout_table(table: &markdown::TableMeta, available: usize) -> RenderedTable {
    let widths = fit_columns(&table.natural, available);
    let text = match table.kind {
        markdown::TableKind::Rule => widths
            .iter()
            .map(|width| "─".repeat(*width))
            .collect::<Vec<_>>()
            .join("─┼─"),
        _ => render_table_cells(&table.cells, &widths, &table.aligns),
    };
    let width = widths.iter().sum::<usize>() + 3 * widths.len().saturating_sub(1);
    if width > available {
        // Even one cell per column cannot fit (a table with dozens of
        // columns): keep the grid's left edge aligned and let the hover tip
        // carry what the cut removed.
        RenderedTable {
            text: clip_cells(&text, 0, available.min(u16::MAX as usize) as u16),
            width: available,
        }
    } else {
        RenderedTable { text, width }
    }
}

/// Column widths for `available` cells: the real widths when they fit, and a
/// water-fill shrink (every column capped at the same limit, then the leftover
/// handed to columns that can still grow) when they do not.
fn fit_columns(natural: &[usize], available: usize) -> Vec<usize> {
    let columns = natural.len();
    if columns == 0 {
        return Vec::new();
    }
    let separators = 3 * (columns - 1);
    let minimum = if 3 * columns + separators <= available {
        3
    } else {
        1
    };
    let fits = |limit: usize| {
        natural
            .iter()
            .map(|width| (*width).min(limit).max(minimum))
            .sum::<usize>()
            + separators
            <= available
    };
    let ceiling = natural.iter().copied().max().unwrap_or(1).max(minimum);
    let (mut low, mut high) = (minimum, ceiling);
    while low < high {
        let middle = (low + high).div_ceil(2);
        if fits(middle) {
            low = middle;
        } else {
            high = middle - 1;
        }
    }
    let mut widths: Vec<usize> = natural
        .iter()
        .map(|width| (*width).min(low).max(minimum))
        .collect();
    let mut leftover = available.saturating_sub(widths.iter().sum::<usize>() + separators);
    while leftover > 0 {
        let mut grew = false;
        for (index, width) in widths.iter_mut().enumerate() {
            if leftover == 0 {
                break;
            }
            if *width < natural[index].max(minimum) {
                *width += 1;
                leftover -= 1;
                grew = true;
            }
        }
        if !grew {
            break;
        }
    }
    widths
}

fn render_table_cells(
    cells: &[String],
    widths: &[usize],
    aligns: &[markdown::TableAlign],
) -> String {
    let mut text = String::new();
    for (column, width) in widths.iter().enumerate() {
        if column > 0 {
            text.push_str(" │ ");
        }
        let cell = markdown::clip_cell(cells.get(column).map(String::as_str).unwrap_or(""), *width);
        let pad = width.saturating_sub(cell.width());
        let (left, right) = match aligns
            .get(column)
            .copied()
            .unwrap_or(markdown::TableAlign::Left)
        {
            markdown::TableAlign::Left => (0, pad),
            markdown::TableAlign::Right => (pad, 0),
            markdown::TableAlign::Center => (pad / 2, pad - pad / 2),
        };
        text.push_str(&" ".repeat(left));
        text.push_str(&cell);
        text.push_str(&" ".repeat(right));
    }
    text
}

fn cells_width(cells: &[(char, Style)]) -> usize {
    cells
        .iter()
        .map(|(character, _)| character.width().unwrap_or(0))
        .sum()
}

/// Split cells into chunks of at most `width` display cells, each ending where
/// [`row_end`] says the row may end.
fn chunk_cells(cells: &[(char, Style)], width: usize) -> Vec<&[(char, Style)]> {
    let mut chunks = Vec::new();
    let mut start = 0;
    while start < cells.len() {
        let mut used = 0;
        let mut blank = None;
        let mut end = start;
        while end < cells.len() {
            let cell = cells[end].0.width().unwrap_or(0);
            if used + cell > width && used > 0 {
                break;
            }
            used += cell;
            end += 1;
            if cells[end - 1].0 == ' ' {
                blank = Some(end);
            }
        }
        let end = row_end(cells, start, end, blank);
        chunks.push(&cells[start..end]);
        start = end;
    }
    chunks
}

/// Where a row filled to the width ends.
///
/// Filling the row is the ordinary break: CJK text has no word boundaries, so a
/// break between any two of its characters is normal typesetting. Ending every
/// row at its last blank instead measured Chinese prose against Latin word
/// wrapping, which stopped rows a tenth of their width short and left the tail
/// of a sentence (`自证。`) alone on a row of its own.
///
/// Two things still pull the row back: an ASCII run — an identifier, a path, a
/// flag — must never be cut in two, and closing punctuation must not open the
/// next row. Both fall back to the row's last blank, and when there is no blank
/// the punctuation moves down with the character it belongs to.
fn row_end(cells: &[(char, Style)], start: usize, end: usize, blank: Option<usize>) -> usize {
    if end >= cells.len() {
        return end;
    }
    let blank = blank.filter(|index| *index > start && *index < end);
    let splits = joins_word(cells[end - 1].0) && joins_word(cells[end].0);
    if splits || !opens_row(cells[end].0) {
        if let Some(index) = blank {
            return index;
        }
    }
    if splits {
        return end;
    }
    let pull_back = !opens_row(cells[end].0)
        && end > start + 1
        && cells[end - 1].0 != ' '
        && !joins_word(cells[end - 1].0);
    match pull_back {
        true => end - 1,
        false => end,
    }
}

/// The ASCII runs a break must keep whole: a word, a path, a flag, a number.
fn joins_word(character: char) -> bool {
    character.is_ascii_alphanumeric()
        || matches!(
            character,
            '_' | '-' | '.' | '/' | '\\' | ':' | '@' | '+' | '=' | '~' | '%' | '#' | '&' | '?'
        )
}

/// Whether a row may open with this character. Closing punctuation never does:
/// Chinese typesetting keeps `。` and `）` with the character they belong to.
fn opens_row(character: char) -> bool {
    !matches!(
        character,
        '。' | '，'
            | '、'
            | '；'
            | '：'
            | '？'
            | '！'
            | '）'
            | '］'
            | '｝'
            | '」'
            | '』'
            | '】'
            | '》'
            | '〉'
            | '”'
            | '’'
            | '…'
            | '·'
            | '～'
    )
}

fn wrap_cells(cells: &[(char, Style)], width: usize, line: &Line<'static>) -> Vec<Line<'static>> {
    chunk_cells(cells, width)
        .into_iter()
        .map(|chunk| row_from(chunk, line))
        .collect()
}

/// One wrapped row, with adjacent cells of the same style joined back into a
/// span.
fn row_from<'a, I>(cells: I, line: &Line<'static>) -> Line<'static>
where
    I: IntoIterator<Item = &'a (char, Style)>,
{
    let mut spans: Vec<Span<'static>> = Vec::new();
    for (character, style) in cells {
        match spans.last_mut() {
            Some(span) if span.style == *style => span.content.to_mut().push(*character),
            _ => spans.push(Span::styled(character.to_string(), *style)),
        }
    }
    Line::from(spans).style(line.style)
}

impl TranscriptPane {
    /// The full row behind the table cell under the pointer, or `None` when
    /// the pointer is on another row or outside the table's columns.
    pub fn hover_table(&self, column: u16, row: u16) -> Option<&TableHoverRow> {
        self.table_hover
            .iter()
            .find(|tip| tip.row == row && (tip.span.0..=tip.span.1).contains(&column))
    }

    /// Remember the symbols this frame drew so a drag can be copied verbatim.
    fn snapshot(&mut self, frame: &mut Frame, inner: Rect) {
        let buffer = frame.buffer_mut();
        self.rendered = (inner.y..inner.bottom())
            .map(|y| {
                (inner.x..inner.right())
                    .map(|x| {
                        buffer
                            .cell(Position::new(x, y))
                            .map(|cell| cell.symbol().to_string())
                            .unwrap_or_default()
                    })
                    .collect()
            })
            .collect();
    }

    /// Reverse the selected cells in place. The transcript is wrapped by
    /// ratatui, so a selection is painted on the cells the operator covered
    /// instead of being re-derived from the logical lines.
    fn paint_selection(&mut self, frame: &mut Frame, inner: Rect) {
        let Some((a, b)) = self.selection else {
            return;
        };
        let (start, end) = if (a.y, a.x) > (b.y, b.x) {
            (b, a)
        } else {
            (a, b)
        };
        let buffer = frame.buffer_mut();
        for y in start.y.max(inner.y)..=end.y.min(inner.bottom().saturating_sub(1)) {
            let from = if y == start.y { start.x } else { inner.x };
            let to = if y == end.y {
                end.x
            } else {
                inner.right().saturating_sub(1)
            };
            for x in from.max(inner.x)..=to.min(inner.right().saturating_sub(1)) {
                if let Some(cell) = buffer.cell_mut(Position::new(x, y)) {
                    cell.set_style(Style::new().add_modifier(Modifier::REVERSED));
                }
            }
        }
    }

    /// Start a drag at a screen position when it lands inside the transcript.
    pub fn begin_selection(&mut self, position: Position) -> bool {
        if !self.area.contains(position) {
            return false;
        }
        self.selection = Some((position, position));
        true
    }

    /// Extend the drag. Positions outside the transcript clamp to its edges so
    /// a drag that leaves the pane still copies what was covered.
    pub fn update_selection(&mut self, position: Position) {
        let Some((anchor, _)) = self.selection else {
            return;
        };
        let clamped = Position::new(
            position
                .x
                .clamp(self.area.x, self.area.right().saturating_sub(1)),
            position
                .y
                .clamp(self.area.y, self.area.bottom().saturating_sub(1)),
        );
        self.selection = Some((anchor, clamped));
    }

    /// Finish the drag: return the selected text and clear the highlight.
    pub fn take_selection(&mut self) -> Option<String> {
        let (a, b) = self.selection.take()?;
        // A click that never moved is not a selection. Press and release on the
        // same cell used to copy one character and announce "Copied 1
        // characters", which reads as the app grabbing whatever the pointer
        // happened to cover. Selecting a single cell deliberately is not a
        // gesture anyone performs; the click should do nothing.
        if a == b {
            return None;
        }
        if self.rendered.is_empty() {
            return None;
        }
        let text = selection_text(&self.rendered, self.area, a, b);
        (!text.is_empty()).then_some(text)
    }

    /// Select the word run under a cell, the double-click gesture. The run is
    /// what [`joins_word`] keeps whole, so `crates/tui` and `--flag` come out
    /// in one piece. A cell that starts no word — whitespace, most
    /// punctuation, a wide glyph — selects nothing and returns false, so the
    /// caller can treat the press as the ordinary click it is.
    pub fn select_word_at(&mut self, position: Position) -> bool {
        if !self.area.contains(position) || self.rendered.is_empty() {
            return false;
        }
        let Some(row) = self.rendered.get((position.y - self.area.y) as usize) else {
            return false;
        };
        let column = (position.x - self.area.x) as usize;
        let is_word = |index: usize| {
            row.get(index)
                .and_then(|symbol| symbol.chars().next())
                .is_some_and(joins_word)
        };
        if !is_word(column) {
            return false;
        }
        let start = (0..column).rev().find(|index| !is_word(*index));
        let end = (column..row.len()).find(|index| !is_word(*index));
        let start = start.map_or(0, |index| index + 1);
        let end = end.map_or(row.len() - 1, |index| index - 1);
        self.selection = Some((
            Position::new(self.area.x + start as u16, position.y),
            Position::new(self.area.x + end as u16, position.y),
        ));
        true
    }

    /// The first painted cell that starts a word, so a test can aim a double
    /// click at real text instead of guessing a coordinate.
    #[cfg(test)]
    pub fn first_word_cell(&self) -> Option<Position> {
        self.rendered.iter().enumerate().find_map(|(y, row)| {
            row.iter().enumerate().find_map(|(x, symbol)| {
                symbol
                    .chars()
                    .next()
                    .filter(|character| joins_word(*character))
                    .map(|_| Position::new(self.area.x + x as u16, self.area.y + y as u16))
            })
        })
    }
}

/// Slice the snapshot by screen coordinates. Rows keep their cell symbols, so a
/// wide character contributes its symbol once and its continuation contributes
/// nothing.
fn selection_text(rendered: &[Vec<String>], inner: Rect, a: Position, b: Position) -> String {
    let (start, end) = if (a.y, a.x) > (b.y, b.x) {
        (b, a)
    } else {
        (a, b)
    };
    let mut lines: Vec<String> = Vec::new();
    for y in start.y.max(inner.y)..=end.y.min(inner.bottom().saturating_sub(1)) {
        let Some(row) = rendered.get((y - inner.y) as usize) else {
            continue;
        };
        let from = if y == start.y {
            start.x.saturating_sub(inner.x)
        } else {
            0
        };
        let to = if y == end.y {
            end.x.saturating_sub(inner.x)
        } else {
            row.len().saturating_sub(1) as u16
        };
        let mut text = String::new();
        // A wide glyph (CJK, emoji) takes one cell and leaves the next one as its
        // continuation. Copying that continuation appends a space after every
        // wide character, which is why a selected sentence used to come back
        // with 一 个 空 格 between every pair.
        let mut wide = false;
        for x in from..=to {
            if let Some(symbol) = row.get(x as usize) {
                if wide {
                    wide = false;
                    continue;
                }
                text.push_str(symbol);
                wide = UnicodeWidthStr::width(symbol.as_str()) > 1;
            }
        }
        lines.push(text.trim_end().to_string());
    }
    while lines.last().is_some_and(|line| line.is_empty()) {
        lines.pop();
    }
    lines.join("\n")
}

pub struct Home {
    /// A transient problem (an engine restart, a failed submit): painted under
    /// the header.
    notice: Option<String>,
    /// A configuration problem that outlives one load: painted the same way,
    /// in the warning colour.
    warning: Option<String>,
    /// The directory the TUI was started in, named on the landing header the
    /// way a terminal prompt names it. The App owns the real workspace; the
    /// header only paints it.
    workspace: PathBuf,
    /// When the operator last typed, pasted or clicked. The idle light rests
    /// after a stretch of no input, the way the product's logo does, so a
    /// header left open stops repainting instead of running forever.
    last_input: Instant,
    theme: Theme,
    /// Painted idle animation, like the landing banner's shimmer. Off leaves
    /// every surface static and the loop never wakes for a frame.
    animated: bool,
}

impl Home {
    pub fn new(theme: Theme) -> Self {
        Self {
            notice: None,
            warning: None,
            workspace: PathBuf::new(),
            last_input: Instant::now(),
            theme,
            animated: true,
        }
    }

    /// Any keystroke, paste or click restarts the idle light.
    pub fn wake(&mut self) {
        self.last_input = Instant::now();
    }

    /// Whether the banner still paints its sweep: on a colour terminal, and
    /// only while the screen has had input inside the product's rest window.
    pub fn shimmering(&self) -> bool {
        self.animated
            && matches!(self.theme.palette.primary, ratatui::style::Color::Rgb(..))
            && self.last_input.elapsed() < crate::banner::REST
    }

    pub fn set_animated(&mut self, animated: bool) {
        self.animated = animated;
    }

    /// Name the directory the landing header paints.
    pub fn set_workspace(&mut self, workspace: PathBuf) {
        self.workspace = workspace;
    }

    pub fn set_notice(&mut self, notice: Option<String>) {
        self.notice = notice;
    }

    pub fn notice(&self) -> Option<&str> {
        self.notice.as_deref()
    }

    pub fn set_warning(&mut self, warning: Option<String>) {
        self.warning = warning;
    }

    pub fn warning(&self) -> Option<&str> {
        self.warning.as_deref()
    }

    pub fn set_theme(&mut self, theme: Theme) {
        self.theme = theme;
    }

    /// The landing header as the transcript's first rows: the mark, the build,
    /// the model the next prompt would run on, the workspace, and any problem
    /// that outlives a load. The rows live in the transcript body, so the first
    /// answer appends below them and later rows scroll them up instead of
    /// replacing the welcome with a different screen.
    pub fn header_rows(&self, status: &StatusStrip) -> Vec<Row> {
        let palette = self.theme.palette;
        let banner = crate::banner::Banner::new();
        let shimmer = self.shimmering();
        let now = now_ms();
        let version = match option_env!("MIAO_TUI_VERSION") {
            Some(version) => version,
            None => env!("CARGO_PKG_VERSION"),
        };
        let indent = || Span::raw("  ");
        let line = |mut spans: Vec<Span<'static>>| {
            spans.insert(0, indent());
            Row::plain(Line::from(spans))
        };

        // One blank row above the mark, the mark, one blank row below it, then
        // the stack a terminal prompt shows.
        let mut rows = vec![Row::plain(Line::default())];
        for row in 0..banner.height() {
            let mut spans = vec![indent()];
            spans.extend(banner.line(row, now, shimmer, &self.theme).spans);
            rows.push(Row::plain(Line::from(spans)));
        }
        rows.push(Row::plain(Line::default()));
        rows.push(line(vec![Span::styled(
            format!("miao v{version}"),
            Style::new().fg(palette.text),
        )]));
        if let Some(model) = &status.model {
            let mut spans = vec![Span::styled(model.clone(), Style::new().fg(palette.text))];
            if let Some(provider) = &status.provider {
                spans.push(Span::styled(
                    format!(" · {provider}"),
                    Style::new().fg(palette.text_muted),
                ));
            }
            rows.push(line(spans));
        }
        if !self.workspace.as_os_str().is_empty() {
            rows.push(line(vec![Span::styled(
                self.workspace.display().to_string(),
                Style::new().fg(palette.text_muted),
            )]));
        }
        for (notice, ink) in self
            .warning
            .iter()
            .map(|warning| (warning, palette.warning))
            .chain(self.notice.iter().map(|notice| (notice, palette.error)))
        {
            rows.push(line(vec![Span::styled(
                notice.clone(),
                Style::new().fg(ink),
            )]));
        }
        rows
    }
}

/// The bottom-row key hint. `Tab` reaches whichever side does not hold the
/// keyboard, so the line names that place instead of promising one direction:
/// the prompt owns the landing screen, and a fixed `tab prompt` would point at
/// the keyboard it already has.
///
/// While the prompt holds the keyboard every other chord on this line reaches
/// the composer as text — `/`, `p`, `n`, `1-9` and `?` all type themselves — so
/// Trim a which-key menu at a chord boundary.
///
/// `fit` cuts a line at a cell, which turns `n session new` into `n session n…`
/// and tells the operator nothing. A menu is a list, so the tail is dropped by
/// the chord and the row says how many are left — the rest are one `/help` away.
fn fit_chords(menu: &str, width: usize) -> String {
    if UnicodeWidthStr::width(menu) <= width {
        return menu.to_string();
    }
    let mut parts = menu.split(" · ");
    let Some(leader) = parts.next() else {
        return fit(menu, width);
    };
    let chords = parts.collect::<Vec<_>>();
    for take in (0..=chords.len()).rev() {
        let head = match take {
            0 => leader.to_string(),
            _ => format!("{leader} · {}", chords[..take].join(" · ")),
        };
        let hidden = chords.len() - take;
        let line = match hidden {
            0 => head,
            _ => format!("{head} · … +{hidden}"),
        };
        if UnicodeWidthStr::width(line.as_str()) <= width {
            return line;
        }
    }
    fit(leader, width)
}

pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0)
}

/// How long a painted relative timestamp stays true. A label with minute
/// resolution only changes on the next minute, one reading in hours only on the
/// next hour, and so on; sleeping exactly that long is what keeps an idle TUI
/// from repainting 60 times an hour to redraw text that cannot have changed.
pub fn next_relative_change(updated_at_ms: u64, now: u64) -> std::time::Duration {
    let delta_ms = now.saturating_sub(updated_at_ms);
    let minutes = delta_ms / 60_000;
    let until_ms = match minutes {
        // "just now" becomes "1m ago" when the age reaches a minute.
        0 => 60_000,
        1..=59 => (minutes + 1) * 60_000,
        _ => {
            let hours = minutes / 60;
            match hours {
                // "Nh ago" changes when the hour rolls over.
                1..=23 => (hours + 1) * 3_600_000,
                _ => (hours / 24 + 1) * 86_400_000,
            }
        }
    };
    std::time::Duration::from_millis(until_ms.saturating_sub(delta_ms))
}

/// The braille frames the TS TUI animates, one step every 160ms.
const SPINNER_FRAMES: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

/// Milliseconds spelled the way the TS Locale spells them: `3.2s`, `1m 20s`.
pub(crate) fn duration_ms(input: u64) -> String {
    if input < 1_000 {
        format!("{input}ms")
    } else if input < 60_000 {
        format!("{:.1}s", input as f64 / 1_000.0)
    } else if input < 3_600_000 {
        format!("{}m {}s", input / 60_000, (input % 60_000) / 1_000)
    } else if input < 86_400_000 {
        format!("{}h {}m", input / 3_600_000, (input % 3_600_000) / 60_000)
    } else {
        format!(
            "{}d {}h",
            input / 86_400_000,
            (input % 86_400_000) / 3_600_000
        )
    }
}

/// The `**Title**\n\nbody` opener some providers put on reasoning summaries,
/// which the TS header lifts out so the title can stand alone on the line.
fn reasoning_title(text: &str) -> Option<String> {
    let rest = text.trim().strip_prefix("**")?;
    let end = rest.find("**")?;
    let title = &rest[..end];
    if title.is_empty() || title.contains('*') || title.contains('\n') {
        return None;
    }
    let after = &rest[end + 2..];
    if !(after.is_empty() || after.starts_with("\n\n") || after.starts_with("\r\n\r\n")) {
        return None;
    }
    Some(title.trim().to_string())
}

/// The one line of reasoning the header names: the provider's title, or the
/// first line that says anything.
fn reasoning_summary(text: &str) -> String {
    match reasoning_title(text) {
        Some(title) => title,
        None => text
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty())
            .unwrap_or_default()
            .to_string(),
    }
}

/// The settled thinking header: `Thought for 3.2s · summary`, falling back to
/// `Thought · summary` and then bare `Thought` as the facts it needs drop out.
fn thought_header(reasoning: &Reasoning, theme: &Theme) -> Line<'static> {
    let palette = theme.palette;
    let duration = match (reasoning.created_ms, reasoning.completed_ms) {
        (Some(created), Some(completed)) if completed > created => {
            format!("Thought for {} · ", duration_ms(completed - created))
        }
        _ => "Thought · ".to_string(),
    };
    let summary = reasoning_summary(&reasoning.text);
    let label = if summary.is_empty() {
        duration.trim_end_matches(" · ").to_string()
    } else {
        format!("{duration}{}", fit(&summary, COMPACT_CELLS))
    };
    Line::from(Span::styled(
        format!("  {label}"),
        Style::new().fg(palette.text_muted),
    ))
}

/// Assistant prose as the TS TextPart paints it: a muted bullet on the first
/// row and the markdown block indented under that bullet's two cells. The two
/// prefix cells hang on every wrapped row, so the text wraps inside the same
/// width the TS markdown container gets.
fn prose_lines(text: &str, theme: &Theme) -> Vec<Row> {
    let palette = theme.palette;
    let bullet = Style::new().fg(palette.text_muted);
    markdown::lines_meta(text, theme)
        .into_iter()
        .enumerate()
        .map(|(index, markdown_line)| {
            let prefix = Span::styled(if index == 0 { "● " } else { "  " }, bullet);
            if let Some(table) = markdown_line.table {
                return Row::table_hung(
                    Line::from(vec![prefix]).style(markdown_line.line.style),
                    table,
                    2,
                );
            }
            let line = markdown_line.line;
            let mut spans = Vec::with_capacity(line.spans.len() + 1);
            spans.push(prefix);
            spans.extend(line.spans);
            let line = Line::from(spans).style(line.style);
            // A fenced code block is drawn as `  ╭ … │ … ╰`. Its body rows are
            // the only markdown rows whose own content opens with a drawn
            // gutter, and a wrapped row that blanked that gutter looked like
            // the box edge vanished mid-block — the "output piled into one
            // column" an operator reports on a long line inside a code block.
            //
            // The span carries the indent with the glyph (`"  │ "`), so the
            // test trims before looking, and the hang is the bullet column
            // plus the whole markdown prefix.
            let gutter = line
                .spans
                .get(1)
                .map(|span| span.content.trim_start())
                .filter(|content| {
                    content.starts_with('╭') || content.starts_with('│') || content.starts_with('╰')
                });
            match gutter {
                Some(_) => {
                    let hang = 2 + line.spans[1].content.width() as u16;
                    Row::hung_with_edge(line, hang, hang)
                }
                None => Row::hung(line, 2),
            }
        })
        .collect()
}

/// The streamed answer, rendered like the assistant entry it will become: the
/// provisional block gains its header when the committed message arrives.
/// The answer being streamed, painted in the order the engine produced it.
///
/// A provider turn interleaves prose and tool calls. Rendering them as two
/// groups (all prose, then all calls) is neither the order the work happened in
/// nor the order the committed message will show, so the transcript rearranged
/// itself the moment the turn committed. Claude Code and codex both paint the
/// turn in arrival order; this does the same.
fn draft_lines(parts: &[DraftPart], theme: &Theme, lang: Lang, now_ms: u64) -> Vec<Row> {
    let palette = theme.palette;
    let mut rows = Vec::new();
    let mut opened = false;
    for part in parts {
        match part {
            DraftPart::Reasoning(text) => {
                // One muted header line names where the thought is heading; the
                // run of text itself would tile the screen with everything the
                // model produced before it answered.
                if text.is_empty() {
                    continue;
                }
                let frame = SPINNER_FRAMES[(now_ms / 160) as usize % SPINNER_FRAMES.len()];
                let summary = fit(&reasoning_summary(text), COMPACT_CELLS);
                let label = if summary.is_empty() {
                    lang.t("composer.thinking").to_string()
                } else {
                    lang.tf("composer.thinking_summary", &[&summary])
                };
                rows.push(Row::clipped(Line::from(Span::styled(
                    format!("{frame} {label}"),
                    Style::new().fg(palette.text_muted),
                ))));
                opened = true;
            }
            DraftPart::Text(text) => {
                if text.is_empty() {
                    continue;
                }
                if opened {
                    rows.push(Row::plain(Line::default()));
                }
                rows.extend(prose_lines(text, theme));
                opened = true;
            }
            DraftPart::Call { name, arguments } => {
                if opened {
                    rows.push(Row::plain(Line::default()));
                }
                let part = crate::session::ToolPart {
                    id: String::new(),
                    name: name.clone(),
                    input: serde_json::from_str(arguments).unwrap_or(serde_json::Value::Null),
                    output: Some(String::new()),
                    failed: false,
                    unreturned: false,
                };
                for line in crate::tool::lines(&part, None, theme, false, None) {
                    rows.push(Row::hung(line, 2));
                }
                opened = true;
            }
        }
    }
    rows
}

fn transcript_lines(
    transcript: &Transcript,
    theme: &Theme,
    expanded: bool,
    toggle: Option<&str>,
) -> Projected {
    let palette = theme.palette;
    let mut rows = Vec::new();
    let mut anchors: Vec<(usize, String)> = Vec::new();
    // The TS scrollbox opens with one blank row above the oldest message.
    rows.push(Row::plain(Line::default()));
    // The pair the previous step closed with. The footer names the agent and
    // the model only when this step's pair differs from it, so a session that
    // never switches does not print the same label under every turn.
    let mut previous_identity: Option<(Option<String>, Option<String>)> = None;
    for entry in &transcript.entries {
        match entry {
            Entry::User { text, .. } => {
                // The operator's own words: an accent `❯` and the text on a
                // band of the theme's panel tone, so a prompt is recognisable
                // at a glance in a long transcript. The band is still one row
                // per line of input — no rules above and below, no padding
                // rows — because framing the prompt as a box made a short
                // question take five rows of screen. The renderer pads a row
                // whose `bg` is set out to the pane edge, so the band stays
                // continuous across wrapped rows and reaches the column. A
                // monochrome terminal has no panel tone to paint, and the
                // padding that would follow is invisible but real: it would
                // land in a copied selection, so it adds no band at all.
                let band = match palette.surface {
                    Color::Reset => Style::new(),
                    surface => Style::new().bg(surface),
                };
                anchors.push((
                    rows.len(),
                    text.lines().next().unwrap_or_default().to_string(),
                ));
                for line in text.lines() {
                    rows.push(Row::hung(
                        Line::from(vec![
                            Span::styled("❯ ", Style::new().fg(palette.primary)),
                            Span::styled(line.to_string(), Style::new().fg(palette.text)),
                        ])
                        .style(band),
                        2,
                    ));
                }
                rows.push(Row::plain(Line::default()));
            }
            Entry::Context { source, text } => {
                // Injected context is a history fact, not something the operator
                // said. Painting it behind `❯` claimed it as input and put words
                // in their mouth; a quiet labelled block keeps the facts
                // readable without changing who said what.
                rows.push(Row::plain(Line::default()));
                rows.push(Row::plain(Line::from(vec![
                    Span::styled("⋯ ", Style::new().fg(palette.border)),
                    Span::styled(
                        format!("context · {source}"),
                        Style::new().fg(palette.text_muted),
                    ),
                ])));
                for line in text.lines() {
                    rows.push(Row::plain(Line::from(Span::styled(
                        format!("  {line}"),
                        Style::new().fg(palette.text_muted),
                    ))));
                }
            }
            Entry::Compacted { summary_chars } => {
                // The turns above are still the conversation the operator read;
                // what changed is which of them the provider now sees. The rule
                // is painted in the warning color and says so in plain words:
                // the old muted gray read as decoration, and operators
                // reported never noticing automatic compaction had run.
                rows.push(Row::plain(Line::default()));
                rows.push(Row::plain(Line::from(vec![
                    Span::styled("── ", Style::new().fg(palette.warning)),
                    Span::styled(
                        format!(
                            "context compacted · earlier turns summarized ({summary_chars} chars)"
                        ),
                        Style::new()
                            .fg(palette.warning)
                            .add_modifier(ratatui::style::Modifier::BOLD),
                    ),
                    Span::styled(" ──", Style::new().fg(palette.warning)),
                ])));
                rows.push(Row::plain(Line::default()));
            }
            Entry::Assistant {
                agent,
                model,
                parts,
            } => {
                for part in parts {
                    match part {
                        Part::Text(text) => {
                            // TS TextPart: one blank row above the bullet and
                            // its markdown block.
                            rows.push(Row::plain(Line::default()));
                            rows.extend(prose_lines(text, theme));
                        }
                        Part::Reasoning(reasoning) => {
                            // The TS default ("hide") keeps thinking out of the
                            // transcript once the step produced prose of its
                            // own; it keeps one duration header only when the
                            // step has no text, so a model that narrates
                            // between tool calls does not look like it never
                            // reasoned.
                            let has_prose = parts.iter().any(
                                |part| matches!(part, Part::Text(text) if !text.trim().is_empty()),
                            );
                            if !has_prose {
                                rows.push(Row::plain(Line::default()));
                                rows.push(Row::clipped(thought_header(reasoning, theme)));
                            }
                        }
                        Part::Tool(call) => {
                            let tool_rows = tool::lines(
                                call,
                                transcript.displays.get(&call.id).map(Vec::as_slice),
                                theme,
                                expanded,
                                toggle,
                            );
                            // Each call is its own block, not a line of prose:
                            // butting two calls together read as one crammed
                            // block. One blank row keeps the calls distinct.
                            rows.push(Row::plain(Line::default()));
                            // A tool row carries its own indentation: the
                            // header's glyph and the result's `  │ ` gutter.
                            // Folding such a row as plain text broke
                            // `  │ line` across two rows with no
                            // indent, which is what made a narrow pane look
                            // like the text wrapped early. Hang each row under
                            // the cells it opens with.
                            rows.extend(tool_rows.into_iter().map(|line| {
                                let (hang, keep) = tool_row_shape(&line);
                                Row::hung_with_edge(line, hang, keep)
                            }));
                        }
                    }
                }
                // The step footer the TS message ends with: the check marks the
                // settled step, and its blank row is the seam between
                // consecutive assistant messages. The agent and the model are
                // named only when they differ from the step before, because a
                // session that never switches printed the same label under
                // every turn while the status line already showed both.
                rows.push(Row::plain(Line::default()));
                let identity = (agent.clone(), model.clone());
                let mut spans = vec![
                    Span::styled("  ", Style::new()),
                    Span::styled("✓", Style::new().fg(palette.success)),
                ];
                if previous_identity.as_ref() != Some(&identity) {
                    let name = match (agent.as_deref(), model.as_deref()) {
                        (Some(agent), Some(model)) => format!("{} · {model}", titlecase(agent)),
                        (Some(agent), None) => titlecase(agent),
                        (None, Some(model)) => model.to_string(),
                        (None, None) => "assistant".to_string(),
                    };
                    spans.push(Span::styled(
                        format!(" {name}"),
                        Style::new().fg(palette.text_muted),
                    ));
                }
                rows.push(Row::hung(Line::from(spans), 2));
                previous_identity = Some(identity);
            }
            Entry::Error { message } => {
                rows.push(Row::plain(Line::default()));
                for (index, line) in message.lines().enumerate() {
                    rows.push(Row::plain(Line::from(vec![
                        Span::styled(
                            if index == 0 { "✗ " } else { "  " },
                            Style::new().fg(palette.error),
                        ),
                        Span::styled(line.to_string(), Style::new().fg(palette.error)),
                    ])));
                }
            }
            Entry::Interrupted { by } => {
                rows.push(Row::plain(Line::default()));
                rows.push(Row::plain(Line::from(vec![
                    Span::styled("⏹ ", Style::new().fg(palette.warning)),
                    Span::styled("Interrupted", Style::new().fg(palette.warning)),
                    Span::styled(
                        format!(" · {}", interrupt_reason(by.as_deref())),
                        Style::new().fg(palette.text_muted),
                    ),
                ])));
            }
        }
    }
    if rows.len() <= 1 {
        rows.push(Row::plain(Line::from(Span::styled(
            "this Session has no messages yet",
            Style::new().fg(palette.text_muted),
        ))));
    }
    Projected { rows, anchors }
}

/// The sentence an interruption row adds after its marker.
///
/// Keyed by the origin the engine wrote with the cancel request. An origin this
/// build does not know is shown as the engine wrote it rather than hidden
/// behind a generic word: the whole point of the row is that the operator can
/// tell why the turn stopped.
fn interrupt_reason(by: Option<&str>) -> String {
    let why = match by {
        Some("operator") => "stopped by the operator (Esc)".to_string(),
        Some("take_back") => "stopped while taking back a queued message".to_string(),
        Some("shutdown") => "stopped because miao was shutting down".to_string(),
        Some("session_closed") => "stopped because the Session was closed".to_string(),
        Some("lease_lost") => "stopped because another window took over this Session".to_string(),
        Some("lease_unavailable") => {
            "stopped because the Session lease could not be renewed".to_string()
        }
        Some(other) => format!("stopped ({other})"),
        None => "stopped before it finished".to_string(),
    };
    format!("{why}. Nothing is running now; send a message to continue.")
}

/// Capitalize each word like the TS `Locale.titlecase` the footer and live
/// labels render through.
fn titlecase(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut boundary = true;
    for character in text.chars() {
        if boundary && character.is_alphanumeric() {
            out.extend(character.to_uppercase());
        } else {
            out.push(character);
        }
        boundary = !character.is_alphanumeric();
    }
    out
}

/// The transcript's painted rows plus where each operator prompt starts in
/// that row flow, so a scrolled-back viewport can name the question its top
/// row belongs to.
pub(crate) struct Projected {
    rows: Vec<Row>,
    /// `(first row of the prompt, its first line of text)`, in flow order.
    anchors: Vec<(usize, String)>,
}

/// Cap a single line of prose to `COMPACT_CELLS` display cells. Counting
/// characters let a CJK line twice the width through, and the widget then
/// clipped it mid-word.
fn compact(text: &str) -> String {
    let single = text.split_whitespace().collect::<Vec<_>>().join(" ");
    fit(&single, COMPACT_CELLS)
}

/// How much of a compacted line survives: enough for a sentence, short of a
/// paragraph.
const COMPACT_CELLS: usize = 80;

/// What the screen is doing, what it runs on, and what it has cost so far.
/// The row is always painted: the landing screen names `Ready` before a
/// Session exists, and a Session names its phase.
#[derive(Default)]
pub struct StatusStrip {
    /// The row's leading fact: what the screen is doing right now. It is
    /// always set — `Ready` on the landing screen before a Session exists,
    /// the run's phase once one is open — so the strip never paints as a
    /// bare build marker.
    pub state: Option<String>,
    pub model: Option<String>,
    /// The tail serving the model: the provider, its account when it is not
    /// the default, the wire protocol and the variant. It paints after the
    /// model and travels as its own fact, so the merged host footer keeps both
    /// halves addressable instead of one run-on label.
    pub provider: Option<String>,
    pub usage: Option<String>,
    /// What the run waits on and what the next key does, right-aligned: an
    /// approval that blocks the turn, a queued prompt, the interrupt key.
    pub hints: Vec<StatusHint>,
}

/// One right-aligned status hint. `warning` marks something the operator must
/// act on, `success` something that went right; both keep a glyph so they read
/// on a monochrome terminal.
pub struct StatusHint {
    pub text: String,
    pub warning: bool,
    pub success: bool,
    /// The fact a press on this hint acts on, when one exists: the
    /// auto-approve hint flips the policy it names.
    pub segment: Option<FooterSegment>,
}

/// The status strip's clickable facts: which span flips a policy or opens
/// the model picker when clicked.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FooterSegment {
    /// The auto-approve hint: clicking flips the policy.
    ApprovalMode,
    /// The model label: clicking opens the model picker.
    Model,
    /// The provider · protocol tail: clicking opens the same picker.
    Provider,
    /// The active tasks count hint: clicking opens the jobs dialog.
    Tasks,
}

/// One clickable range on the strip's row, in absolute terminal cells.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct FooterHit {
    pub row: u16,
    pub start: u16,
    pub end: u16,
    pub segment: FooterSegment,
}

impl FooterHit {
    fn covers(&self, row: u16, column: u16) -> bool {
        self.row == row && self.start <= column && column < self.end
    }
}

impl FooterSegment {
    /// The stable name the embedded host addresses this fact by.
    pub fn id(self) -> &'static str {
        match self {
            FooterSegment::ApprovalMode => "approval",
            FooterSegment::Model => "model",
            FooterSegment::Provider => "provider",
            FooterSegment::Tasks => "tasks",
        }
    }
}

/// One strip fact the embedded host merges into its own footer: the label it
/// shows, and the absolute cells a synthesized press lands on.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct FooterWireSeg {
    pub id: &'static str,
    pub text: String,
    pub row: u16,
    pub start: u16,
    pub end: u16,
    /// The chord a press on this fact answers to, in the keymap's own
    /// spelling (`ctrl+x m`): the host sends it as keystrokes, so the press
    /// works no matter which surface the facts render on.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chord: Option<String>,
    /// How the fact is painted, in the host's palette: the strip's own tone
    /// (`accent` for the model, `muted` for the provider, `warning` for a
    /// blocking approval). A host that predates the field ignores it and
    /// falls back to its own text colour, so the wire stays compatible.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tone: Option<&'static str>,
}

/// What a hint reads like painted: a warning keeps its glyph, so the host's
/// label matches the strip's own span.
fn hint_label(hint: &StatusHint) -> String {
    match hint.warning {
        true => format!("! {}", hint.text),
        false => hint.text.clone(),
    }
}

/// The wire the embedded host renders, read straight from the strip in the
/// order the row reads: the state, the approval hint, then the model, then the
/// provider tail that serves it. Labels only: the host's row is its own
/// surface and a press there arrives as the operator's own chord, so the
/// geometry stays zero and an older host that still synthesizes by cell
/// refuses the press instead of landing it on the transcript.
fn wire_from_status(status: &StatusStrip) -> Option<Vec<FooterWireSeg>> {
    let mut segs: Vec<FooterWireSeg> = Vec::new();
    if let Some(state) = &status.state {
        segs.push(FooterWireSeg {
            id: "state",
            text: state.clone(),
            row: 0,
            start: 0,
            end: 0,
            chord: None,
            // The host paints an unstyled fact in its own text colour: the
            // state is not a policy or a connection, so it owns no tone.
            tone: None,
        });
    }
    segs.extend(status.hints.iter().filter_map(|hint| {
        let segment = hint.segment?;
        if !matches!(segment, FooterSegment::ApprovalMode | FooterSegment::Tasks) {
            return None;
        }
        Some(FooterWireSeg {
            id: segment.id(),
            text: hint_label(hint),
            row: 0,
            start: 0,
            end: 0,
            chord: None,
            // The strip paints a blocking approval in the warning tone and
            // a settled policy muted; the merged row keeps that distinction.
            tone: Some(match hint.warning {
                true => "warning",
                false => "muted",
            }),
        })
    }));
    if let Some(model) = &status.model {
        segs.push(FooterWireSeg {
            id: FooterSegment::Model.id(),
            text: model.clone(),
            row: 0,
            start: 0,
            end: 0,
            chord: None,
            // The model the window runs on is the strip's accent fact.
            tone: Some("accent"),
        });
    }
    if let Some(provider) = &status.provider {
        segs.push(FooterWireSeg {
            id: FooterSegment::Provider.id(),
            text: provider.clone(),
            row: 0,
            start: 0,
            end: 0,
            chord: None,
            // The provider is a fact about the connection that serves the
            // model, so it reads in the positive tone instead of sharing the
            // host's default text colour with every neutral label.
            tone: Some("success"),
        });
    }
    (!segs.is_empty()).then_some(segs)
}

/// The exceptions a status line names, in the order the operator scans
/// them. Each span carries the segment a press on it acts on, when one
/// exists: the auto-approve hint flips the policy it names.
fn hint_spans(status: &StatusStrip, theme: &Theme) -> Vec<(Span<'static>, Option<FooterSegment>)> {
    let palette = theme.palette;
    let muted = Style::new().fg(palette.text_muted);
    let mut spans: Vec<(Span<'static>, Option<FooterSegment>)> = Vec::new();
    for hint in &status.hints {
        if !spans.is_empty() {
            spans.push((Span::styled(" · ", muted), None));
        }
        spans.push((
            Span::styled(
                match hint.warning {
                    // A warning keeps its glyph, so it still reads on a monochrome
                    // terminal; facts about the run carry the tone alone.
                    true => format!("! {}", hint.text),
                    false => hint.text.clone(),
                },
                match hint.warning {
                    true => Style::new().fg(palette.warning),
                    false => muted,
                },
            ),
            hint.segment,
        ));
    }
    spans
}

/// What the composer's own facts row carries: what the screen is doing now,
/// the exceptions the title cannot — an update waiting, a transcript scrolled
/// away, a policy in effect — then the model answering. The usage already
/// rides the sidebar.
fn composer_status_spans(
    status: &StatusStrip,
    theme: &Theme,
) -> Vec<(Span<'static>, Option<FooterSegment>)> {
    let mut pairs: Vec<(Span<'static>, Option<FooterSegment>)> = Vec::new();
    if let Some(state) = &status.state {
        pairs.push((
            Span::styled(state.clone(), Style::new().fg(theme.palette.text)),
            None,
        ));
    }
    for (span, segment) in hint_spans(status, theme) {
        if !pairs.is_empty() {
            pairs.push((
                Span::styled(" · ", Style::new().fg(theme.palette.text_muted)),
                None,
            ));
        }
        pairs.push((span, segment));
    }
    if let Some(model) = &status.model {
        if !pairs.is_empty() {
            pairs.push((
                Span::styled(" · ", Style::new().fg(theme.palette.text_muted)),
                None,
            ));
        }
        pairs.push((
            Span::styled(
                model.clone(),
                Style::new()
                    .fg(theme.palette.accent)
                    .add_modifier(Modifier::BOLD),
            ),
            Some(FooterSegment::Model),
        ));
    }
    if let Some(provider) = &status.provider {
        if !pairs.is_empty() {
            pairs.push((
                Span::styled(" · ", Style::new().fg(theme.palette.text_muted)),
                None,
            ));
        }
        pairs.push((
            Span::styled(provider.clone(), Style::new().fg(theme.palette.text_muted)),
            Some(FooterSegment::Provider),
        ));
    }
    pairs
}

/// The facts row under the composer box: the model and any exception the run
/// raised at its left, the running build at its right, so an operator verifying
/// an upgrade still reads the version without leaving the TUI for
/// `miao --version`. The row is its own line: painted on the border it crowded
/// the state and the model into the box's frame.
fn render_composer_status(
    frame: &mut Frame,
    area: Rect,
    status: &StatusStrip,
    leader: Option<&str>,
    hits: &mut Vec<FooterHit>,
    theme: &Theme,
) {
    let palette = theme.palette;
    let version = format!(" miao {} ", crate::VERSION);
    let version_width = UnicodeWidthStr::width(version.as_str()) as u16;
    let facts_width = area.width.saturating_sub(version_width + 1);
    // The row sits on the page, not on the box's border: paint its whole
    // width, or a cell the text does not reach falls back to the terminal's
    // own background and reads as a hole in the layout.
    frame.render_widget(
        Block::new().style(Style::new().bg(palette.background)),
        area,
    );
    // A leader that is still waiting takes the row over with its chords, the
    // way it took the strip over: discoverable exactly where the facts it
    // replaces usually sit.
    let painted = match leader {
        Some(menu) => Some(Line::from(Span::styled(
            format!(
                "  {} ",
                fit_chords(menu, facts_width.saturating_sub(3) as usize)
            ),
            Style::new().fg(palette.primary),
        ))),
        None => {
            let mut pairs = composer_status_spans(status, theme);
            match pairs.is_empty() {
                true => None,
                false => {
                    // The TS status line starts two cells in from the edge; the
                    // row keeps that offset now that it is a line of its own.
                    // Each tagged span also records the absolute cells a press
                    // on it covers, so the strip's facts are clickable.
                    pairs.insert(0, (Span::raw("  "), None));
                    let mut col = 0u16;
                    let mut spans = Vec::new();
                    for (span, segment) in &pairs {
                        let width = UnicodeWidthStr::width(span.content.as_ref()) as u16;
                        if let Some(segment) = segment {
                            hits.push(FooterHit {
                                row: area.y,
                                start: area.x + 2 + col,
                                end: area.x + 2 + col + width,
                                segment: *segment,
                            });
                        }
                        spans.push(span.clone());
                        col += width;
                    }
                    Some(Line::from(spans))
                }
            }
        }
    };
    if let Some(left) = painted {
        frame.render_widget(
            Paragraph::new(left),
            Rect {
                width: facts_width,
                height: 1,
                ..area
            },
        );
    }
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(
            version,
            Style::new().fg(palette.accent),
        )))
        .alignment(Alignment::Right),
        area,
    );
}

const COMPOSER_COMPLETION_ROWS: usize = 6;
/// Display cells the `!` shell marker occupies left of the input.
const SHELL_GUTTER: u16 = 2;

/// The examples an empty composer offers, the TS prompt's own list. One is
/// picked per mount and re-rolled when a Session opens, like the TS prompt.
const PLACEHOLDERS: [&str; 3] = [
    "Fix a TODO in the codebase",
    "What is the tech stack of this project?",
    "Fix broken tests",
];
const SHELL_PLACEHOLDERS: [&str; 3] = ["ls -la", "git status", "pwd"];
/// The same examples in Chinese, picked while the chrome language is zh.
const PLACEHOLDERS_ZH: [&str; 3] = ["修一个 TODO", "这个项目的技术栈是什么？", "修好坏掉的测试"];

/// The tallest the input grows before it scrolls, the TypeScript prompt's
/// default `max_height` of `max(6, height / 3)`: on a tall window a long draft
/// stays readable instead of being squeezed into a fixed eight rows.
fn composer_input_cap(height: u16) -> usize {
    (height as usize / 3).max(6)
}

/// The composer's height in rows, widened to the draft: a prompt that wraps or
/// has several lines is shown whole up to [`composer_input_cap`], so an
/// operator can read what they are about to send instead of only the line the
/// cursor happens to sit on.
pub fn composer_height(composer: &Composer, width: u16, height: u16) -> u16 {
    // The box spends two columns on borders and one blank column on each side
    // of the text, so the draft wraps four cells narrower than the box.
    let usable = width.saturating_sub(4).max(1) as usize;
    let input = composer
        .editor
        .display_rows(usable)
        .clamp(1, composer_input_cap(height));
    let completion = composer
        .completion
        .items
        .len()
        .min(COMPOSER_COMPLETION_ROWS);
    (2 + input + completion) as u16
}

/// Waiting prompts the queue band shows before it collapses the older ones
/// into a count. Claude Code and Codex print each queued message above the
/// input; the operator needs the newest ones, and a queue deeper than this is
/// read from its count.
const QUEUED_ROWS: usize = 3;

/// Rows the queue band above the input needs: the count chip, one row per
/// waiting prompt, and one more when older prompts do not fit. An empty queue
/// reserves nothing, so the band never paints an unpainted row.
fn queued_rows(prompts: &[String]) -> usize {
    if prompts.is_empty() {
        return 0;
    }
    1 + prompts.len().min(QUEUED_ROWS) + usize::from(prompts.len() > QUEUED_ROWS)
}

/// The queue depth as a chip: `Queued (2)`.
fn queued_chip(depth: usize) -> String {
    format!(" Queued ({depth}) ")
}

/// What the operator sent that the engine still holds un-promoted, drawn
/// straight above the input: the title says how deep the queue is, these rows
/// say what is in it, so a submitted prompt does not look lost.
fn render_queued(frame: &mut Frame, area: Rect, prompts: &[String], theme: &Theme) {
    if area.height == 0 || prompts.is_empty() {
        return;
    }
    let palette = theme.palette;
    let hidden = prompts.len().saturating_sub(QUEUED_ROWS);
    // The count rides a filled chip so a queue is visible at a glance instead of
    // reading as one more muted line: a bright ground with the page colour on
    // top is the same treatment a waiting badge gets elsewhere in the product.
    let mut lines = vec![Line::from(Span::styled(
        queued_chip(prompts.len()),
        Style::new().fg(palette.background).bg(palette.warning),
    ))];
    if hidden > 0 {
        lines.push(Line::from(Span::styled(
            match hidden {
                1 => "1 older prompt still queued".to_string(),
                hidden => format!("{hidden} older prompts still queued"),
            },
            Style::new().fg(palette.text_muted),
        )));
    }
    let room = (area.width as usize).saturating_sub(4);
    lines.extend(prompts.iter().skip(hidden).map(|prompt| {
        Line::from(vec![
            Span::styled("❯ ", Style::new().fg(palette.primary)),
            Span::styled(fit(prompt, room), Style::new().fg(palette.text)),
        ])
    }));
    frame.render_widget(
        Paragraph::new(lines)
            .style(Style::new().bg(palette.background))
            .block(Block::new().padding(ratatui::widgets::Padding::left(2))),
        area,
    );
}

/// Maximum rows the active tasks tray renders above the composer before
/// folding the rest into a `+N more tasks` overflow line.
const ACTIVE_TASKS_MAX_ROWS: usize = 4;

/// One live entry in the active tasks tray above the composer: a running
/// background job, a pending timer/cron, or a running subagent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActiveTaskRow {
    /// Local wall-clock timestamp (`HH:MM:SS`), when known.
    pub timestamp: Option<String>,
    /// Concise task label (command, timer description, or subagent title).
    pub label: String,
    /// Live state + timing tail (e.g. `running · 2m 15s`, `scheduled · in 42s`).
    pub status: String,
    /// Render the indicator dot and status in warning tone (e.g. stalled).
    pub warning: bool,
}

/// Format an epoch millisecond timestamp as local `HH:MM:SS`.
pub fn clock_hms(ms: u64) -> Option<String> {
    let dt = chrono::DateTime::<chrono::Utc>::from_timestamp_millis(ms as i64)?;
    Some(
        dt.with_timezone(&chrono::Local)
            .format("%H:%M:%S")
            .to_string(),
    )
}

/// Rows the active tasks tray above the composer needs. An empty tray reserves
/// nothing, so an idle screen stays identical to before.
pub fn active_tasks_rows(tasks: &[ActiveTaskRow]) -> usize {
    if tasks.is_empty() {
        return 0;
    }
    tasks.len().min(ACTIVE_TASKS_MAX_ROWS) + usize::from(tasks.len() > ACTIVE_TASKS_MAX_ROWS)
}

/// Render live background jobs, timers, and running subagents directly above
/// the composer so ongoing work is visible at a glance without shifting the
/// bottom-anchored input box.
fn render_active_tasks(
    frame: &mut Frame,
    area: Rect,
    tasks: &[ActiveTaskRow],
    lang: Lang,
    theme: &Theme,
) {
    if area.height == 0 || tasks.is_empty() {
        return;
    }
    let palette = theme.palette;
    let visible = tasks.len().min(ACTIVE_TASKS_MAX_ROWS);
    let hidden = tasks.len().saturating_sub(visible);
    let mut lines = Vec::with_capacity(visible + usize::from(hidden > 0));
    let total_width = area.width.saturating_sub(2) as usize;
    for task in tasks.iter().take(visible) {
        let dot_color = match task.warning {
            true => palette.error,
            false => palette.warning,
        };
        let status_color = match task.warning {
            true => palette.error,
            false => palette.warning,
        };
        let stamp = task
            .timestamp
            .as_deref()
            .map(|ts| format!("[{ts}] "))
            .unwrap_or_default();
        let prefix_w = 2 + UnicodeWidthStr::width(stamp.as_str()); // "• " + stamp
        let status_part = format!(" {}", task.status);
        let status_w = UnicodeWidthStr::width(status_part.as_str());
        let label_room = total_width.saturating_sub(prefix_w + status_w).max(8);
        let mut spans = vec![Span::styled("• ", Style::new().fg(dot_color))];
        if !stamp.is_empty() {
            spans.push(Span::styled(stamp, Style::new().fg(palette.text_muted)));
        }
        spans.push(Span::styled(
            fit(&task.label, label_room),
            Style::new().fg(palette.primary),
        ));
        spans.push(Span::styled(status_part, Style::new().fg(status_color)));
        lines.push(Line::from(spans));
    }
    if hidden > 0 {
        lines.push(Line::from(Span::styled(
            format!("  {}", lang.tf("tasks.more", &[&hidden.to_string()])),
            Style::new().fg(palette.text_muted),
        )));
    }
    frame.render_widget(
        Paragraph::new(lines)
            .style(Style::new().bg(palette.background))
            .block(Block::new().padding(ratatui::widgets::Padding::left(2))),
        area,
    );
}

/// A painted band of rows a pointer can select from. Read-only text — the
/// queued prompts above the input — has no editing model, so the cells this
/// frame drew are both what the highlight covers and what a copy returns.
#[derive(Default)]
struct PaintedCells {
    area: Rect,
    cells: Vec<Vec<String>>,
    selection: Option<(Position, Position)>,
}

impl PaintedCells {
    /// Remember the symbols this frame drew inside `area`.
    fn snapshot(&mut self, frame: &mut Frame, area: Rect) {
        self.area = area;
        let buffer = frame.buffer_mut();
        self.cells = (area.y..area.bottom())
            .map(|y| {
                (area.x..area.right())
                    .map(|x| {
                        buffer
                            .cell(Position::new(x, y))
                            .map(|cell| cell.symbol().to_string())
                            .unwrap_or_default()
                    })
                    .collect()
            })
            .collect();
    }

    /// Reverse the covered cells, the way a transcript drag does, so the band
    /// shows what a release would copy.
    fn paint(&self, frame: &mut Frame) {
        let Some((a, b)) = self.selection else {
            return;
        };
        let (start, end) = if (a.y, a.x) > (b.y, b.x) {
            (b, a)
        } else {
            (a, b)
        };
        let buffer = frame.buffer_mut();
        for y in start.y.max(self.area.y)..=end.y.min(self.area.bottom().saturating_sub(1)) {
            let from = if y == start.y { start.x } else { self.area.x };
            let to = if y == end.y {
                end.x
            } else {
                self.area.right().saturating_sub(1)
            };
            for x in from.max(self.area.x)..=to.min(self.area.right().saturating_sub(1)) {
                if let Some(cell) = buffer.cell_mut(Position::new(x, y)) {
                    cell.set_style(Style::new().add_modifier(Modifier::REVERSED));
                }
            }
        }
    }

    fn begin(&mut self, position: Position) -> bool {
        if self.cells.is_empty() || !self.area.contains(position) {
            return false;
        }
        self.selection = Some((position, position));
        true
    }

    fn update(&mut self, position: Position) {
        let Some((anchor, _)) = self.selection else {
            return;
        };
        let clamped = Position::new(
            position
                .x
                .clamp(self.area.x, self.area.right().saturating_sub(1)),
            position
                .y
                .clamp(self.area.y, self.area.bottom().saturating_sub(1)),
        );
        self.selection = Some((anchor, clamped));
    }

    fn take(&mut self) -> Option<String> {
        let (a, b) = self.selection.take()?;
        if a == b {
            return None;
        }
        let text = selection_text(&self.cells, self.area, a, b);
        (!text.is_empty()).then_some(text)
    }

    /// Forget the band: with nothing queued there is nothing to select. The
    /// drag selection is only dropped here, never by a repaint, or a drag would
    /// lose its anchor on every frame the loop draws.
    fn clear(&mut self) {
        self.cells.clear();
        self.selection = None;
    }
}

/// Which painted surface a drag belongs to. One gesture selects from one
/// surface, so a drag that leaves it clamps instead of jumping to a neighbour.
#[derive(Clone, Copy)]
enum DragTarget {
    Composer,
    Queued,
    Transcript,
}

/// Where the draft was painted and how far a wrapped draft scrolled, recorded
/// by the frame that painted it. The renderer and the pointer share these
/// cells, so a drag selects the characters it covered instead of guessing at
/// the wrap.
#[derive(Clone, Copy)]
struct ComposerText {
    input: Rect,
    row_offset: usize,
}

impl ComposerText {
    /// The byte offset under `position`, clamped into the painted cells so a
    /// drag that leaves the box still selects the last line it crossed.
    fn offset(&self, editor: &Editor, position: Position) -> usize {
        let row = position
            .y
            .clamp(self.input.y, self.input.bottom().saturating_sub(1))
            .saturating_sub(self.input.y);
        let cell = position
            .x
            .clamp(self.input.x, self.input.right().saturating_sub(1))
            .saturating_sub(self.input.x);
        editor.offset_at(
            self.row_offset + row as usize,
            cell as usize,
            self.input.width as usize,
        )
    }
}

fn render_composer(
    frame: &mut Frame,
    area: Rect,
    composer: &Composer,
    theme: &Theme,
) -> Option<ComposerText> {
    render_composer_in(frame, area, composer, theme, composer_column(area.width))
}

fn render_composer_in(
    frame: &mut Frame,
    area: Rect,
    composer: &Composer,
    theme: &Theme,
    column: u16,
) -> Option<ComposerText> {
    let palette = theme.palette;
    let column = column.min(area.width);
    let area = Rect {
        x: area.x + area.width.saturating_sub(column) / 2,
        width: column,
        ..area
    };
    // Shell mode says so in colour: a `!` line goes to the host shell, not the
    // model, and Esc leaves it.
    let shell = composer.mode() == Mode::Shell;
    // The box carries a title, and the title is where the run's state lives:
    // the phase, the queue depth, and any notice, joined with separators. That
    // keeps "is it working, queued, or waiting on me?" beside the input the
    // operator is typing into instead of only in the status strip at the foot
    // of the screen, and it gives the phase a colour of its own.
    let queued = (composer.queued > 0).then(|| {
        if composer.queued == 1 {
            "1 queued".to_string()
        } else {
            format!("{} queued", composer.queued)
        }
    });
    // The idle box carries no label: the word "composer" named the widget
    // rather than saying anything about the run, and the phase below is the
    // fact worth the space.
    let name = if shell {
        "shell · runs locally · output stays in this Session · esc exit"
    } else {
        ""
    };
    let mut parts = composer.phase.iter().cloned().collect::<Vec<_>>();
    // The elapsed time rides the phase it measures: "Waiting for model · 2.0s"
    // reads as one fact, and the title has room for it once the box carries the
    // state instead of a band above the box.
    if composer.phase.is_some() {
        parts.extend(composer.phase_elapsed.iter().cloned());
        // The chord travels with the state it acts on, so the box's top-left
        // reads "Working · 2.1m · Esc interrupt" instead of leaving the way out
        // in a crowded row under the box.
        parts.extend(composer.phase_action.iter().cloned());
    } else if let Some(idle) = &composer.idle {
        parts.push(idle.clone());
    }
    parts.extend(queued);
    parts.extend(composer.notice.iter().cloned());
    let title_style = match shell {
        true => Style::new().fg(palette.warning),
        false => Style::new().fg(palette.text_muted),
    };
    let mut title = Vec::new();
    if !name.is_empty() {
        title.push(Span::styled(format!(" {name} "), title_style));
    }
    if !parts.is_empty() {
        // The separator introduces a label the box carries; a Session title
        // has no widget name, so the state starts the border instead of
        // hanging off a leading dot.
        if !name.is_empty() {
            title.push(Span::styled("· ", Style::new().fg(palette.border)));
        }
        // A run in flight gets the braille spinner beside its phase, so the box
        // reads as moving even while the phase name stays the same. Past half a
        // minute of waiting the tone turns warning, which is the one signal
        // that separates "thinking" from "wedged" without reading the words.
        // A wait on background work is a run in flight as far as the operator
        // is concerned, so it gets the same spinner: a title that never moves
        // is what made a twenty-minute build read as a Session that stopped.
        let live = composer.phase.is_some() || composer.idle_live;
        let tone = match (composer.phase.is_some(), live) {
            (false, false) => palette.text_muted,
            (false, true) => palette.accent,
            (true, _) => match (shell, composer.phase_alert) {
                (true, _) => palette.warning,
                (false, true) => palette.warning,
                (false, false) => palette.accent,
            },
        };
        let label = parts.join(" · ");
        if live {
            let tick = (now_ms() / 160) as usize;
            let frame = SPINNER_FRAMES[tick % SPINNER_FRAMES.len()];
            title.push(Span::styled(format!("{frame} "), Style::new().fg(tone)));
            if !composer.phase_alert {
                // Sweep a gentle light highlight across the stationary phase
                // label rather than the fast-scrolling transcript above.
                title.extend(shimmer_spans(&label, tone, palette.text, tick));
            } else {
                title.push(Span::styled(label, Style::new().fg(tone)));
            }
        } else {
            title.push(Span::styled(label, Style::new().fg(tone)));
        }
        title.push(Span::styled(" ", Style::new()));
    }
    // The box keeps one border colour in normal mode and the shell warning when
    // a `!` line is active: the composer is where typing latency lives, and a
    // border that changes with the draft makes every keystroke repaint the whole
    // band for decoration.
    let border = match shell {
        true => palette.warning,
        false => palette.border,
    };
    let block = Block::bordered()
        .title(Line::from(title))
        .border_style(Style::new().fg(border))
        .style(Style::new().bg(palette.background));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.width == 0 || inner.height == 0 {
        return None;
    }
    let padded = Rect {
        x: inner.x + 1,
        width: inner.width.saturating_sub(2),
        ..inner
    };
    Some(render_composer_body(frame, padded, composer, theme, shell))
}

/// Sweep a soft running-light highlight across `text` on each animation tick.
///
/// The highlight band glides across graphemes by interpolating RGB channels
/// from `base` toward `highlight`, leaving a short calm pause between sweeps.
/// Non-RGB palette colours stay flat so 16-colour terminals never flicker.
fn shimmer_spans(text: &str, base: Color, highlight: Color, tick: usize) -> Vec<Span<'static>> {
    let (Color::Rgb(br, bg, bb), Color::Rgb(hr, hg, hb)) = (base, highlight) else {
        return vec![Span::styled(text.to_string(), Style::new().fg(base))];
    };
    let graphemes: Vec<&str> =
        unicode_segmentation::UnicodeSegmentation::graphemes(text, true).collect();
    if graphemes.is_empty() {
        return Vec::new();
    }
    let cycle = graphemes.len() + 6;
    let center = (tick % cycle) as isize - 2;
    let blend = |weight: u16| -> Color {
        let mix =
            |a: u8, b: u8| -> u8 { ((a as u16 * (100 - weight) + b as u16 * weight) / 100) as u8 };
        Color::Rgb(mix(br, hr), mix(bg, hg), mix(bb, hb))
    };
    let mut spans: Vec<Span<'static>> = Vec::new();
    let mut run_color: Option<Color> = None;
    let mut run_text = String::new();
    for (idx, grapheme) in graphemes.iter().enumerate() {
        let weight = match (idx as isize - center).abs() {
            0 => 85,
            1 => 45,
            2 => 18,
            _ => 0,
        };
        let color = if weight == 0 { base } else { blend(weight) };
        if run_color == Some(color) {
            run_text.push_str(grapheme);
        } else {
            if let Some(prev) = run_color.replace(color) {
                spans.push(Span::styled(
                    std::mem::take(&mut run_text),
                    Style::new().fg(prev),
                ));
            }
            run_text.push_str(grapheme);
        }
    }
    if let Some(color) = run_color {
        spans.push(Span::styled(run_text, Style::new().fg(color)));
    }
    spans
}

/// The draft, its selection, the caret and the completion list, painted inside
/// whatever chrome the caller drew around it: a Session composer's box or the
/// landing prompt's two rules.
fn render_composer_body(
    frame: &mut Frame,
    padded: Rect,
    composer: &Composer,
    theme: &Theme,
    shell: bool,
) -> ComposerText {
    let palette = theme.palette;
    let accent = if shell {
        palette.warning
    } else {
        palette.primary
    };
    let completion_rows = composer
        .completion
        .items
        .len()
        .min(COMPOSER_COMPLETION_ROWS) as u16;
    let input_rows = Rect {
        height: padded.height.saturating_sub(completion_rows),
        ..padded
    };
    // Shell mode prints a gutter marker and shifts the input right by it, so
    // the operator sees `! ` before the command while the buffer still holds
    // only the command and the cursor keeps its cell offset.
    let gutter = if shell { SHELL_GUTTER } else { 0 };
    // A roomy box reads top-hung: the input sits in the vertical middle of
    // the space it has, so a one-line prompt does not hug the top border
    // while an empty row sits under it. The Session composer is sized to its
    // content exactly, so this offset is zero there and only the roomier
    // launcher box moves.
    let content_rows = if composer.editor.is_empty() && composer.completion.items.is_empty() {
        1
    } else {
        composer
            .editor
            .display_rows(input_rows.width.saturating_sub(gutter) as usize)
            .clamp(1, input_rows.height as usize) as u16
    };
    let vertical_offset = input_rows.height.saturating_sub(content_rows) / 2;
    let input_area = Rect {
        x: input_rows.x.saturating_add(gutter),
        y: input_rows.y + vertical_offset,
        width: input_rows.width.saturating_sub(gutter),
        height: input_rows.height.saturating_sub(vertical_offset),
    };
    if shell && input_rows.width >= SHELL_GUTTER {
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                "! ",
                Style::new().fg(accent).add_modifier(Modifier::BOLD),
            ))),
            Rect {
                width: SHELL_GUTTER,
                ..input_rows
            },
        );
    }
    let (cursor_row, cursor_cell) = composer.editor.display_cursor(input_area.width as usize);
    let row_offset = cursor_row.saturating_sub(input_area.height.saturating_sub(1) as usize);
    let text_color = if shell { accent } else { palette.text };
    // The selection is painted in the accent on the composer's own background,
    // so the text stays readable while the covered cells read as chosen.
    let selection_style = Style::new().fg(palette.background).bg(accent);
    let selection_cells = composer.editor.selection_cells();
    if composer.editor.is_empty() && composer.completion.items.is_empty() {
        // The work the finished turn left behind outranks the rotating example:
        // it is this Session's own next todo, dim until `Tab` promotes it. The
        // `!` line runs commands, so it keeps its own examples. A wait or a
        // block is never typed, so it paints on its own row above the box
        // instead of reading here as draft text.
        // The terminal paints its block cursor on the composer's first cell,
        // and a wide glyph there is cut in half: a CJK hint read as a different
        // word. The hint starts one cell right of the caret so the whole first
        // glyph stays visible.
        let line = match (&composer.hint, shell) {
            // A running turn leaves the empty composer blank: the box title
            // already carries the phase and the queue depth, and an example
            // beside live work is an invitation to start something else.
            // codex and Claude Code paint their idle hints only while idle.
            (ComposerHint::Busy, false) => Line::default(),
            (_, true) | (ComposerHint::None, false) => {
                // An empty composer offers the example the TS prompt cycles
                // through: one quiet sentence, `Run a command…` on a `!` line.
                // The pick is the stored per-mount roll, not a clock drift, so
                // the example stays put the way the TS one does between Session
                // changes.
                let examples: &[&str] = if shell {
                    &SHELL_PLACEHOLDERS
                } else if composer.lang == Lang::Zh {
                    &PLACEHOLDERS_ZH
                } else {
                    &PLACEHOLDERS
                };
                let verb = if shell {
                    composer.lang.t("composer.run")
                } else {
                    composer.lang.t("composer.ask")
                };
                let example = examples[composer.placeholder % examples.len()];
                Line::from(Span::styled(
                    format!(" {verb} \u{201c}{example}\u{201d}"),
                    Style::new().fg(palette.text_muted),
                ))
            }
            (ComposerHint::Next(next), false) => Line::from(vec![
                Span::styled(
                    format!(
                        " {next_label}: {next}",
                        next_label = composer.lang.t("composer.next")
                    ),
                    Style::new().fg(palette.text_muted),
                ),
                Span::styled(" (tab)", Style::new().fg(palette.text_muted).dim()),
            ]),
        };
        frame.render_widget(Paragraph::new(line), input_area);
    } else {
        let lines = composer
            .editor
            .display_lines(input_area.width as usize)
            .into_iter()
            .skip(row_offset)
            .take(input_area.height as usize)
            .map(|(index, start, line)| {
                let selection = selection_cells
                    .iter()
                    .find(|(line_index, _, _)| *line_index == index)
                    .map(|(_, start, end)| (*start, *end));
                composer_line(
                    &line,
                    start,
                    selection,
                    Style::new().fg(text_color),
                    selection_style,
                )
            })
            .collect::<Vec<_>>();
        frame.render_widget(Paragraph::new(lines), input_area);
    }

    let cursor_row = cursor_row - row_offset;
    if cursor_row < input_area.height as usize && cursor_cell < input_area.width as usize {
        frame.set_cursor_position(Position::new(
            input_area.x + cursor_cell as u16,
            input_area.y + cursor_row as u16,
        ));
    }

    let completion_area = Rect {
        y: padded.y + input_rows.height,
        height: completion_rows,
        ..padded
    };
    // A command row says what the command does, so the operator does not have
    // to remember which of `status` and `sessions` prints usage. File
    // completion keeps the bare path.
    let names = composer
        .completion
        .items
        .iter()
        .take(COMPOSER_COMPLETION_ROWS)
        .map(|path| UnicodeWidthStr::width(path.as_str()))
        .max()
        .unwrap_or(0);
    let items = composer
        .completion
        .items
        .iter()
        .take(COMPOSER_COMPLETION_ROWS)
        .enumerate()
        .map(|(index, path)| {
            let selected = index == composer.completion.selected;
            let mut spans = vec![Span::styled(
                format!("{}{path}", if selected { "▸ " } else { "  " }),
                if selected {
                    Style::new()
                        .fg(palette.primary)
                        .add_modifier(Modifier::BOLD)
                } else {
                    Style::new().fg(palette.text_muted)
                },
            )];
            if let Some(detail) = composer
                .details
                .get(path)
                .filter(|_| composer.completion.kind == CompletionKind::Command)
            {
                let pad = names.saturating_sub(UnicodeWidthStr::width(path.as_str())) + 2;
                spans.push(Span::styled(
                    format!("{}{detail}", " ".repeat(pad)),
                    Style::new().fg(palette.text_muted),
                ));
            }
            Line::from(spans)
        })
        .collect::<Vec<_>>();
    frame.render_widget(Paragraph::new(items), completion_area);
    ComposerText {
        input: input_area,
        row_offset,
    }
}

/// Skip `offset` display cells and take at most `width` cells of a line.
fn fit(text: &str, width: usize) -> String {
    let single = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if UnicodeWidthStr::width(single.as_str()) <= width {
        return single;
    }
    let room = width.saturating_sub(1) as u16;
    format!("{}…", clip_cells(&single, 0, room))
}

/// Push one sidebar row whose clipped text a hover tip can complete: the row
/// shows `fit(...)`'s cut, the tip carries the whole string. Sidebar rows never
/// wrap, so a row wider than the column is where information otherwise dies.
/// The plural suffix for a billed-usage count, so "1 attempt" and "2 attempts"
/// both read as English.
fn plural(count: u64) -> &'static str {
    match count {
        1 => "",
        _ => "s",
    }
}

fn hoverable_line(
    hover_rows: &mut Vec<HoverRow>,
    inner: ratatui::layout::Rect,
    lines: &mut Vec<Line<'static>>,
    text: String,
    style: ratatui::style::Style,
    width: usize,
) {
    hover_rows.push(HoverRow {
        row: inner.y + lines.len() as u16,
        span: (inner.x, inner.x + inner.width.saturating_sub(1)),
        text: text.clone(),
    });
    // Every detail row sits one indent in: only section headers touch the
    // rule, and that indent is what makes the column scan as sections instead
    // of one wall of text. `fit` handles the body alone so the indent survives
    // its whitespace collapse.
    lines.push(Line::from(Span::styled(
        format!("  {}", fit(&text, width.saturating_sub(2))),
        style,
    )));
}

/// The width the label of a `grid_row` is padded to, so a section's figures
/// stack in one column instead of starting wherever the label ended.
const GRID_LABEL_WIDTH: usize = 8;

/// The bar that sits under the context row: the filled share of the window,
/// then the empty rest.
///
/// The percentage alone asks the reader to picture a fraction; the bar answers
/// "how close am I" at a glance, which is the question the row exists for. It
/// fills to the widest run the column can hold after the row's own indent, so
/// the same figure reads the same length at every window size.
const CONTEXT_BAR_GLYPH: char = '█';
const CONTEXT_BAR_EMPTY: char = '░';

/// How many cells the context bar may claim: wide enough to read as a bar,
/// narrow enough to leave the figures their own column.
const CONTEXT_BAR_MAX: usize = 24;
const CONTEXT_BAR_MIN: usize = 6;

/// The `filled` share of `total` as `(filled cells, total cells)`.
///
/// The two runs are reported apart because they carry different ink: one colour
/// for both made the whole bar read as full, and the filled share — the only
/// part the reader needs — disappeared into the empty rest.
///
/// A non-zero occupancy keeps at least one cell. Truncating the share painted a
/// completely empty bar beside a figure that said a tenth of the window was
/// used; on the six-cell bar a narrow column leaves, that hid every reading
/// below seventeen percent. Zero total paints nothing rather than a full bar:
/// an unknown ceiling is not a full one.
fn context_bar(filled: u64, total: u64, width: usize) -> (usize, usize) {
    let cells = width.clamp(CONTEXT_BAR_MIN, CONTEXT_BAR_MAX);
    if total == 0 {
        return (0, 0);
    }
    let share = (filled.min(total) as u128 * cells as u128 / total as u128) as usize;
    let share = match filled {
        0 => 0,
        _ => share.max(1),
    };
    (share.min(cells), cells)
}

/// A section header: upper case, bold, tinted with a syntax hue so stacked
/// headers read as structure instead of decoration — each section gets its
/// own vivid hue from the theme's code palette, while `NO_COLOR` and dumb
/// terminals drop the tint to plain bold. It carries no `▾` — the glyph
/// promised a disclosure that does not exist.
fn section_header(title: &str, color: Color) -> Line<'static> {
    Line::from(Span::styled(
        title.to_string(),
        Style::new().fg(color).add_modifier(Modifier::BOLD),
    ))
}

/// One aligned `label  value` row under a section header. The label column is
/// fixed so the values line up; `fit` cannot build this row because collapsing
/// runs of spaces is exactly what the alignment is made of.
fn grid_row(
    hover_rows: &mut Vec<HoverRow>,
    inner: ratatui::layout::Rect,
    lines: &mut Vec<Line<'static>>,
    label: &str,
    value: &str,
    value_style: ratatui::style::Style,
    palette: &crate::theme::Palette,
) {
    let width = inner.width as usize;
    // The labels are our own ASCII words, so padding by character count is the
    // cell width too.
    let indent = format!(
        "  {label}{}",
        " ".repeat(GRID_LABEL_WIDTH.saturating_sub(label.len()))
    );
    hover_rows.push(HoverRow {
        row: inner.y + lines.len() as u16,
        span: (inner.x, inner.x + inner.width.saturating_sub(1)),
        text: format!("{label} {value}"),
    });
    let label_width = UnicodeWidthStr::width(indent.as_str()) as u16;
    lines.push(Line::from(vec![
        Span::styled(
            clip_cells(&indent, 0, width as u16),
            Style::new().fg(palette.text_muted),
        ),
        Span::styled(
            clip_cells(value, 0, (width as u16).saturating_sub(label_width)),
            value_style,
        ),
    ]));
}

/// Two `label  value` pairs on one row. The figures are right-aligned so a
/// column of them compares by shape instead of by reading each number; pairing
/// them keeps the column short without turning the numbers back into prose.
fn grid_pair(
    hover_rows: &mut Vec<HoverRow>,
    inner: ratatui::layout::Rect,
    lines: &mut Vec<Line<'static>>,
    first: (&str, String),
    second: (&str, String),
    style: ratatui::style::Style,
    width: usize,
) {
    // The value column starts where a single-value row's does, so a section
    // can mix single and paired rows without the figures stepping sideways.
    let text = format!(
        "  {:<8}{:<8}{:<6}{:>4}",
        first.0, first.1, second.0, second.1
    );
    hover_rows.push(HoverRow {
        row: inner.y + lines.len() as u16,
        span: (inner.x, inner.x + inner.width.saturating_sub(1)),
        text: format!("{} {} · {} {}", first.0, first.1, second.0, second.1),
    });
    lines.push(Line::from(Span::styled(
        clip_cells(&text, 0, width as u16),
        style,
    )));
}

/// One wrapped display row of the draft as spans, with the selected cells
/// carrying the highlight. `start` is the cell of the logical line the row
/// begins at, so a selection over CJK text covers exactly the cells the
/// terminal shows for it.
fn composer_line(
    line: &str,
    start: usize,
    selection: Option<(usize, usize)>,
    text: ratatui::style::Style,
    highlighted: ratatui::style::Style,
) -> ratatui::text::Line<'static> {
    let mut spans: Vec<ratatui::text::Span<'static>> = Vec::new();
    let mut current = String::new();
    let mut current_highlighted = false;
    let mut cell = start;
    for c in line.chars() {
        let highlighted_cell = selection.is_some_and(|(from, to)| cell >= from && cell < to);
        if highlighted_cell != current_highlighted && !current.is_empty() {
            let style = if current_highlighted {
                highlighted
            } else {
                text
            };
            spans.push(ratatui::text::Span::styled(
                std::mem::take(&mut current),
                style,
            ));
        }
        current_highlighted = highlighted_cell;
        current.push(c);
        cell += UnicodeWidthChar::width(c).unwrap_or(0);
    }
    if !current.is_empty() {
        let style = if current_highlighted {
            highlighted
        } else {
            text
        };
        spans.push(ratatui::text::Span::styled(current, style));
    }
    if spans.is_empty() {
        spans.push(ratatui::text::Span::styled(String::new(), text));
    }
    ratatui::text::Line::from(spans)
}

fn clip_cells(line: &str, offset: usize, width: u16) -> String {
    let mut skipped = 0;
    let mut taken = 0;
    let limit = width as usize;
    let mut out = String::new();
    for c in line.chars() {
        let cells = UnicodeWidthChar::width(c).unwrap_or(0);
        if skipped < offset {
            skipped += cells;
            continue;
        }
        if taken + cells > limit {
            break;
        }
        taken += cells;
        out.push(c);
    }
    out
}

/// The last 24 hours of billed usage, one glyph per hour.
///
/// Colour only ever underlines what the glyphs already say: bar height is the
/// volume against the day's 95th percentile (an hour above it fills the top
/// level), the trailing column is the current hour, `~` says a figure covers
/// fewer turns than the window counted, and `partial` says retention removed
/// rows inside it. A monochrome terminal loses none of those facts.
/// The hourly table's numeric columns. Seven cells hold the widest compact
/// token count (`1254.4m`); the hit column holds `100%`.
const MODEL_IN_CELLS: usize = 7;
const MODEL_OUT_CELLS: usize = 7;
const MODEL_CACHE_CELLS: usize = 5;

/// The table starts two cells in, the same indent the Session usage rows above
/// keep, so a scan down the column crosses both blocks on one line.
const MODEL_INDENT: usize = 2;

/// One row of the hourly model table: the name takes the cells the figures
/// leave, and the three numeric columns sit right-aligned under their header
/// so long model names truncate in one column instead of pushing `in`/`out`
/// off the row.
fn model_row(name: &str, input: u64, output: u64, hit: &str, width: usize) -> String {
    let numbers = MODEL_IN_CELLS + MODEL_OUT_CELLS + MODEL_CACHE_CELLS + 3;
    let name_cells = width.saturating_sub(numbers + MODEL_INDENT).max(8);
    format!(
        "{:indent$}{:<name_cells$} {:>in_cells$} {:>out_cells$} {:>hit_cells$}",
        "",
        fit(name, name_cells),
        crate::status::compact_tokens(input),
        crate::status::compact_tokens(output),
        hit,
        indent = MODEL_INDENT,
        name_cells = name_cells,
        in_cells = MODEL_IN_CELLS,
        out_cells = MODEL_OUT_CELLS,
        hit_cells = MODEL_CACHE_CELLS,
    )
}

/// Plan quota: the subscription the next request draws from, not this
/// Session's spend. One row per window; a provider without a meter contributes
/// nothing, so an empty answer leaves the sidebar as it was.
fn quota_lines(
    quota: Option<&crate::status::PlanQuota>,
    lang: Lang,
    palette: &crate::theme::Palette,
    width: usize,
) -> Vec<Line<'static>> {
    let Some(quota) = quota.filter(|quota| !quota.is_empty()) else {
        return Vec::new();
    };
    let muted = Style::new().fg(palette.text_muted);
    let mut lines = vec![section_header(
        lang.t("quota.title"),
        palette.syntax.variable,
    )];
    for provider in &quota.providers {
        let mut name = provider.provider.clone();
        if !provider.plan.is_empty() {
            name.push(' ');
            name.push_str(&provider.plan);
        }
        // The default account is the common case; name the others so two
        // logins on one integration read as two rows, not one repeated plan.
        if !provider.label.is_empty() && provider.label != "default" {
            name.push_str(" · ");
            name.push_str(&provider.label);
        }
        lines.push(Line::from(Span::styled(
            format!("  {name}"),
            Style::new().fg(palette.text),
        )));
        for window in &provider.windows {
            let ink = match window.status.as_str() {
                "exhausted" => palette.error,
                "warning" => palette.warning,
                _ => palette.secondary,
            };
            let percent = window.percent.clamp(0.0, 100.0);
            let id = match window.id.as_str() {
                "monthly" => "mo",
                other => other,
            };
            let mut reset = window
                .resets_at_ms
                .map(|at| format!("· {}", until_reset(lang, at)))
                .unwrap_or_default();
            // Every window is one row: the percentage, the absolute figures a
            // plan is bought in, and the countdown share it. When the column is
            // too narrow the amount goes first and the countdown second.
            let mut amount = quota_amount(window);
            let mut cells = quota_bar_cells(width, amount.as_deref(), &reset);
            if cells < 4 {
                amount = None;
                cells = quota_bar_cells(width, None, &reset);
            }
            if cells < 4 {
                reset.clear();
                cells = quota_bar_cells(width, None, "");
            }
            let cells = cells.clamp(4, 14);
            let filled = if percent > 0.0 {
                ((percent / 100.0) * cells as f64).round() as usize
            } else {
                0
            }
            .min(cells);
            let mut spans = vec![
                Span::styled(format!("  {id:<3}"), muted),
                Span::styled(
                    CONTEXT_BAR_GLYPH.to_string().repeat(filled),
                    Style::new().fg(ink),
                ),
                Span::styled(
                    CONTEXT_BAR_EMPTY.to_string().repeat(cells - filled),
                    Style::new().fg(palette.element),
                ),
                Span::styled(format!(" {:>3.0}%", percent), Style::new().fg(ink)),
            ];
            if let Some(amount) = &amount {
                spans.push(Span::styled(format!(" {amount}"), muted));
            }
            if !reset.is_empty() {
                spans.push(Span::styled(format!(" {reset}"), muted));
            }
            lines.push(Line::from(spans));
        }
    }
    lines
}

/// How many cells the bar may claim once the row's fixed columns and the
/// optional amount/countdown have taken theirs.
fn quota_bar_cells(width: usize, amount: Option<&str>, reset: &str) -> usize {
    let extra = amount.map_or(0, |amount| 1 + amount.chars().count())
        + if reset.is_empty() {
            0
        } else {
            1 + reset.chars().count()
        };
    width.saturating_sub(5 + 5 + extra)
}

/// The absolute figures a plan is bought in, when the window publishes them.
fn quota_amount(window: &crate::status::PlanWindow) -> Option<String> {
    if window.unit == "percent" {
        return None;
    }
    match (window.used, window.limit) {
        (Some(used), Some(limit)) => Some(format!("{}/{}", plan_figure(used), plan_figure(limit))),
        (Some(used), None) => Some(plan_figure(used)),
        (None, Some(limit)) => Some(format!("/{}", plan_figure(limit))),
        (None, None) => None,
    }
}

/// An absolute plan figure without separators, so it fits beside the bar:
/// `9215`, `89.3`, `45`.
fn plan_figure(value: f64) -> String {
    match value.fract() == 0.0 {
        true => format!("{value:.0}"),
        false => format!("{value:.1}"),
    }
}

/// The provider id inside the status strip's serving facts: `facts()` joins
/// the catalog provider, account, protocol and variant with ` · `, and the
/// ledger's routes are keyed by that first fragment.
fn provider_id(serving: &str) -> &str {
    serving.split(" · ").next().unwrap_or(serving)
}

/// The billing slot: how the next request is charged.
///
/// A plan provider counts down its subscription windows. A provider paid per
/// use has no window to count, so it reports what its turns cost and what
/// prompt caching kept off the bill, in the currency it charges in. Until a
/// model is selected there is no provider to ask about, and the stored meters
/// are what the install has to show.
fn billing_lines(
    usage: Option<&crate::status::HourlyUsage>,
    quota: Option<&crate::status::PlanQuota>,
    provider: Option<&str>,
    lang: Lang,
    palette: &crate::theme::Palette,
    width: usize,
) -> Vec<Line<'static>> {
    let provider = provider.map(provider_id);
    let metered = provider.is_some_and(|provider| {
        quota.is_some_and(|quota| quota.providers.iter().any(|row| row.provider == provider))
    });
    match (provider, metered) {
        (Some(_), true) => quota_lines(quota, lang, palette, width),
        (Some(_), false) => pay_lines(usage, provider, lang, palette),
        (None, _) => quota_lines(quota, lang, palette, width),
    }
}

/// What a pay-per-use provider charged over the window, and the cache read's
/// saving. A provider with no priced turn in the window says so rather than
/// reading as a provider that spent nothing.
fn pay_lines(
    usage: Option<&crate::status::HourlyUsage>,
    provider: Option<&str>,
    lang: Lang,
    palette: &crate::theme::Palette,
) -> Vec<Line<'static>> {
    let Some(provider) = provider else {
        return Vec::new();
    };
    let muted = Style::new().fg(palette.text_muted);
    let mut lines = vec![section_header(lang.t("pay.title"), palette.syntax.variable)];
    let Some(spend) =
        usage.and_then(|usage| usage.providers.iter().find(|row| row.provider == provider))
    else {
        lines.push(Line::from(Span::styled(
            format!("  {}", lang.t("usage.none")),
            muted,
        )));
        return lines;
    };
    let label = |text: &str| {
        format!(
            "  {}{}",
            text,
            " ".repeat(8usize.saturating_sub(unicode_width::UnicodeWidthStr::width(text)))
        )
    };
    lines.push(Line::from(vec![
        Span::styled(label(lang.t("pay.spent")), muted),
        Span::styled(
            money(&spend.currency, spend.cost),
            Style::new().fg(palette.text),
        ),
    ]));
    // A gateway that billed the turn itself reports the money but no rates,
    // so its saving is unknown: a zero would claim caching saved nothing.
    if spend.rated_turns > 0 {
        lines.push(Line::from(vec![
            Span::styled(label(lang.t("pay.saved")), muted),
            Span::styled(
                money(&spend.currency, spend.saved),
                Style::new().fg(palette.success),
            ),
        ]));
    }
    lines
}

/// A money figure in the currency the provider bills in. The ledger never
/// converts, so the symbol has to name the unit a reader is looking at.
fn money(currency: &str, amount: f64) -> String {
    match currency {
        "usd" => format!("${amount:.3}"),
        "cny" => format!("¥{amount:.3}"),
        "" => format!("{amount:.3}"),
        other => format!("{amount:.3} {}", other.to_ascii_uppercase()),
    }
}

/// How long a window has left, in the unit a reader would say it in. A reset
/// that already passed reads "now" rather than a negative countdown.
fn until_reset(lang: Lang, at_ms: u64) -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as u64)
        .unwrap_or(0);
    let left = at_ms.saturating_sub(now) / 1_000;
    match left {
        0 => lang.t("quota.now").to_owned(),
        1..=59 => format!("{left}s"),
        60..=3_599 => format!("{}m", left / 60),
        3_600..=86_399 => format!("{}h{}m", left / 3_600, (left % 3_600) / 60),
        _ => format!("{}d", left / 86_400),
    }
}

fn hourly_lines(
    usage: Option<&crate::status::HourlyUsage>,
    width: usize,
    lang: Lang,
    palette: &crate::theme::Palette,
) -> (Vec<Line<'static>>, Vec<(usize, String)>) {
    const GLYPHS: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
    let muted = Style::new().fg(palette.text_muted);
    // The window spans the workspace ledger rather than this Session: say so,
    // or every Session's sidebar reads the same figures and the block looks
    // like a stub instead of a total.
    let mut lines = vec![section_header(
        lang.t("workspace.24h"),
        palette.syntax.keyword,
    )];
    let mut hover: Vec<(usize, String)> = Vec::new();
    let Some(usage) = usage else {
        lines.push(Line::from(Span::styled(
            format!("  {}", lang.t("usage.none")),
            muted,
        )));
        return (lines, hover);
    };
    // A narrow column pairs hours instead of dropping them: the shape of the
    // day is the point, and twelve two-hour glyphs keep it.
    let pair = width < 26;
    let cells = usage
        .buckets
        .chunks(if pair { 2 } else { 1 })
        .map(|chunk| {
            chunk
                .iter()
                .fold(0u64, |total, bucket| total.saturating_add(bucket.tokens))
        })
        .collect::<Vec<_>>();
    if cells.is_empty() {
        lines.push(Line::from(Span::styled(
            format!("  {}", lang.t("usage.none")),
            muted,
        )));
        return (lines, hover);
    }
    let mut sorted = cells.clone();
    sorted.sort_unstable();
    let p95 = sorted[(sorted.len() * 95 / 100).min(sorted.len() - 1)];
    let mut spans = Vec::with_capacity(cells.len());
    for (index, tokens) in cells.iter().enumerate() {
        let colour = match tokens {
            0 => palette.element,
            _ if index + 1 == cells.len() => palette.primary,
            _ if *tokens > p95 => palette.warning,
            _ => palette.accent,
        };
        // Bar height is the volume against the day's 95th percentile hour, so
        // one outlier cannot flatten the other twenty-three into the baseline;
        // an hour above that percentile fills the top level and keeps its
        // warning colour, which is how a monochrome reader still sees it.
        // Zero hours keep a baseline dot so the axis stays 24 cells wide: a gap
        // would read as "no data", which is a different fact from "no spend".
        let glyph = match *tokens {
            0 => '·',
            tokens => {
                let top = GLYPHS.len() as u64;
                let level = match tokens > p95 {
                    true => top,
                    false => (tokens * (top - 1) / p95.max(1)).clamp(1, top - 1),
                };
                GLYPHS[level as usize - 1]
            }
        };
        spans.push(Span::styled(glyph.to_string(), Style::new().fg(colour)));
    }
    lines.push(Line::from(spans));
    // The marker under the last column says "this hour is still filling".
    lines.push(Line::from(vec![
        Span::raw(" ".repeat(cells.len().saturating_sub(1))),
        Span::styled("▸", Style::new().fg(palette.primary)),
    ]));
    let compact = crate::status::compact_tokens;
    lines.push(Line::from(vec![
        Span::styled(format!("{} ", lang.t("in")), muted),
        Span::styled(compact(usage.input), Style::new().fg(palette.secondary)),
        Span::styled(format!(" · {} ", lang.t("out")), muted),
        Span::styled(compact(usage.output), Style::new().fg(palette.warning)),
        Span::styled(format!(" · {} ", lang.t("cache")), muted),
        Span::styled(
            usage
                .cache_hit()
                .map(|hit| format!("{:.0}%", hit * 100.0))
                .unwrap_or_else(|| "—".into()),
            Style::new().fg(palette.success),
        ),
    ]));
    // The totals never name the model that earned them. One row per served
    // model, busiest first as the engine ordered them, keeps "which model did
    // the day's spend belong to" a glance instead of a guess. Six model rows
    // are the window a tall sidebar shows without crowding the histogram's
    // meaning. Once the day spread across providers, each provider heads its
    // own group and its models indent under it — a flat wall of look-alike
    // rows hides which provider billed what.
    const MODEL_ROWS: usize = 6;
    let providers: std::collections::HashSet<Option<&str>> = usage
        .models
        .iter()
        .map(|model| model.provider.as_deref())
        .collect();
    let grouped = providers.len() > 1;
    // The header names each column: a long model name truncates in its own
    // column instead of running the figures together, and `in`/`out`/`cache`
    // stay findable as you scan down the rows.
    {
        let numbers = MODEL_IN_CELLS + MODEL_OUT_CELLS + MODEL_CACHE_CELLS + 3;
        let name_cells = width.saturating_sub(numbers + MODEL_INDENT).max(8);
        // CJK labels own two cells per character, so the header pads to the
        // columns' *display* width: a format-width pad would drift the labels
        // off the ASCII figures beneath them.
        let header_cell = |label: &str, cells: usize| {
            let pad = cells.saturating_sub(unicode_width::UnicodeWidthStr::width(label));
            format!("{}{}", " ".repeat(pad), label)
        };
        let model_label = lang.t("model");
        let model_cells =
            name_cells.saturating_sub(unicode_width::UnicodeWidthStr::width(model_label));
        lines.push(Line::from(Span::styled(
            format!(
                "{}{}{} {} {} {}",
                " ".repeat(MODEL_INDENT),
                model_label,
                " ".repeat(model_cells),
                header_cell(lang.t("in"), MODEL_IN_CELLS),
                header_cell(lang.t("out"), MODEL_OUT_CELLS),
                header_cell(lang.t("cache"), MODEL_CACHE_CELLS),
            ),
            muted,
        )));
    }
    let mut open_provider = None;
    for (index, model) in usage.models.iter().enumerate() {
        if index == MODEL_ROWS {
            let more = usage.models.len() - MODEL_ROWS;
            lines.push(Line::from(Span::styled(
                format!("  {}", lang.tf("usage.more", &[&more.to_string()])),
                muted,
            )));
            break;
        }
        let hit = model
            .cache_hit()
            .map(|hit| format!("{:.0}%", hit * 100.0))
            .unwrap_or_else(|| "—".into());
        let provider = model.provider.as_deref();
        if grouped && provider != open_provider {
            open_provider = provider;
            if let Some(name) = provider {
                lines.push(Line::from(Span::styled(name.to_string(), muted)));
            }
        }
        let row = model_row(&model.model, model.input, model.output, &hit, width);
        hover.push((
            lines.len(),
            format!(
                "{} · {} {} · {} {} · {} {}",
                model.model,
                lang.t("in"),
                compact(model.input),
                lang.t("out"),
                compact(model.output),
                lang.t("cache"),
                hit
            ),
        ));
        lines.push(Line::from(Span::styled(row, muted)));
    }
    let mut money = Vec::new();
    // Only render the USD figure when USD-billed turns actually contributed
    // non-zero spend; CNY/other-currency gateways report their native total in
    // the dedicated `24H · COST` section and must not paint a bogus `$0.000`.
    if usage.cost_turns > 0 && usage.cost_usd > 0.0 {
        // `~` marks turns that carried no figure at all, so a partial answer
        // is never read as the day's whole price.
        let suffix = match usage.cost_turns >= usage.turns && !usage.truncated {
            true => String::new(),
            false => " ~".to_string(),
        };
        money.push(Span::styled(
            format!("${:.3}", usage.cost_usd),
            Style::new().fg(palette.text),
        ));
        if !suffix.is_empty() {
            money.push(Span::styled(suffix, muted));
        }
        money.push(Span::styled(" · ", muted));
    }
    money.push(Span::styled(
        lang.tf(
            "usage.turns",
            &[&usage.turns.to_string(), plural(usage.turns)],
        ),
        muted,
    ));
    if let Some((start_ms, tokens)) = usage.peak {
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_millis() as u64)
            .unwrap_or(0);
        let hours_ago = now_ms.saturating_sub(start_ms) / 3_600_000;
        let ago = match hours_ago {
            0 => lang.t("usage.now").to_string(),
            hours => format!("-{hours}h"),
        };
        money.push(Span::styled(
            lang.tf("usage.peak", &[&ago, &compact(tokens)]),
            muted,
        ));
    }
    // The histogram and the numbers are two different reads: a blank row
    // between them lets the eye take the shape first, then the figures.
    lines.push(Line::default());
    lines.push(Line::from(money));
    // An unhealthy cache state carries its own next step: billed input that
    // the cache barely recognised is the one shape compaction actually
    // fixes, so name the command instead of printing a bare percentage. It
    // sits in its own group below the figures — and opens one only when it has
    // something to say, so the boundary above the next section stays a single
    // blank row.
    let low_cache = usage.cache_hit().is_some_and(|hit| hit < 0.5) && usage.input >= 50_000;
    if low_cache || usage.truncated {
        lines.push(Line::default());
    }
    if low_cache {
        lines.push(Line::from(vec![
            Span::styled(lang.t("usage.low_cache"), Style::new().fg(palette.warning)),
            Span::styled("/compact", Style::new().fg(palette.secondary)),
            Span::styled(lang.t("usage.low_cache_hint"), muted),
        ]));
    }
    if usage.truncated {
        lines.push(Line::from(Span::styled(
            lang.t("usage.truncated"),
            Style::new().fg(palette.warning),
        )));
    }
    (lines, hover)
}

/// One sidebar row whose clipped title a hover tip can complete.
#[derive(Debug)]
pub struct HoverRow {
    /// The screen row the tip belongs to.
    pub row: u16,
    /// The columns that row occupies. The transcript shares these rows, so the
    /// column -- not the row alone -- decides whose tooltip opens.
    pub span: (u16, u16),
    /// The full text the row had to clip.
    pub text: String,
}

pub struct SidebarPane {
    /// Rows carrying a clipped title, each with the columns it spans, for the
    /// hover tip: the row itself shows `fit(...)`'s clipped title.
    pub hover_rows: Vec<HoverRow>,
    /// Files this Session's tools touched, with lines added and removed.
    pub changes: Option<(usize, u64, u64)>,
    /// The launch policy in force, when it is not the default one.
    pub mode: Option<String>,
    theme: Theme,
    session: Option<SessionSummary>,
    usage: Option<crate::status::UsageSummary>,
    usage_hourly: Option<crate::status::HourlyUsage>,
    /// The subscription meters behind the stored credentials: what is left of
    /// the plan, as opposed to what this Session already spent.
    quota: Option<crate::status::PlanQuota>,
    /// The provider the window answers through, from the status strip's
    /// serving facts. The billing slot asks it whether the next request draws
    /// from a subscription or is paid per use.
    provider: Option<String>,
    /// The durable Goal, painted above the checklist and never mixed into it.
    goal: Option<crate::session::GoalView>,
    /// The pending plan: how the Session means to get there. Its own section,
    /// because the checklist is what changes every turn and a plan is not.
    plan: Option<crate::session::PlanView>,
    todos: Vec<crate::session::TodoView>,
    /// The Session's delegated children, refreshed while any is working. The
    /// usage totals only count a delegation after the fact; these rows are what
    /// say which child is still running and for how long.
    subagents: Vec<crate::event::SubagentRow>,
    /// The chord that hides this column, resolved from the live keymap. Pinned
    /// to the column's last row so a long checklist cannot scroll it away.
    chord: Option<String>,
    /// The chrome language this column paints its headers and row labels in.
    /// `/lang` swaps it live.
    lang: Lang,
    /// How many rows above its own last one the chord hint sits.
    ///
    /// Zero puts it on the last row, which is where a plain terminal wants it:
    /// the facts row is painted there, so nothing collides. An embedded host
    /// takes that row for itself and hands this column the window's whole
    /// height, so the composer's box also ends on the last row — a hint on that
    /// row had the box's bottom edge drawn through the middle of its glyphs.
    /// One row up keeps the chord legible with its own rule below it.
    hint_offset: u16,
}

impl Pane for SidebarPane {
    fn render(&mut self, frame: &mut Frame, area: Rect) {
        let palette = self.theme.palette;
        // A single hairline, the way the TypeScript layout separates this column
        // from the transcript: no frame around it, but the edge is visible.
        let outer = area;
        // The whole column carries the page background, the rule included. A
        // `Block` only writes its border cells and a `Paragraph` only its own
        // area, so painting the rule on its own left the indent and the rows
        // past the last line at the terminal's default colour — a strip beside
        // the divider that did not match the page on either side of it.
        let edge = Block::new()
            .borders(Borders::LEFT)
            .border_style(Style::new().fg(palette.border).bg(palette.background))
            .style(Style::new().bg(palette.background))
            .padding(ratatui::widgets::Padding::left(2));
        let inner = edge.inner(outer);
        // Fill the column first, then draw the rule over it: `Block` writes
        // only its border cells and `Paragraph` only its own area, so without
        // the fill the indent, the rows past the last line, and the rule's own
        // cell stay at the terminal's default colour — a strip beside the
        // divider that matched the page on neither side.
        frame.render_widget(
            Block::new().style(Style::new().bg(palette.background)),
            outer,
        );
        frame.render_widget(edge, outer);
        // `paddingLeft={2}` comes from the block above, so the text never
        // touches the rule and the indent carries the page colour with it.
        let area = inner;
        // Hover tips track this pass's rows only: a tip left over from the
        // previous frame must not answer for a row this render never painted.
        self.hover_rows.clear();
        // The column never wraps, so a title or path longer than it is cut with
        // an ellipsis instead of pushing the rest of the column down.
        let text_width = area.width as usize;
        // The column paints for the window rather than the Session: the 24H
        // strip and the quota meters are workspace facts the landing shows
        // before the first prompt, and the session-scoped blocks carry their
        // own empty states until a run fills them in.
        let mut lines: Vec<Line<'static>> = Vec::new();
        {
            // The workspace strip opens the billed-usage section: a "Context"
            // banner above it read as two stacked headers for one block of
            // numbers, and the strip already says what the rows below explain.
            let (hourly, hourly_hover) =
                hourly_lines(self.usage_hourly.as_ref(), text_width, self.lang, &palette);
            let hourly_base = lines.len();
            lines.extend(hourly);
            for (offset, text) in hourly_hover {
                self.hover_rows.push(HoverRow {
                    row: inner.y + (hourly_base + offset) as u16,
                    span: (inner.x, inner.x + inner.width.saturating_sub(1)),
                    text,
                });
            }
            // The billing slot answers one question: how the next request is
            // charged. A subscription counts down its plan windows; a provider
            // paid per use reports what it has spent and what prompt caching
            // kept off the bill.
            let billing = billing_lines(
                self.usage_hourly.as_ref(),
                self.quota.as_ref(),
                self.provider.as_deref(),
                self.lang,
                &palette,
                text_width,
            );
            if !billing.is_empty() {
                lines.push(Line::default());
                lines.extend(billing);
            }
            // The rows below are a different scope from the workspace strip
            // above: they are what this Session was billed, not what the
            // workspace spent, so they carry their own "WHAT · scope" header
            // instead of reading as the tail of the Last 24h group.
            lines.push(Line::default());
            lines.push(section_header(
                self.lang.t("session.usage"),
                palette.syntax.string,
            ));
            match &self.usage {
                None => lines.push(Line::from(Span::styled(
                    format!("  {}", self.lang.t("usage.none_yet")),
                    Style::new().fg(palette.text_muted),
                ))),
                Some(usage) => {
                    // Every model that served a turn gets its own row: a
                    // session that switched models must not keep painting only
                    // the first one.
                    for lineage in &usage.lineage {
                        hoverable_line(
                            &mut self.hover_rows,
                            inner,
                            &mut lines,
                            lineage.clone(),
                            Style::new().fg(palette.text),
                            text_width,
                        );
                    }
                    // How full the live context is: the input ceiling the last
                    // turn planned against and the occupancy it planned for.
                    // This is a different read from the billed tokens below —
                    // those are what was paid for, this is what still fits — so
                    // it leads, and a nearly full ceiling paints the warning
                    // colour. The percentage comes from one shared helper so
                    // every surface agrees and never prints more than 100%.
                    if let (Some(window), Some(tokens)) =
                        (usage.context_window, usage.context_tokens)
                    {
                        let percent = crate::status::context_percent(window, tokens);
                        // The row names the conversation the model can still see
                        // rather than making the reader learn "ctx", and it sits
                        // in the same label column as the figures below it.
                        grid_row(
                            &mut self.hover_rows,
                            inner,
                            &mut lines,
                            self.lang.t("context"),
                            &self.lang.tf(
                                "context.value",
                                &[
                                    &crate::status::compact_tokens(tokens),
                                    &crate::status::compact_tokens(window),
                                    &percent.to_string(),
                                ],
                            ),
                            Style::new().fg(if percent >= 80 {
                                palette.warning
                            } else {
                                palette.text_muted
                            }),
                            &palette,
                        );
                        // The figures state the fraction; the bar beside them
                        // answers "how close is compaction" without arithmetic.
                        // It rides the same row so the column keeps its height,
                        // and it takes only the room the figures left. The
                        // filled share and the empty rest get separate ink: one
                        // colour for both painted a solid block whatever the
                        // figure said, which is the opposite of a gauge.
                        if let Some(line) = lines.last_mut() {
                            let used = line.width();
                            let room = text_width.saturating_sub(used + 2);
                            if room >= CONTEXT_BAR_MIN {
                                let (filled, cells) = context_bar(tokens, window, room);
                                if cells > 0 {
                                    line.spans.push(Span::styled("  ", Style::new()));
                                    line.spans.push(Span::styled(
                                        CONTEXT_BAR_GLYPH.to_string().repeat(filled),
                                        Style::new().fg(if percent >= 80 {
                                            palette.warning
                                        } else {
                                            palette.accent
                                        }),
                                    ));
                                    line.spans.push(Span::styled(
                                        CONTEXT_BAR_EMPTY.to_string().repeat(cells - filled),
                                        Style::new().fg(palette.element),
                                    ));
                                }
                            }
                        }
                        if let Some(row) = self.hover_rows.last_mut() {
                            row.text = self.lang.tf(
                                "context.detail",
                                &[
                                    &crate::status::compact_tokens(tokens),
                                    &crate::status::compact_tokens(window),
                                    &percent.to_string(),
                                ],
                            );
                        }
                    }
                    grid_pair(
                        &mut self.hover_rows,
                        inner,
                        &mut lines,
                        (
                            self.lang.t("in"),
                            crate::status::compact_tokens(usage.input_tokens),
                        ),
                        (
                            self.lang.t("out"),
                            crate::status::compact_tokens(usage.output_tokens),
                        ),
                        Style::new().fg(palette.text_muted),
                        text_width,
                    );
                    grid_pair(
                        &mut self.hover_rows,
                        inner,
                        &mut lines,
                        (
                            self.lang.t("cache"),
                            crate::status::compact_tokens(usage.cache_read_tokens),
                        ),
                        (self.lang.t("turns"), usage.turns.to_string()),
                        Style::new().fg(palette.text_muted),
                        text_width,
                    );
                    // The hit share says how warm the route was; this line says
                    // how much of the prompt was billed again and why.
                    if usage.cache_misses.turns > 0 {
                        let why = match usage.cache_misses.last_cause.as_deref() {
                            Some("rebuild") => self.lang.t("cache.rebuild"),
                            Some("cold") => self.lang.t("cache.cold"),
                            Some("prefix-change") => self.lang.t("cache.prefix_change"),
                            _ => self.lang.t("cache.miss"),
                        };
                        lines.push(Line::from(vec![
                            Span::styled(
                                format!("{} ", self.lang.t("cache.miss")),
                                Style::new().fg(palette.warning),
                            ),
                            Span::styled(
                                format!(
                                    "{} · {} · {}",
                                    usage.cache_misses.turns,
                                    crate::status::compact_tokens(usage.cache_misses.tokens),
                                    why
                                ),
                                Style::new().fg(palette.text_muted),
                            ),
                        ]));
                    }
                    // A retry is billed work: saying "1 turn" while three
                    // attempts were made hides where the money went. A
                    // subagent bills on its own Session, so a parent screen
                    // that only shows its own tokens understates the cost.
                    let detailed = usage.subagent_sessions > 0
                        || usage.hook_calls > 0
                        || usage.approvals + usage.answers + usage.rejections + usage.cancels > 0
                        || usage.input_edits > 0
                        || usage.auxiliary_calls > 0
                        || usage.tool_input_errors > 0
                        || usage.replayed_turns > 0
                        || usage.failed_attempts > 0;
                    if detailed {
                        // Every other header in the column opens after a blank
                        // row; this one sat glued to the figures above and read
                        // as one more data line.
                        lines.push(Line::default());
                        lines.push(section_header(
                            self.lang.t("activity"),
                            palette.syntax.function,
                        ));
                    }
                    // The rows read abnormal-first: what went wrong (retries,
                    // rework) before what it cost in supervision and spend,
                    // time last. Order carries that priority when colour
                    // cannot, so a monochrome terminal loses no hierarchy. A
                    // row lists only the parts that carry a count: a zero says
                    // nothing the absence of the part does not.
                    if usage.replayed_turns > 0 || usage.failed_attempts > 0 {
                        let mut parts = Vec::new();
                        if usage.replayed_turns > 0 {
                            parts.push(
                                self.lang
                                    .tf("activity.retried", &[&usage.replayed_turns.to_string()]),
                            );
                        }
                        if usage.failed_attempts > 0 {
                            parts.push(self.lang.tf(
                                "activity.failed_attempt",
                                &[
                                    &usage.failed_attempts.to_string(),
                                    plural(usage.failed_attempts),
                                ],
                            ));
                        }
                        // The engine reports the attempt count beside the two
                        // counters above, and it can be zero while a replay or
                        // a failure is recorded: the row then read
                        // `retried 7 · 0 attempts`, a zero describing nothing
                        // (see the comment on the row). State it only when it
                        // carries a count of its own.
                        if usage.attempts > 0 {
                            parts.push(self.lang.tf(
                                "activity.attempt",
                                &[&usage.attempts.to_string(), plural(usage.attempts)],
                            ));
                        }
                        hoverable_line(
                            &mut self.hover_rows,
                            inner,
                            &mut lines,
                            parts.join(" · "),
                            Style::new().fg(palette.warning),
                            text_width,
                        );
                    }
                    if usage.tool_input_errors > 0 {
                        hoverable_line(
                            &mut self.hover_rows,
                            inner,
                            &mut lines,
                            self.lang.tf(
                                "activity.rework",
                                &[
                                    &usage.tool_input_errors.to_string(),
                                    plural(usage.tool_input_errors),
                                ],
                            ),
                            Style::new().fg(palette.warning),
                            text_width,
                        );
                    }
                    // What a person decided over this Session, including the
                    // drafts they rewrote: the headline count, then only the
                    // kinds that happened. These are history, not a queue —
                    // "needs you" read as a pending request with nothing to
                    // answer. The gate admits the row for edits alone, so an
                    // edits-only Session still reads "decisions 2 edits".
                    let decisions =
                        usage.approvals + usage.answers + usage.rejections + usage.cancels;
                    if decisions > 0 || usage.input_edits > 0 {
                        let mut parts = Vec::new();
                        if usage.approvals > 0 {
                            parts.push(usage.approvals.to_string());
                        }
                        if usage.answers > 0 {
                            parts.push(self.lang.tf(
                                "activity.answer",
                                &[&usage.answers.to_string(), plural(usage.answers)],
                            ));
                        }
                        if usage.rejections > 0 {
                            parts.push(self.lang.tf(
                                "activity.rejection",
                                &[&usage.rejections.to_string(), plural(usage.rejections)],
                            ));
                        }
                        if usage.cancels > 0 {
                            parts.push(self.lang.tf(
                                "activity.cancel",
                                &[&usage.cancels.to_string(), plural(usage.cancels)],
                            ));
                        }
                        if usage.input_edits > 0 {
                            parts.push(self.lang.tf(
                                "activity.edit",
                                &[&usage.input_edits.to_string(), plural(usage.input_edits)],
                            ));
                        }
                        hoverable_line(
                            &mut self.hover_rows,
                            inner,
                            &mut lines,
                            self.lang.tf("activity.decisions", &[&parts.join(" · ")]),
                            Style::new().fg(palette.text_muted),
                            text_width,
                        );
                    }
                    if usage.subagent_sessions > 0 {
                        // A child's retries are its own billed attempts. When
                        // they outnumber its settled turns, say so rather than
                        // reporting the child at the price of one turn; when
                        // they match, the suffix would repeat the turn count in
                        // other words.
                        let retried = if usage.subagent_attempts > usage.subagent_turns {
                            self.lang.tf(
                                "activity.subagent_attempts",
                                &[
                                    &usage.subagent_attempts.to_string(),
                                    plural(usage.subagent_attempts),
                                ],
                            )
                        } else {
                            String::new()
                        };
                        hoverable_line(
                            &mut self.hover_rows,
                            inner,
                            &mut lines,
                            self.lang.tf(
                                "activity.subagents",
                                &[
                                    &usage.subagent_sessions.to_string(),
                                    &usage.subagent_turns.to_string(),
                                    plural(usage.subagent_turns),
                                    &crate::status::compact_tokens(usage.subagent_input_tokens),
                                    &retried,
                                ],
                            ),
                            Style::new().fg(palette.text_muted),
                            text_width,
                        );
                    }
                    // Compaction runs as an auxiliary role, so its spend is
                    // real and absent from every main-model line above.
                    if usage.auxiliary_calls > 0 {
                        hoverable_line(
                            &mut self.hover_rows,
                            inner,
                            &mut lines,
                            self.lang.tf(
                                "activity.auxiliary",
                                &[
                                    &usage.auxiliary_calls.to_string(),
                                    plural(usage.auxiliary_calls),
                                    &crate::status::compact_tokens(usage.auxiliary_input_tokens),
                                    &crate::status::compact_tokens(usage.auxiliary_output_tokens),
                                ],
                            ),
                            Style::new().fg(palette.text_muted),
                            text_width,
                        );
                    }
                    // A hook is a process the Session waited on before a tool
                    // could run: its time is cost too, and a failure is not a
                    // quiet detail.
                    if usage.hook_calls > 0 {
                        let failed = if usage.hook_failed > 0 {
                            self.lang
                                .tf("activity.hooks_failed", &[&usage.hook_failed.to_string()])
                        } else {
                            String::new()
                        };
                        hoverable_line(
                            &mut self.hover_rows,
                            inner,
                            &mut lines,
                            self.lang.tf(
                                "activity.hooks",
                                &[
                                    &usage.hook_calls.to_string(),
                                    &usage.hook_ms.to_string(),
                                    &failed,
                                ],
                            ),
                            Style::new().fg(palette.text_muted),
                            text_width,
                        );
                    }
                }
            }
            // Delegated children are Sessions of their own: the usage totals
            // only count their spend after the fact, so this list is what says
            // which child is still working and how long it has been at it.
            if !self.subagents.is_empty() {
                let running = self.subagents.iter().filter(|row| row.busy).count();
                let width = inner.width.saturating_sub(2);
                lines.push(Line::default());
                lines.push(section_header(
                    &match running {
                        0 => self
                            .lang
                            .tf("subagents.title", &[&self.subagents.len().to_string()]),
                        _ => self.lang.tf("subagents.running", &[&running.to_string()]),
                    },
                    palette.syntax.function,
                ));
                let now = crate::pane::now_ms();
                for row in &self.subagents {
                    let name: String = row.id.chars().take(12).collect();
                    let mut facts = Vec::new();
                    match row.busy {
                        true => {
                            if let Some(started) = row.started_at_ms {
                                facts.push(duration_ms(now.saturating_sub(started)));
                            }
                        }
                        false => facts.push(self.lang.t("subagents.idle").to_string()),
                    }
                    if row.messages > 0 {
                        facts.push(self.lang.tf(
                            "subagents.messages",
                            &[&row.messages.to_string(), plural(row.messages)],
                        ));
                    }
                    lines.push(Line::from(Span::styled(
                        clip_cells(&format!("{name} · {}", facts.join(" · ")), 0, width),
                        Style::new().fg(match row.busy {
                            true => palette.text,
                            false => palette.text_muted,
                        }),
                    )));
                    if !row.title.is_empty() {
                        lines.push(Line::from(Span::styled(
                            clip_cells(&row.title, 0, width),
                            Style::new().fg(palette.text_muted),
                        )));
                    }
                }
            }
            // What this Session did to the checkout is one block, not two
            // one-line headers: a header with no rows under it reads as a
            // section that failed to load.
            if self.mode.is_some() || self.changes.is_some() {
                lines.push(Line::default());
                lines.push(section_header(
                    self.lang.t("working_tree"),
                    palette.syntax.kind,
                ));
                if let Some(mode) = &self.mode {
                    grid_row(
                        &mut self.hover_rows,
                        inner,
                        &mut lines,
                        self.lang.t("mode"),
                        mode,
                        Style::new().fg(palette.warning),
                        &palette,
                    );
                }
                if let Some((files, added, removed)) = self.changes {
                    let noun = if files == 1 { "file" } else { "files" };
                    grid_row(
                        &mut self.hover_rows,
                        inner,
                        &mut lines,
                        self.lang.t("changes"),
                        &self.lang.tf(
                            "changes.row",
                            &[
                                &files.to_string(),
                                noun,
                                &added.to_string(),
                                &removed.to_string(),
                            ],
                        ),
                        Style::new().fg(palette.text_muted),
                        &palette,
                    );
                }
            }
            if let Some(goal) = &self.goal {
                // The state word is the one thing here that can need the
                // operator, so it keeps colour only when it does.
                let state_key = goal_state(goal, &self.todos);
                let goal_style = match state_key {
                    Some("goal.state.blocked" | "goal.state.waiting") => {
                        Style::new().fg(palette.warning)
                    }
                    Some("goal.state.done") => Style::new().fg(palette.success),
                    _ => Style::new().fg(palette.text_muted),
                };
                lines.push(Line::default());
                lines.push(Line::from(vec![
                    Span::styled(
                        format!("{} · ", self.lang.t("goal.title")),
                        Style::new()
                            .fg(palette.text_muted)
                            .add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(
                        state_key
                            .map(|key| self.lang.t(key))
                            .unwrap_or(goal.status.as_str())
                            .to_string(),
                        goal_style.add_modifier(Modifier::BOLD),
                    ),
                ]));
                lines.push(Line::from(Span::styled(
                    format!(
                        "  {}",
                        clip_cells(&goal.objective, 0, text_width.saturating_sub(2) as u16)
                    ),
                    Style::new().fg(palette.text),
                )));
                if let Some(budget) = &goal.budget {
                    grid_row(
                        &mut self.hover_rows,
                        inner,
                        &mut lines,
                        self.lang.t("goal.budget"),
                        budget,
                        Style::new().fg(palette.text_muted),
                        &palette,
                    );
                }
            }
            if let Some(plan) = &self.plan {
                // A plan is a promise, not a result: the approved word is the
                // only one that earns colour, and the rows stay plain.
                let plan_style = match plan.status.as_str() {
                    "approved" => Style::new().fg(palette.success),
                    _ => Style::new().fg(palette.text_muted),
                };
                lines.push(Line::default());
                let status_key = match plan.status.as_str() {
                    "approved" => Some("plan.status.approved"),
                    "pending" => Some("plan.status.pending"),
                    "superseded" => Some("plan.status.superseded"),
                    _ => None,
                };
                lines.push(Line::from(vec![
                    Span::styled(
                        format!("{} · ", self.lang.t("plan.title")),
                        Style::new()
                            .fg(palette.text_muted)
                            .add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(
                        status_key
                            .map(|key| self.lang.t(key))
                            .unwrap_or(plan.status.as_str())
                            .to_string(),
                        plan_style.add_modifier(Modifier::BOLD),
                    ),
                ]));
                lines.push(Line::from(Span::styled(
                    format!(
                        "  {}",
                        clip_cells(&plan.summary, 0, text_width.saturating_sub(2) as u16)
                    ),
                    Style::new().fg(palette.text),
                )));
                if plan.steps > 0 {
                    grid_row(
                        &mut self.hover_rows,
                        inner,
                        &mut lines,
                        self.lang.t("plan.steps"),
                        &format!("{}", plan.steps),
                        Style::new().fg(palette.text_muted),
                        &palette,
                    );
                }
            }
            // Exactly one blank row opens each section, wherever it sits in
            // the column, so the gaps alone tell the reader where a block
            // begins.
            lines.push(Line::default());
            let done = self
                .todos
                .iter()
                .filter(|todo| todo.status == "completed")
                .count();
            let waiting = self
                .todos
                .iter()
                .filter(|todo| todo.status == "waiting")
                .count();
            let blocked = self
                .todos
                .iter()
                .filter(|todo| todo.status == "blocked")
                .count();
            // A list whose items are all completed is history, not the work in
            // front of the Session. "TODO 5/5" beside a new instruction read
            // as current progress; the header says what it is, until the next
            // list replaces it. Held items stay in this panel rather than in
            // the composer, so the header carries their count.
            let header = match (done, self.todos.len()) {
                (0, len) => self.lang.tf("todo.zero", &[&len.to_string()]),
                (done, len) if done == len => self
                    .lang
                    .tf("todo.done", &[&done.to_string(), &len.to_string()]),
                (done, len) => self
                    .lang
                    .tf("todo.progress", &[&done.to_string(), &len.to_string()]),
            };
            let held = [(waiting, "todo.waiting"), (blocked, "todo.blocked")]
                .into_iter()
                .filter(|(count, _)| *count > 0)
                .map(|(count, key)| self.lang.tf(key, &[&count.to_string()]))
                .collect::<Vec<_>>();
            let header = if held.is_empty() {
                header
            } else {
                format!("{header} · {}", held.join(" · "))
            };
            lines.push(section_header(&header, palette.syntax.number));
            if self.todos.is_empty() {
                lines.push(Line::from(Span::styled(
                    format!("  {}", self.lang.t("todo.empty")),
                    Style::new().fg(palette.text_muted),
                )));
            }
            let width = area.width.saturating_sub(6) as usize;
            for todo in &self.todos {
                // The same bracket glyphs the transcript's todowrite row paints,
                // so a task reads identically in both columns.
                let glyph = match todo.status.as_str() {
                    "completed" => "✓",
                    "in_progress" => "•",
                    "cancelled" => "×",
                    "waiting" => "…",
                    "blocked" => "!",
                    _ => " ",
                };
                let color = if todo.status == "in_progress" {
                    palette.warning
                } else {
                    palette.text_muted
                };
                let text = fit(&todo.content, width);
                // The row shows the clipped title; the hover tip has to carry
                // the text the clip removed.
                self.hover_rows.push(HoverRow {
                    row: inner.y + lines.len() as u16,
                    span: (inner.x, inner.x + inner.width.saturating_sub(1)),
                    text: todo.content.clone(),
                });
                lines.push(Line::from(Span::styled(
                    format!("  [{glyph}] {text}"),
                    Style::new().fg(color),
                )));
            }
        }
        // No wrapping: a long title or todo would otherwise split into several
        // rows, pushing the rest of the column off the screen and reading as one
        // character per line for CJK.
        // One background for the whole window. A panel tone behind this column
        // read as a stripe against the transcript's page, and the hairline
        // already separates the two columns — a second, near-identical dark
        // shade drew attention to the boundary instead of the content.
        //
        // The paragraph paints over `outer`, not over the inset `area`: `Block`
        // writes only its border cells, so a paragraph confined to `area` would
        // leave the indent and every row past the last line in the terminal's
        // own default colour — a block of reset background hugging the rule on
        // one side while the transcript beside it was the page colour.
        let pad = area.x - inner.x;
        // The column names its own way out, on its last row rather than after
        // the checklist: a long todo list would otherwise push the one line
        // that explains how to hide the column off the screen, and a chord
        // nobody is shown is a chord nobody presses.
        let hint = self
            .chord
            .as_ref()
            .filter(|_| inner.height > 3 + self.hint_offset)
            .map(|chord| {
                Line::from(vec![
                    Span::styled(chord.clone(), Style::new().fg(palette.text)),
                    Span::styled(
                        format!("  {}", self.lang.t("footer.hide_sidebar")),
                        Style::new().fg(palette.text_muted),
                    ),
                ])
            });
        let content = match hint {
            // One blank row keeps the data above the hint from touching it,
            // plus whatever the hint was lifted by.
            Some(_) => Rect {
                height: inner.height - 2 - self.hint_offset,
                ..inner
            },
            None => inner,
        };
        frame.render_widget(
            Paragraph::new(lines)
                .style(Style::new().bg(palette.background))
                .block(Block::new().padding(ratatui::widgets::Padding::left(pad))),
            content,
        );
        if let Some(hint) = hint {
            frame.render_widget(
                Paragraph::new(hint).style(Style::new().bg(palette.background)),
                Rect {
                    y: inner.y + inner.height - 1 - self.hint_offset,
                    height: 1,
                    ..inner
                },
            );
        }
    }
}

/// The tooltip a hovered sidebar row draws: the full text the row clipped,
/// cleared against the page so it reads over the transcript beside it.
impl SidebarPane {
    /// The tip for the row under the pointer, or `None` when the pointer is on
    /// that line but in another column: the transcript paints the same rows, and
    /// hovering it must not open the sidebar's tooltip.
    pub fn hover_tip(&self, column: u16, row: u16) -> Option<&str> {
        self.hover_rows
            .iter()
            .find(|tip| tip.row == row && (tip.span.0..=tip.span.1).contains(&column))
            .map(|tip| tip.text.as_str())
    }
}

pub fn render_hover_tip(frame: &mut Frame, at: (u16, u16), text: &str, theme: &Theme) {
    let area = frame.area();
    let width = (text.chars().count() as u16 + 4).clamp(12, area.width.saturating_sub(2).max(12));
    let height = 3;
    let x = at.0.min(area.width.saturating_sub(width));
    let y =
        at.1.saturating_sub(1)
            .min(area.height.saturating_sub(height));
    let rect = Rect {
        x,
        y,
        width,
        height,
    };
    frame.render_widget(Clear, rect);
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(
            clip_cells(text, 0, width.saturating_sub(2)),
            Style::new().fg(theme.palette.text),
        )))
        .style(Style::new().bg(theme.palette.background))
        .block(Block::bordered().border_style(Style::new().fg(theme.palette.text_muted))),
        rect,
    );
}

/// The tip a hovered table row draws: every cell the row had to clip, labelled
/// with its column, wrapped inside a floating panel. The table itself stays a
/// formatted grid of clipped cells; the whole row is one hover away instead of
/// being folded into the grid.
pub fn render_table_tip(
    frame: &mut Frame,
    at: (u16, u16),
    header: &[String],
    cells: &[String],
    theme: &Theme,
) {
    let area = frame.area();
    let style = Style::new().fg(theme.palette.text);
    let mut composed = Vec::new();
    for (column, cell) in cells.iter().enumerate() {
        let label = header.get(column).map(String::as_str).unwrap_or("").trim();
        let value = cell.trim();
        let text = match label.is_empty() || label == value {
            true => cell.clone(),
            false => format!("{label}: {cell}"),
        };
        if !text.trim().is_empty() {
            composed.push(text);
        }
    }
    if composed.is_empty() {
        return;
    }
    let widest = composed
        .iter()
        .map(|text| UnicodeWidthStr::width(text.as_str()))
        .max()
        .unwrap_or(0);
    let width = (widest as u16 + 4)
        .clamp(20, 80)
        .min(area.width.saturating_sub(2));
    if width < 8 || area.height < 4 {
        return;
    }
    let mut lines = Vec::new();
    for text in &composed {
        let cells: Vec<(char, Style)> = text.trim_end().chars().map(|c| (c, style)).collect();
        lines.extend(wrap_cells(&cells, (width - 2) as usize, &Line::default()));
    }
    if lines.is_empty() {
        return;
    }
    let room = area.height.saturating_sub(2) as usize;
    if lines.len() > room {
        lines.truncate(room.saturating_sub(1));
        lines.push(Line::from(Span::styled(
            "…",
            Style::new().fg(theme.palette.text_muted),
        )));
    }
    let height = (lines.len() as u16 + 2).min(area.height);
    let x = (at.0 + 1).min(area.width.saturating_sub(width));
    let y = if at.1 + 1 + height <= area.height {
        at.1 + 1
    } else {
        at.1.saturating_sub(height)
    };
    let rect = Rect {
        x,
        y,
        width,
        height,
    };
    frame.render_widget(Clear, rect);
    frame.render_widget(
        Paragraph::new(lines)
            .style(
                Style::new()
                    .fg(theme.palette.text)
                    .bg(theme.palette.background),
            )
            .block(Block::bordered().border_style(Style::new().fg(theme.palette.text_muted))),
        rect,
    );
}

/// Draw a modal dialog centered over the current screen. `Clear` hides the
/// page underneath so the dialog never blends with the transcript.
pub fn render_dialog(frame: &mut Frame, area: Rect, dialog: &Dialog, lang: Lang, theme: &Theme) {
    if area.width < 20 || area.height < 5 {
        return;
    }
    let palette = theme.palette;
    let width = ((area.width as u32 * 60 / 100) as u16)
        .clamp(40, 80)
        .min(area.width);
    let height = dialog.height().min(area.height);
    let rect = Rect {
        x: area.x + area.width.saturating_sub(width) / 2,
        y: area.y + area.height.saturating_sub(height) / 2,
        width,
        height,
    };
    frame.render_widget(Clear, rect);
    let block = Block::bordered()
        .title(Span::styled(
            format!(" {} ", lang.try_t(dialog.title()).unwrap_or(dialog.title())),
            Style::new()
                .fg(palette.primary)
                .add_modifier(Modifier::BOLD),
        ))
        .border_style(Style::new().fg(palette.primary))
        .style(Style::new().bg(palette.surface));
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    if inner.width == 0 || inner.height == 0 {
        return;
    }
    if let Dialog::SavedPermissions(saved) = dialog {
        saved.render(frame, inner, theme);
        return;
    }
    // The changes dialog renders its own body: the generic list, palette and
    // input accessors below do not describe a change set, so without this arm
    // the box is drawn with a title and an empty body.
    if let Dialog::WorkspaceChanges(changes) = dialog {
        changes.render(frame, inner, theme);
        return;
    }
    if let Dialog::Message(text) = dialog {
        let lines = text
            .lines
            .iter()
            .map(|line| Line::from(line.clone()))
            .collect::<Vec<_>>();
        frame.render_widget(
            Paragraph::new(lines)
                .style(Style::new().fg(palette.text).bg(palette.surface))
                .wrap(Wrap { trim: false })
                .scroll((text.scroll.min(u16::MAX as usize) as u16, 0)),
            inner,
        );
        return;
    }
    if let Some(list) = dialog.list() {
        render_list(frame, inner, list, lang, theme);
        return;
    }
    if let Some(palette) = dialog.palette() {
        render_palette(frame, inner, palette, theme);
        return;
    }
    if let Some(sign_in) = dialog.sign_in() {
        render_sign_in(frame, inner, sign_in, theme);
        return;
    }
    if let Some(login) = dialog.account_login() {
        render_account_login(frame, inner, login, theme);
        return;
    }
    if let Some((input, label)) = dialog.rename_input() {
        render_rename(frame, inner, input, label, theme);
        return;
    }
    if let Some(confirm) = dialog.confirm() {
        render_confirm(frame, inner, confirm, theme);
    }
}

fn render_list(frame: &mut Frame, area: Rect, list: &ListDialog, lang: Lang, theme: &Theme) {
    let palette = theme.palette;
    let hint_area = Rect {
        y: area.y + area.height - 1,
        height: 1,
        ..area
    };
    // A filterable list carries a type-ahead row, and a Session list arms the
    // same filter through `/`; either way the line shows what has been typed so
    // the reviewer can see why rows disappeared. The dialog decides, so the
    // keyboard and the paint cannot disagree about whether typing filters.
    let filtered = list.shows_filter();
    let filter_area = filtered.then_some(Rect { height: 1, ..area });
    let list_area = Rect {
        y: area.y + if filtered { 1 } else { 0 },
        height: area.height - 1 - if filtered { 1 } else { 0 },
        ..area
    };
    if let Some(filter_area) = filter_area {
        frame.render_widget(
            Paragraph::new(Line::from(vec![
                Span::styled("› ", Style::new().fg(palette.primary)),
                Span::styled(
                    list.filter.text().to_string(),
                    Style::new().fg(palette.text),
                ),
            ])),
            filter_area,
        );
    }
    if list.visible.is_empty() {
        frame.render_widget(
            Paragraph::new(Span::styled(
                if list.rows.is_empty() {
                    "nothing to show"
                } else {
                    "no match"
                },
                Style::new().fg(palette.text_muted),
            )),
            list_area,
        );
    } else {
        let visible = list_area.height as usize;
        let offset = list
            .selected
            .saturating_sub(visible.saturating_sub(1))
            .min(list.visible.len().saturating_sub(visible));
        let lines = list
            .visible
            .iter()
            .enumerate()
            .skip(offset)
            .take(visible)
            .map(|(position, row_index)| {
                let row = &list.rows[*row_index];
                let index = position;
                // A provider header reads as a section label: muted weight, no
                // marker, and no selection band (the cursor never rests on it).
                if row.is_header() {
                    return Line::from(Span::styled(
                        row.label.clone(),
                        Style::new()
                            .fg(palette.secondary)
                            .add_modifier(Modifier::BOLD),
                    ));
                }
                // A read-only list has nothing to select, so it draws no
                // marker and keeps every row in the same weight.
                let read_only = list.kind == ListKind::ReadOnly;
                let selected = !read_only && index == list.selected;
                // The row already in effect — the open Session, the model the
                // Session runs on — is not the cursor and must not look like it:
                // it carries its own bullet and the theme's accent, so "what am
                // I on" is answered by colour before the cursor moves.
                let current =
                    !read_only && !selected && list.current.as_deref() == Some(row.id.as_str());
                let marker = if selected {
                    "▸ "
                } else if current {
                    "● "
                } else if read_only {
                    ""
                } else {
                    "  "
                };
                let style = if selected {
                    Style::new()
                        .fg(palette.primary)
                        .bg(palette.element)
                        .add_modifier(Modifier::BOLD)
                } else if current {
                    Style::new().fg(palette.accent).add_modifier(Modifier::BOLD)
                } else {
                    Style::new().fg(palette.text)
                };
                let label = clip_cells(&row.label, 0, list_area.width.saturating_sub(2));
                let used = label
                    .chars()
                    .map(|c| UnicodeWidthChar::width(c).unwrap_or(0))
                    .sum::<usize>();
                let detail = if row.detail.is_empty() {
                    String::new()
                } else {
                    clip_cells(
                        &format!("   {}", row.detail),
                        0,
                        (list_area.width as usize).saturating_sub(used + 2) as u16,
                    )
                };
                Line::from(vec![
                    Span::styled(format!("{marker}{label}"), style),
                    Span::styled(detail, Style::new().fg(palette.text_muted)),
                ])
            })
            .collect::<Vec<_>>();
        frame.render_widget(Paragraph::new(lines), list_area);
    }
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(
            lang.try_t(list.hint).unwrap_or(list.hint),
            Style::new().fg(palette.text_muted),
        ))),
        hint_area,
    );
}

fn render_palette(frame: &mut Frame, area: Rect, palette: &PaletteDialog, theme: &Theme) {
    let colors = theme.palette;
    let input_area = Rect { height: 1, ..area };
    let list_area = Rect {
        y: area.y + 1,
        height: area.height.saturating_sub(1),
        ..area
    };
    let text = clip_cells(palette.input.text(), 0, input_area.width.saturating_sub(2));
    frame.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled("› ", Style::new().fg(colors.primary)),
            Span::styled(text, Style::new().fg(colors.text)),
        ])),
        input_area,
    );
    let (_, cells) = palette.input.cursor_position();
    if input_area.width > 0 {
        let column = (2 + cells).min(input_area.width as usize - 1) as u16;
        frame.set_cursor_position(Position::new(input_area.x + column, input_area.y));
    }
    if palette.visible.is_empty() {
        frame.render_widget(
            Paragraph::new(Span::styled(
                "no matching command",
                Style::new().fg(colors.text_muted),
            )),
            list_area,
        );
        return;
    }
    let visible = list_area.height as usize;
    let offset = palette
        .selected
        .saturating_sub(visible.saturating_sub(1))
        .min(palette.visible.len().saturating_sub(visible));
    let lines = palette
        .visible
        .iter()
        .enumerate()
        .skip(offset)
        .take(visible)
        .map(|(index, row_index)| {
            let row = &palette.rows[*row_index];
            let selected = index == palette.selected;
            let marker = if selected { "▸ " } else { "  " };
            let style = if selected {
                Style::new().fg(colors.primary).add_modifier(Modifier::BOLD)
            } else {
                Style::new().fg(colors.text)
            };
            let label = clip_cells(&row.label, 0, list_area.width.saturating_sub(2));
            let used = label
                .chars()
                .map(|c| UnicodeWidthChar::width(c).unwrap_or(0))
                .sum::<usize>();
            let detail = if row.detail.is_empty() {
                String::new()
            } else {
                clip_cells(
                    &format!("   {}", row.detail),
                    0,
                    (list_area.width as usize).saturating_sub(used + 2) as u16,
                )
            };
            Line::from(vec![
                Span::styled(format!("{marker}{label}"), style),
                Span::styled(detail, Style::new().fg(colors.text_muted)),
            ])
        })
        .collect::<Vec<_>>();
    frame.render_widget(Paragraph::new(lines), list_area);
}

fn render_rename(
    frame: &mut Frame,
    area: Rect,
    input: &crate::editor::Editor,
    label: &str,
    theme: &Theme,
) {
    let palette = theme.palette;
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(
            label,
            Style::new().fg(palette.text_muted),
        ))),
        Rect { height: 1, ..area },
    );
    let input_area = Rect {
        y: area.y + 1,
        height: 1,
        ..area
    };
    if input_area.width == 0 {
        return;
    }
    let text = clip_cells(input.text(), 0, input_area.width);
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(
            text,
            Style::new().fg(palette.text),
        ))),
        input_area,
    );
    let (_, cells) = input.cursor_position();
    let column = cells.min(input_area.width as usize - 1) as u16;
    frame.set_cursor_position(Position::new(input_area.x + column, input_area.y));
}

/// The key prompt for a provider the engine does not serve yet. The border
/// title cannot carry the provider (it is a static string), so the name stands
/// on the label row beside the input instead.
fn render_sign_in(
    frame: &mut Frame,
    area: Rect,
    sign_in: &crate::dialogs::SignInDialog,
    theme: &Theme,
) {
    use crate::dialogs::SignInField;
    let palette = theme.palette;
    // Two fields when a second key is being added: the label is what tells the
    // accounts apart, so it is asked for first and the key follows it.
    let account = sign_in.account.as_ref();
    let mut row = area.y;
    let mut draw = |frame: &mut Frame, label: &str, text: &str, focused: bool| {
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                label.to_string(),
                Style::new().fg(palette.text_muted),
            ))),
            Rect {
                y: row,
                height: 1,
                ..area
            },
        );
        row += 1;
        let input_area = Rect {
            y: row,
            height: 1,
            ..area
        };
        if input_area.width > 0 {
            frame.render_widget(
                Paragraph::new(Line::from(Span::styled(
                    clip_cells(text, 0, input_area.width),
                    Style::new().fg(match focused {
                        true => palette.text,
                        false => palette.text_muted,
                    }),
                ))),
                input_area,
            );
        }
        row += 2;
        input_area
    };
    let account_area = account.map(|account| {
        let focused = sign_in.field == SignInField::Account;
        draw(
            frame,
            &format!("{}  account", sign_in.name),
            account.text(),
            focused,
        )
    });
    let key_area = draw(
        frame,
        &format!("{}  API key", sign_in.name),
        sign_in.input.text(),
        account.is_none() || sign_in.field == SignInField::Key,
    );
    let hint = match account.is_some() {
        true => "tab switches · enter stores · esc cancels",
        false => "enter stores · esc cancels",
    };
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(
            hint,
            Style::new().fg(palette.text_muted),
        ))),
        Rect {
            y: row.saturating_sub(1),
            height: 1,
            ..area
        },
    );
    let (focused, input_area) = match (account, sign_in.field) {
        (Some(_), SignInField::Account) => (
            account
                .map(|account| account.cursor_position().1)
                .unwrap_or(0),
            account_area.unwrap_or(key_area),
        ),
        _ => (sign_in.input.cursor_position().1, key_area),
    };
    if input_area.width == 0 {
        return;
    }
    let column = focused.min(input_area.width as usize - 1) as u16;
    frame.set_cursor_position(Position::new(input_area.x + column, input_area.y));
}

/// The wait for a provider account login. The page and the code are the whole
/// instruction: the operator finishes on the provider's own site, and this box
/// closes when the background poll stores the credential.
fn render_account_login(
    frame: &mut Frame,
    area: Rect,
    login: &crate::dialogs::AccountLoginDialog,
    theme: &Theme,
) {
    let palette = theme.palette;
    let mut row = area.y;
    let mut draw = |frame: &mut Frame, label: &str, text: &str, accent: bool| {
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                clip_cells(label, 0, area.width),
                Style::new().fg(palette.text_muted),
            ))),
            Rect {
                y: row,
                height: 1,
                ..area
            },
        );
        row += 1;
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                clip_cells(text, 0, area.width),
                Style::new().fg(match accent {
                    true => palette.primary,
                    false => palette.text,
                }),
            ))),
            Rect {
                y: row,
                height: 1,
                ..area
            },
        );
        row += 2;
    };
    draw(
        frame,
        &format!("{}  sign in on the official page", login.name),
        &login.url,
        true,
    );
    draw(frame, "enter this code there", &login.user_code, true);
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(
            "the browser finishes the login · esc cancels",
            Style::new().fg(palette.text_muted),
        ))),
        Rect {
            y: row.saturating_sub(1),
            height: 1,
            ..area
        },
    );
}

fn render_confirm(
    frame: &mut Frame,
    area: Rect,
    confirm: &crate::dialogs::ConfirmDialog,
    theme: &Theme,
) {
    let palette = theme.palette;
    let button_area = Rect {
        y: area.y + area.height - 1,
        height: 1,
        ..area
    };
    let message_area = Rect {
        height: area.height.saturating_sub(2),
        ..area
    };
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(
            confirm.message.clone(),
            Style::new().fg(palette.text),
        )))
        .wrap(Wrap { trim: false }),
        message_area,
    );
    let selected = Style::new()
        .fg(palette.primary)
        .add_modifier(Modifier::BOLD);
    let idle = Style::new().fg(palette.text_muted);
    frame.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled(
                format!("{} cancel   ", if confirm.confirmed { " " } else { "▸" }),
                if confirm.confirmed { idle } else { selected },
            ),
            Span::styled(
                format!(
                    "{} {}",
                    if confirm.confirmed { "▸" } else { " " },
                    confirm.action_label()
                ),
                if confirm.confirmed {
                    Style::new().fg(palette.error).add_modifier(Modifier::BOLD)
                } else {
                    idle
                },
            ),
        ])),
        button_area,
    );
}

/// A blocking engine decision drawn above the composer. Only one request is
/// surfaced at a time; the engine serializes them within a Session.
pub struct Panel {
    pub kind: PanelKind,
}

pub enum PanelKind {
    Approval(ApprovalView),
    Question(QuestionProgress),
}

pub struct QuestionProgress {
    pub view: QuestionView,
    focus: usize,
    cursor: Vec<usize>,
    chosen: Vec<Vec<bool>>,
    /// Set once the answer left this process: the panel stays on screen until
    /// the engine's snapshot settles it, and a second Enter must not answer it
    /// twice.
    submitted: bool,
    /// Accepted custom answers, one per question.
    typed: Vec<Option<String>>,
    /// The custom answer being typed for the focused question.
    typing: Option<String>,
}

const PANEL_ROWS: usize = 12;

/// The extra "type your own answer" row, when the question allows one. It is a
/// single-select affordance: a multi-select question collects labels.
fn custom_row(view: &QuestionView, index: usize) -> Option<usize> {
    let question = &view.questions[index];
    (question.custom && !question.multi_select).then_some(question.options.len())
}

impl Panel {
    pub fn approval(view: ApprovalView) -> Self {
        Self {
            kind: PanelKind::Approval(view),
        }
    }

    pub fn question(view: QuestionView) -> Self {
        let questions = view.questions.len();
        let cursor = vec![0; questions];
        let chosen = view
            .questions
            .iter()
            .map(|question| vec![false; question.options.len()])
            .collect();
        Self {
            kind: PanelKind::Question(QuestionProgress {
                view,
                focus: 0,
                cursor,
                chosen,
                submitted: false,
                typed: vec![None; questions],
                typing: None,
            }),
        }
    }

    /// The engine-side identity of the request being shown.
    pub fn request_id(&self) -> &str {
        match &self.kind {
            PanelKind::Approval(view) => &view.request_id,
            PanelKind::Question(progress) => &progress.view.question_id,
        }
    }

    pub fn approval_view(&self) -> Option<&ApprovalView> {
        match &self.kind {
            PanelKind::Approval(view) => Some(view),
            PanelKind::Question(_) => None,
        }
    }

    pub fn height(&self) -> u16 {
        let rows = match &self.kind {
            PanelKind::Approval(view) => {
                if view.review.is_some() {
                    5
                } else {
                    4
                }
            }
            PanelKind::Question(progress) => {
                progress.view.questions[progress.focus].options.len() + 4
            }
        };
        (rows.min(PANEL_ROWS) + 2) as u16
    }

    pub fn move_cursor(&mut self, delta: i32) {
        let PanelKind::Question(progress) = &mut self.kind else {
            return;
        };
        let focus = progress.focus;
        let question = &progress.view.questions[focus];
        let last = custom_row(&progress.view, focus).unwrap_or(question.options.len() - 1);
        let next = progress.cursor[focus] as i32 + delta;
        progress.cursor[focus] = next.clamp(0, last as i32) as usize;
    }

    /// Toggle the focused option for a multi-select question; a single-select
    /// question just moves the mark.
    pub fn toggle(&mut self) {
        let PanelKind::Question(progress) = &mut self.kind else {
            return;
        };
        let focus = progress.focus;
        let cursor = progress.cursor[focus];
        let multi = progress.view.questions[focus].multi_select;
        if !multi && cursor >= progress.chosen[focus].len() {
            return;
        }
        let chosen = &mut progress.chosen[focus];
        if multi {
            chosen[cursor] = !chosen[cursor];
            return;
        }
        chosen.iter_mut().for_each(|mark| *mark = false);
        chosen[cursor] = true;
    }

    /// Confirm the focused question. Returns the `answer_question` payload once
    /// every question has at least one label, otherwise advances the focus.
    pub fn submit(&mut self) -> Option<serde_json::Value> {
        let PanelKind::Question(progress) = &mut self.kind else {
            return None;
        };
        if progress.submitted {
            return None;
        }
        let focus = progress.focus;
        let cursor = progress.cursor[focus];
        if !progress.view.questions[focus].multi_select {
            progress.chosen[focus]
                .iter_mut()
                .for_each(|mark| *mark = false);
            // The custom row has no mark of its own: its answer is the text.
            if cursor < progress.chosen[focus].len() {
                progress.chosen[focus][cursor] = true;
            }
        }
        let next = progress
            .chosen
            .iter()
            .enumerate()
            .skip(focus + 1)
            .find(|(_, marks)| !marks.iter().any(|mark| *mark))
            .map(|(index, _)| index);
        if let Some(index) = next {
            progress.focus = index;
            return None;
        }
        if progress.chosen.iter().enumerate().any(|(index, marks)| {
            let custom = custom_row(&progress.view, index) == Some(progress.cursor[index]);
            if custom {
                return progress.typed[index].as_deref().is_none_or(str::is_empty);
            }
            !marks.iter().any(|mark| *mark)
        }) {
            progress.focus = focus;
            return None;
        }
        let answers = progress
            .view
            .questions
            .iter()
            .enumerate()
            .zip(&progress.chosen)
            .map(|((index, question), marks)| {
                if custom_row(&progress.view, index) == Some(progress.cursor[index]) {
                    return vec![progress.typed[index].clone().unwrap_or_default()];
                }
                question
                    .options
                    .iter()
                    .zip(marks)
                    .filter(|(_, mark)| **mark)
                    .map(|(option, _)| option.label.clone())
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();
        progress.submitted = true;
        Some(progress.view.answer(answers))
    }

    /// The custom answer being typed, if any. While this is `Some`, characters
    /// belong to the answer instead of the panel's keys.
    pub fn typing(&self) -> Option<&str> {
        match &self.kind {
            PanelKind::Question(progress) => progress.typing.as_deref(),
            _ => None,
        }
    }

    /// Enter on the custom row starts typing; anywhere else it submits.
    pub fn begin_typing(&mut self) -> bool {
        let PanelKind::Question(progress) = &mut self.kind else {
            return false;
        };
        let focus = progress.focus;
        if custom_row(&progress.view, focus) != Some(progress.cursor[focus]) {
            return false;
        }
        progress.typing = Some(String::new());
        true
    }

    pub fn type_char(&mut self, character: char) {
        let PanelKind::Question(progress) = &mut self.kind else {
            return;
        };
        if let Some(buffer) = progress.typing.as_mut() {
            buffer.push(character);
        }
    }

    pub fn backspace_typing(&mut self) {
        let PanelKind::Question(progress) = &mut self.kind else {
            return;
        };
        if let Some(buffer) = progress.typing.as_mut() {
            buffer.pop();
        }
    }

    /// Accept the typed answer into the question it belongs to.
    pub fn accept_typing(&mut self) -> bool {
        let PanelKind::Question(progress) = &mut self.kind else {
            return false;
        };
        let Some(buffer) = progress.typing.take() else {
            return false;
        };
        let focus = progress.focus;
        if buffer.trim().is_empty() {
            return false;
        }
        progress.typed[focus] = Some(buffer);
        true
    }

    pub fn cancel_typing(&mut self) -> bool {
        let PanelKind::Question(progress) = &mut self.kind else {
            return false;
        };
        progress.typing.take().is_some()
    }

    pub fn rejection(&self) -> Option<serde_json::Value> {
        match &self.kind {
            PanelKind::Approval(_) => None,
            PanelKind::Question(progress) => Some(progress.view.rejection()),
        }
    }

    pub fn render(&self, frame: &mut Frame, area: Rect, lang: Lang, theme: &Theme) {
        let palette = theme.palette;
        let title = match &self.kind {
            PanelKind::Approval(_) => lang.t("panel.approval"),
            PanelKind::Question(_) => lang.t("panel.question"),
        };
        let block = Block::bordered()
            .title(Span::styled(title, Style::new().fg(palette.warning)))
            .border_style(Style::new().fg(palette.warning))
            .style(Style::new().bg(palette.background));
        frame.render_widget(
            Paragraph::new(panel_lines(self, lang, theme))
                .block(block)
                .wrap(Wrap { trim: false }),
            area,
        );
    }
}

fn panel_lines(panel: &Panel, lang: Lang, theme: &Theme) -> Vec<Line<'static>> {
    let palette = theme.palette;
    match &panel.kind {
        PanelKind::Approval(view) => {
            let mut lines = vec![
                Line::from(vec![
                    Span::styled(view.tool.clone(), Style::new().fg(palette.secondary)),
                    Span::styled(
                        format!("  {}", compact(&view.resource)),
                        Style::new().fg(palette.text_muted),
                    ),
                ]),
                Line::from(Span::styled(
                    compact(&view.input.to_string()),
                    Style::new().fg(palette.text),
                )),
            ];
            // The reviewer's reading is the difference between "I have to work
            // out whether this is dangerous" and "a machine already checked".
            if let Some(review) = &view.review {
                lines.push(Line::from(vec![
                    Span::styled(
                        format!("{} ", lang.t("panel.review")),
                        Style::new().fg(palette.text_muted),
                    ),
                    Span::styled(
                        format!("{} · {}", review.verdict, review.reason),
                        Style::new().fg(if review.verdict == "safe" {
                            palette.secondary
                        } else {
                            palette.warning
                        }),
                    ),
                ]));
            }
            lines.push(Line::default());
            lines.push(Line::from(Span::styled(
                lang.t("panel.approval_keys"),
                Style::new().fg(palette.text_muted),
            )));
            lines
        }
        PanelKind::Question(progress) => {
            let question = &progress.view.questions[progress.focus];
            let heading = if question.header.is_empty() {
                question.question.clone()
            } else {
                format!("{} · {}", question.header, question.question)
            };
            let mut lines = vec![
                Line::from(Span::styled(heading, Style::new().fg(palette.text))),
                Line::default(),
            ];
            for (index, option) in question.options.iter().enumerate() {
                let marked = progress.chosen[progress.focus][index];
                let focused = index == progress.cursor[progress.focus];
                let glyph = match (question.multi_select, marked, focused) {
                    (true, true, true) => "▸ [x] ",
                    (true, true, false) => "  [x] ",
                    (true, false, true) => "▸ [ ] ",
                    (true, false, false) => "  [ ] ",
                    (false, _, true) => "▸ ",
                    (false, _, false) => "  ",
                };
                lines.push(Line::from(vec![
                    Span::styled(
                        format!("{glyph}{}", option.label),
                        if focused {
                            Style::new()
                                .fg(palette.primary)
                                .add_modifier(Modifier::BOLD)
                        } else {
                            Style::new().fg(palette.text)
                        },
                    ),
                    Span::styled(
                        if option.description.is_empty() {
                            String::new()
                        } else {
                            format!("  {}", compact(&option.description))
                        },
                        Style::new().fg(palette.text_muted),
                    ),
                ]));
            }
            if let Some(index) = custom_row(&progress.view, progress.focus) {
                let focused = progress.cursor[progress.focus] == index;
                let glyph = if focused { "▸ " } else { "  " };
                let written = progress
                    .typing
                    .as_deref()
                    .or(progress.typed[progress.focus].as_deref());
                let detail = match written {
                    Some(text) => format!("{glyph}Type your own answer: {text}"),
                    None => format!("{glyph}Type your own answer"),
                };
                lines.push(Line::from(Span::styled(
                    detail,
                    if focused {
                        Style::new()
                            .fg(palette.primary)
                            .add_modifier(Modifier::BOLD)
                    } else {
                        Style::new().fg(palette.text_muted)
                    },
                )));
            }
            let last = progress.focus + 1 == progress.view.questions.len();
            lines.push(Line::default());
            lines.push(Line::from(Span::styled(
                if question.multi_select {
                    "space toggle · enter continue · esc reject"
                } else if last {
                    "enter submit · esc reject"
                } else {
                    "enter continue · esc reject"
                },
                Style::new().fg(palette.text_muted),
            )));
            lines
        }
    }
}

/// The Goal's state as the sidebar names it.
///
/// The engine's own words cover only part of it: `blocked` already guarantees
/// the evidence names work outside the Session (`state::blocked_on_external_work`
/// refuses the mutation otherwise), and `done` speaks for itself. An active Goal
/// is either working through its checklist or waiting on work only the outside
/// can move, and the checklist says which by leaving nothing runnable behind.
fn goal_state(
    goal: &crate::session::GoalView,
    todos: &[crate::session::TodoView],
) -> Option<&'static str> {
    if goal.status == "blocked" {
        return Some("goal.state.blocked");
    }
    match goal.status.as_str() {
        "active" => {}
        "done" => return Some("goal.state.done"),
        "paused" => return Some("goal.state.paused"),
        _ => return None,
    }
    let open = todos
        .iter()
        .filter(|todo| !matches!(todo.status.as_str(), "completed" | "cancelled"))
        .map(|todo| todo.status.as_str())
        .collect::<Vec<_>>();
    if open
        .iter()
        .all(|status| matches!(*status, "waiting" | "blocked"))
        && !open.is_empty()
    {
        return Some("goal.state.waiting");
    }
    Some("goal.state.working")
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_goal_state_names_the_wait_the_checklist_leaves() {
        let goal = |status: &str| crate::session::GoalView {
            objective: "ship the offset reporting".into(),
            status: status.into(),
            budget: None,
            evidence: None,
        };
        let todo = |status: &str| crate::session::TodoView {
            content: "wire the parser".into(),
            status: status.into(),
        };
        // An empty checklist and runnable work both mean the Session is still
        // moving; only a checklist that leaves nothing runnable is a wait.
        assert_eq!(
            super::goal_state(&goal("active"), &[]),
            Some("goal.state.working")
        );
        assert_eq!(
            super::goal_state(&goal("active"), &[todo("completed"), todo("pending")]),
            Some("goal.state.working")
        );
        assert_eq!(
            super::goal_state(&goal("active"), &[todo("completed"), todo("waiting")]),
            Some("goal.state.waiting")
        );
        assert_eq!(
            super::goal_state(&goal("active"), &[todo("blocked")]),
            Some("goal.state.waiting")
        );
        // The engine refuses a blocked Goal whose evidence names nothing
        // outside the Session, so the qualifier is the engine's own reading.
        assert_eq!(
            super::goal_state(&goal("blocked"), &[]),
            Some("goal.state.blocked")
        );
        assert_eq!(
            super::goal_state(&goal("done"), &[]),
            Some("goal.state.done")
        );
    }

    #[test]
    fn the_plan_block_paints_windows_and_skips_an_empty_answer() {
        let palette = home_theme().palette;
        assert!(super::quota_lines(
            Some(&crate::status::PlanQuota::default()),
            Lang::En,
            &palette,
            42,
        )
        .is_empty());
        let quota = crate::status::PlanQuota::from_value(&serde_json::json!({
            "providers": [
                {"provider":"zhipuai-coding-plan","label":"default","plan":"lite","windows":[
                    {"id":"5h","label":"credits · 5 Hours","unit":"credits","used":1438.0,"limit":12000.0,"percent":11.9,"status":"ok","resets_at_ms":null},
                    {"id":"7d","label":"credits · Weekly","unit":"credits","used":10667.0,"limit":12000.0,"percent":88.9,"status":"warning","resets_at_ms":null}
                ]},
                {"provider":"opencode-go","label":"dtee","plan":"","windows":[
                    {"id":"5h","label":"5 Hour","unit":"percent","used":0.0,"limit":100.0,"percent":0.0,"status":"ok","resets_at_ms":null}
                ]}
            ]
        }));
        let text = super::quota_lines(Some(&quota), Lang::En, &palette, 42)
            .iter()
            .map(|line| {
                line.spans
                    .iter()
                    .map(|span| span.content.as_ref())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n");
        assert!(text.contains("PLAN · QUOTA"), "{text}");
        assert!(text.contains("zhipuai-coding-plan lite"), "{text}");
        assert!(text.contains("opencode-go · dtee"), "{text}");
        assert!(text.contains(" 12%"), "{text}");
        assert!(text.contains(" 89%"), "{text}");
        assert!(text.contains('█') && text.contains('░'), "{text}");
        assert!(text.contains("1438/12000"), "{text}");
        assert!(text.contains("10667/12000"), "{text}");
        // One row per window: the amount sits beside the bar, not below it.
        assert_eq!(
            text.lines()
                .filter(|line| line.contains('█') || line.contains('░'))
                .count(),
            3,
            "{text}"
        );
    }

    /// The billing slot follows the provider the window answers through: a
    /// subscription keeps its quota rows, a provider paid per use reports
    /// spend and the cache saving in its own currency, and a provider whose
    /// turns a gateway billed itself shows no saving it cannot know.
    #[test]
    fn the_billing_slot_switches_between_quota_and_paid_use() {
        let palette = home_theme().palette;
        let quota = crate::status::PlanQuota::from_value(&serde_json::json!({
            "providers": [{"provider":"zhipuai-coding-plan","plan":"lite","windows":[
                {"id":"5h","label":"credits · 5 Hours","unit":"credits","used":1438.0,"limit":12000.0,"percent":11.9,"status":"ok"}
            ]}]
        }));
        let usage = crate::status::HourlyUsage::from_value(&serde_json::json!({
            "providers": [
                {"provider":"deepseek","currency":"cny","cost_micros":12_345_000,"saved_micros":8_210_000,"rated_turns":3},
                {"provider":"opencode-go","currency":"usd","cost_micros":500_000,"saved_micros":0,"rated_turns":0}
            ]
        }));
        let text = |lines: Vec<Line<'static>>| {
            lines
                .iter()
                .map(|line| {
                    line.spans
                        .iter()
                        .map(|span| span.content.as_ref())
                        .collect::<String>()
                })
                .collect::<Vec<_>>()
                .join("\n")
        };
        let plan = text(super::billing_lines(
            Some(&usage),
            Some(&quota),
            Some("zhipuai-coding-plan · coding-plan"),
            Lang::En,
            &palette,
            42,
        ));
        assert!(plan.contains("PLAN · QUOTA"), "{plan}");
        assert!(!plan.contains("24H · COST"), "{plan}");

        let paid = text(super::billing_lines(
            Some(&usage),
            Some(&quota),
            Some("deepseek · deepseek · openai"),
            Lang::En,
            &palette,
            42,
        ));
        assert!(paid.contains("24H · COST"), "{paid}");
        assert!(!paid.contains("PLAN · QUOTA"), "{paid}");
        assert!(paid.contains("¥12.345"), "{paid}");
        assert!(paid.contains("¥8.210"), "{paid}");

        // A gateway-reported charge has no rates, so the saving row stays out
        // instead of claiming caching saved nothing.
        let unknown = text(super::billing_lines(
            Some(&usage),
            Some(&quota),
            Some("opencode-go"),
            Lang::En,
            &palette,
            42,
        ));
        assert!(unknown.contains("$0.500"), "{unknown}");
        assert!(!unknown.contains("saved"), "{unknown}");

        // No provider selected yet: the stored meters are all there is.
        let landing = text(super::billing_lines(
            None,
            Some(&quota),
            None,
            Lang::En,
            &palette,
            42,
        ));
        assert!(landing.contains("PLAN · QUOTA"), "{landing}");
    }

    #[test]
    fn animations_off_keep_the_landing_screen_still() {
        let theme = crate::theme::Theme {
            name: crate::theme::DEFAULT_THEME.to_string(),
            palette: crate::theme::builtin(
                crate::theme::DEFAULT_THEME,
                crate::theme::ThemeMode::Dark,
            )
            .expect("theme"),
        };
        let mut home = Home::new(theme);
        assert!(
            home.shimmering(),
            "a colour terminal with fresh input shimmers"
        );
        home.set_animated(false);
        assert!(!home.shimmering(), "animations off holds the banner still");
    }

    #[test]
    fn wide_characters_never_overflow_the_width_and_keep_every_character() {
        // A CJK paragraph mixes full-width text with a narrow phrase, so a naive
        // split overflows the viewport or drops cells where the boundary lands
        // inside a wide character.
        let line =
            "两项属于 P1，等 P0 合并后我单独开 PR。另外这轮真实账本验证有两个发现已记进后续待办";
        let cells = line
            .chars()
            .map(|character| (character, ratatui::style::Style::new()))
            .collect::<Vec<_>>();
        for width in 2..=40 {
            let chunks = super::chunk_cells(&cells, width);
            for chunk in &chunks {
                assert!(
                    super::cells_width(chunk) <= width,
                    "width {width} overflowed the viewport"
                );
            }
            let joined = chunks
                .iter()
                .flat_map(|chunk| chunk.iter().map(|(character, _)| *character))
                .collect::<String>();
            assert_eq!(
                joined, line,
                "width {width} lost, duplicated or reordered cells"
            );
        }
    }

    #[test]
    fn a_scrolled_back_viewport_names_the_question_it_belongs_to() {
        let workspace = std::path::Path::new("/tmp/pane-test");
        let mut shell = Shell::new(workspace, home_theme());
        let transcript = Transcript {
            entries: vec![
                Entry::User {
                    text: "first question about the parser".into(),
                    seq: 1,
                },
                Entry::Assistant {
                    agent: None,
                    model: None,
                    parts: vec![Part::Text("answer one. ".repeat(20).trim_end().into())],
                },
                Entry::User {
                    text: "second question".into(),
                    seq: 2,
                },
                Entry::Assistant {
                    agent: None,
                    model: None,
                    parts: vec![Part::Text("answer two. ".repeat(20).trim_end().into())],
                },
            ],
            ..Transcript::default()
        };
        shell.set_transcript(&transcript);
        // One frame fixes the viewport height, so the scroll offset that
        // follows is measured against the real tail.
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(60, 12)).expect("terminal");
        terminal
            .draw(|frame| shell.transcript.render(frame, frame.area()))
            .expect("draw");
        // Scroll back a few rows from the tail: the viewport now sits inside
        // the second turn, whose question is off-screen above it.
        shell.scroll_transcript(-5);
        assert!(!shell.following(), "a manual scroll reads history");
        terminal
            .draw(|frame| shell.transcript.render(frame, frame.area()))
            .expect("draw");
        let rows: Vec<String> = (0..12)
            .map(|y| {
                (0..60)
                    .map(|x| {
                        terminal
                            .backend()
                            .buffer()
                            .cell(ratatui::prelude::Position::new(x, y))
                            .map(|cell| cell.symbol().to_string())
                            .unwrap_or_default()
                    })
                    .collect::<String>()
            })
            .collect();
        let top = rows[0].trim_end().to_string();
        assert!(
            top.trim_start().starts_with('❯') && top.contains("first question"),
            "the sticky header names the owning prompt: {top:?}"
        );
        // At the tail the transcript follows again, and the marker is gone.
        shell.follow_transcript();
        terminal
            .draw(|frame| shell.transcript.render(frame, frame.area()))
            .expect("draw");
        let top = (0..60)
            .map(|x| {
                terminal
                    .backend()
                    .buffer()
                    .cell(ratatui::prelude::Position::new(x, 0))
                    .map(|cell| cell.symbol().to_string())
                    .unwrap_or_default()
            })
            .collect::<String>();
        assert!(
            !top.contains("first question"),
            "a following viewport shows no marker: {top:?}"
        );
    }
    use super::*;
    use crate::session::{Choice, QuestionItem};
    use std::collections::HashMap;

    /// TUI-04's reading surfaces in one narrow frame: the markdown block
    /// stays structured, an image result names the media instead of its
    /// bytes, and long tool output folds behind the chord that reopens it.
    /// A row lost here is a result the operator cannot read, on exactly the
    /// widths a transcript actually runs at.
    #[test]
    fn a_narrow_transcript_keeps_markdown_media_and_folded_output_readable() {
        let mut shell = Shell::new(Path::new("/tmp/pane-test"), home_theme());
        shell.set_toggle_chord(Some("ctrl+x u".into()));
        let transcript = Transcript {
            entries: vec![
                Entry::User {
                    text: "check the render".into(),
                    seq: 1,
                },
                Entry::Assistant {
                    agent: None,
                    model: None,
                    parts: vec![
                        Part::Text(
                            [
                                "## Findings",
                                "",
                                "| name | count |",
                                "| --- | --- |",
                                "| rows | 3 |",
                                "",
                                "- one",
                                "see [the guide](https://example.com/x) now",
                                "",
                                "```",
                                "let x = 1;",
                                "```",
                            ]
                            .join("\n"),
                        ),
                        Part::Tool(crate::session::ToolPart {
                            id: "call_img".into(),
                            name: "read_image".into(),
                            input: serde_json::json!({"filePath": "assets/logo.png"}),
                            output: Some(
                                serde_json::json!({"text": "iVBORw0KGgoAAAANSUhEUg=="}).to_string(),
                            ),
                            failed: false,
                            unreturned: false,
                        }),
                        Part::Tool(crate::session::ToolPart {
                            id: "call_seq".into(),
                            name: "run_command".into(),
                            input: serde_json::json!({"argv": ["seq", "12"]}),
                            output: Some(
                                serde_json::json!({
                                    "stdout": (1..=12)
                                        .map(|n| format!("line {n}"))
                                        .collect::<Vec<_>>()
                                        .join("\n"),
                                    "exit_code": 0
                                })
                                .to_string(),
                            ),
                            failed: false,
                            unreturned: false,
                        }),
                    ],
                },
            ],
            ..Transcript::default()
        };
        shell.set_transcript(&transcript);
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(60, 40)).expect("terminal");
        let paint =
            |shell: &mut Shell, terminal: &mut ratatui::Terminal<ratatui::backend::TestBackend>| {
                terminal
                    .draw(|frame| shell.transcript.render(frame, frame.area()))
                    .expect("draw");
                (0..40)
                    .map(|y| {
                        (0..60)
                            .map(|x| {
                                terminal
                                    .backend()
                                    .buffer()
                                    .cell(ratatui::prelude::Position::new(x, y))
                                    .map(|cell| cell.symbol().to_string())
                                    .unwrap_or_default()
                            })
                            .collect::<String>()
                    })
                    .collect::<Vec<_>>()
            };
        let painted = paint(&mut shell, &mut terminal).join("\n");
        // The markdown structure survives the narrow frame, and a link keeps
        // its label while the URL it points at stays out of the transcript.
        for needle in [
            "Findings",
            "name",
            "rows",
            "• one",
            "the guide",
            "│ let x = 1;",
        ] {
            assert!(painted.contains(needle), "missing {needle:?}: {painted}");
        }
        assert!(!painted.contains("example.com"), "{painted}");
        // The image result names the media on the read header; its bytes never
        // reach the buffer.
        assert!(painted.contains("read  assets/logo.png image"), "{painted}");
        assert!(!painted.contains("iVBOR"), "{painted}");
        // Long output folds to its budget and names the chord that reopens it.
        assert!(painted.contains("line 1"), "{painted}");
        assert!(
            painted.contains("  │ … +") && painted.contains("[ctrl+x u to expand]"),
            "{painted}"
        );
        assert!(
            !painted.contains("line 12"),
            "folded output stays hidden: {painted}"
        );
        shell.toggle_tool_expansion();
        let painted = paint(&mut shell, &mut terminal).join("\n");
        assert!(
            painted.contains("line 12"),
            "expansion shows the tail: {painted}"
        );
        assert!(!painted.contains("[ctrl+x u to expand]"), "{painted}");
    }

    #[test]
    fn the_goal_has_its_own_section_above_the_todo_list() {
        // AGT-04: a displayed plan is not an implemented one, and a checklist is
        // not a Goal. Both are painted, and the Goal comes first with its own
        // header so the operator cannot read the todo list as the objective.
        let palette =
            crate::theme::builtin(crate::theme::DEFAULT_THEME, crate::theme::ThemeMode::Dark)
                .expect("theme");
        let mut shell = Shell::new(
            Path::new("."),
            Theme {
                name: crate::theme::DEFAULT_THEME.to_string(),
                palette,
            },
        );
        shell.set_session(Some(&SessionSummary {
            id: "ses_a".into(),
            title: Some("offset fix".into()),
            parent_id: None,
            updated_at_ms: Some(10),
            archived_at_ms: None,
            pinned_at_ms: None,
            directory: Some("/work/miao".into()),
            model: None,
            credential_id: None,
            preview: None,
            active_run: None,
            todos_open: None,
            task: None,
            goal_armed: None,
        }));
        shell.set_goal(Some(&crate::session::GoalView {
            objective: "ship the offset reporting".into(),
            status: "active".into(),
            budget: Some("two hours".into()),
            evidence: None,
        }));
        shell.set_todos(&[crate::session::TodoView {
            content: "wire the parser".into(),
            status: "completed".into(),
        }]);
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(60, 20)).expect("terminal");
        terminal
            .draw(|frame| {
                let sidebar = shell.sidebar.as_mut().expect("sidebar");
                sidebar.render(frame, frame.area());
            })
            .expect("draw");
        let text = terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|cell| cell.symbol())
            .collect::<String>();
        let goal = text
            .find("GOAL · working · decomposing")
            .expect("goal header");
        let objective = text.find("ship the offset reporting").expect("objective");
        let budget = text.find("budget  two hours").expect("budget");
        // The fixture's only item is completed, so the header states that the
        // list is finished rather than reading like current progress.
        let todos = text.find("TODO done 1/1").expect("todo header");
        assert!(goal < objective && objective < budget, "{text}");
        assert!(
            budget < todos,
            "the Goal stays above the checklist instead of inside it: {text}"
        );
        assert!(
            text.contains("wire the parser"),
            "the checklist is still shown: {text}"
        );
    }

    /// The Goal section speaks the operator's language too: its header, state
    /// word and budget label used to be hardcoded English and stayed English
    /// after `/lang zh`, leaving the column half translated.
    #[test]
    fn the_goal_section_speaks_the_picked_language() {
        let palette =
            crate::theme::builtin(crate::theme::DEFAULT_THEME, crate::theme::ThemeMode::Dark)
                .expect("theme");
        let mut shell = Shell::new(
            Path::new("."),
            Theme {
                name: crate::theme::DEFAULT_THEME.to_string(),
                palette,
            },
        );
        shell.set_session(Some(&SessionSummary {
            id: "ses_zh".into(),
            title: Some("目标语言".into()),
            parent_id: None,
            updated_at_ms: Some(10),
            archived_at_ms: None,
            pinned_at_ms: None,
            directory: Some("/work/miao".into()),
            model: None,
            credential_id: None,
            preview: None,
            active_run: None,
            todos_open: None,
            task: None,
            goal_armed: None,
        }));
        shell.set_lang(Lang::Zh);
        shell.set_goal(Some(&crate::session::GoalView {
            objective: "ship the offset reporting".into(),
            status: "active".into(),
            budget: Some("two hours".into()),
            evidence: None,
        }));
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(60, 20)).expect("terminal");
        terminal
            .draw(|frame| {
                let sidebar = shell.sidebar.as_mut().expect("sidebar");
                sidebar.render(frame, frame.area());
            })
            .expect("draw");
        let text = terminal
            .backend()
            .buffer()
            .content
            .iter()
            .flat_map(|cell| cell.symbol().chars())
            .filter(|character| !character.is_whitespace())
            .collect::<String>();
        assert!(text.contains("目标·工作中·分解中"), "{text}");
        assert!(text.contains("预算"), "{text}");
        assert!(!text.contains("GOAL"), "{text}");
        assert!(!text.contains("budget"), "{text}");
    }

    /// #1969: the third durable row gets its own section, between the Goal
    /// (why) and the checklist (what this turn is doing).
    #[test]
    fn the_pending_plan_sits_between_the_goal_and_the_checklist() {
        let palette =
            crate::theme::builtin(crate::theme::DEFAULT_THEME, crate::theme::ThemeMode::Dark)
                .expect("theme");
        let mut shell = Shell::new(
            Path::new("."),
            Theme {
                name: crate::theme::DEFAULT_THEME.to_string(),
                palette,
            },
        );
        shell.set_session(Some(&SessionSummary {
            id: "ses_p".into(),
            title: Some("plan".into()),
            parent_id: None,
            updated_at_ms: Some(10),
            archived_at_ms: None,
            pinned_at_ms: None,
            directory: Some("/work/miao".into()),
            model: None,
            credential_id: None,
            preview: None,
            active_run: None,
            todos_open: None,
            task: None,
            goal_armed: None,
        }));
        shell.set_goal(Some(&crate::session::GoalView {
            objective: "ship the offset reporting".into(),
            status: "active".into(),
            budget: None,
            evidence: None,
        }));
        shell.set_plan(Some(&crate::session::PlanView {
            summary: "read the ledger, then replay it".into(),
            status: "approved".into(),
            steps: 2,
        }));
        shell.set_todos(&[crate::session::TodoView {
            content: "wire the parser".into(),
            status: "pending".into(),
        }]);
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(60, 24)).expect("terminal");
        terminal
            .draw(|frame| {
                let sidebar = shell.sidebar.as_mut().expect("sidebar");
                sidebar.render(frame, frame.area());
            })
            .expect("draw");
        let text = terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|cell| cell.symbol())
            .collect::<String>();
        let goal = text
            .find("GOAL · working · decomposing")
            .expect("goal header");
        let plan = text.find("PLAN · approved").expect("plan header");
        let summary = text
            .find("read the ledger, then replay it")
            .expect("plan summary");
        let steps = text.find("steps").expect("step count");
        let todos = text.find("TODO 0/1").expect("todo header");
        assert!(
            goal < plan && plan < summary && summary < steps && steps < todos,
            "the plan reads between the goal and the checklist: {text}"
        );
    }

    #[test]
    fn a_relative_timestamp_only_repaints_when_its_label_would_change() {
        // PERF-04: an idle TUI must not wake once a minute to redraw text that
        // cannot have changed. The wait is the distance to the next boundary.
        let now = 1_000_000_000u64;
        assert_eq!(
            next_relative_change(now, now),
            std::time::Duration::from_secs(60),
            "\"just now\" becomes \"1m ago\" at the minute"
        );
        assert_eq!(
            next_relative_change(now - 10_000, now),
            std::time::Duration::from_secs(50)
        );
        assert_eq!(
            next_relative_change(now - 330_000, now),
            std::time::Duration::from_secs(30),
            "5m30s becomes 6m ago in thirty seconds"
        );
        assert_eq!(
            next_relative_change(now - 90 * 60_000, now),
            std::time::Duration::from_secs(30 * 60),
            "\"1h ago\" waits for the next hour, not the next minute"
        );
        assert_eq!(
            next_relative_change(now - 3 * 86_400_000, now),
            std::time::Duration::from_secs(86_400),
            "a day-old label waits for the next day"
        );
    }

    #[test]
    fn the_decision_panels_fit_forty_columns() {
        // UX-03: approval and questions are decision surfaces. At 40 columns
        // the operator still has to see what is being asked and what the keys
        // do, not a clipped fragment of it.
        let theme = Theme {
            name: crate::theme::DEFAULT_THEME.to_string(),
            palette: crate::theme::builtin(
                crate::theme::DEFAULT_THEME,
                crate::theme::ThemeMode::Dark,
            )
            .expect("theme"),
        };
        let approval = crate::session::ApprovalView {
            request_id: "run-1/call_1".into(),
            tool: "bash".into(),
            resource: "cargo test".into(),
            input: serde_json::json!({ "command": "cargo test" }),
            input_hash: "a".repeat(64),
            policy_revision: "rev-1".into(),
            matcher: None,
            expires_at_ms: None,
            review: Some(crate::session::ApprovalReview {
                verdict: "unknown".into(),
                reason: "command-not-proven-safe".into(),
            }),
        };
        for width in [40u16, 80, 120] {
            let mut panel = Panel::approval(approval.clone());
            let text = rendered_at(&mut panel, width, &theme);
            assert!(
                text.contains("bash"),
                "the tool is named at {width}: {text}"
            );
            assert!(
                text.contains("allow once"),
                "the keys are readable at {width}: {text}"
            );
            assert!(
                text.contains("review") && text.contains("command-not-proven-safe"),
                "the reviewer's reading is visible at {width}: {text}"
            );

            let mut panel = Panel::question(question(false));
            let text = rendered_at(&mut panel, width, &theme);
            assert!(
                text.contains("Which files?"),
                "the question is readable at {width}: {text}"
            );
            assert!(
                text.contains("src"),
                "the options are readable at {width}: {text}"
            );
        }
    }

    /// Paint one panel at `width` columns and return everything it drew.
    fn rendered_at(panel: &mut Panel, width: u16, theme: &Theme) -> String {
        let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(width, 12))
            .expect("terminal");
        terminal
            .draw(|frame| panel.render(frame, frame.area(), Lang::En, theme))
            .expect("draw");
        terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|cell| cell.symbol())
            .collect()
    }

    #[test]
    fn the_composer_shows_its_text_from_forty_to_one_hundred_twenty_columns() {
        // UX-03: approval, questions, diffs and input all have to work at 40
        // columns, not just at the wide default.
        let theme = Theme {
            name: crate::theme::DEFAULT_THEME.to_string(),
            palette: crate::theme::builtin(
                crate::theme::DEFAULT_THEME,
                crate::theme::ThemeMode::Dark,
            )
            .expect("theme"),
        };
        let mut composer = Composer::new(Path::new("."));
        composer.paste("fix the parser at forty columns");
        for width in [40u16, 80, 120] {
            let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(width, 8))
                .expect("terminal");
            terminal
                .draw(|frame| {
                    let _ = render_composer(frame, frame.area(), &composer, &theme);
                })
                .expect("draw");
            let text = terminal
                .backend()
                .buffer()
                .content
                .iter()
                .map(|cell| cell.symbol())
                .collect::<String>();
            assert!(
                text.contains("fix the parser"),
                "the prompt is still readable at {width} columns: {text}"
            );
        }
    }

    #[test]
    fn state_survives_without_colour() {
        // UX-03: with every colour dropped, the glyph is what still says what
        // happened. A monochrome theme must not turn a checklist into one
        // undifferentiated column of text.
        let palette =
            crate::theme::builtin(crate::theme::DEFAULT_THEME, crate::theme::ThemeMode::Dark)
                .expect("theme")
                .monochrome();
        let mut shell = Shell::new(
            Path::new("."),
            Theme {
                name: crate::theme::DEFAULT_THEME.to_string(),
                palette,
            },
        );
        // The sidebar only paints its sections for an open Session.
        shell.set_session(Some(&SessionSummary {
            id: "ses_a".into(),
            title: Some("offset fix".into()),
            parent_id: None,
            updated_at_ms: Some(10),
            archived_at_ms: None,
            pinned_at_ms: None,
            directory: Some("/work/miao".into()),
            model: None,
            credential_id: None,
            preview: None,
            active_run: None,
            todos_open: None,
            task: None,
            goal_armed: None,
        }));
        shell.set_todos(&[
            crate::session::TodoView {
                content: "wire the parser".into(),
                status: "completed".into(),
            },
            crate::session::TodoView {
                content: "measure the window".into(),
                status: "in_progress".into(),
            },
        ]);
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(40, 20)).expect("terminal");
        terminal
            .draw(|frame| {
                let sidebar = shell.sidebar.as_mut().expect("sidebar");
                sidebar.render(frame, frame.area());
            })
            .expect("draw");
        let cells = &terminal.backend().buffer().content;
        assert!(
            cells
                .iter()
                .all(|cell| cell.fg == ratatui::style::Color::Reset),
            "no colour is painted when the palette has none"
        );
        let text = cells.iter().map(|cell| cell.symbol()).collect::<String>();
        assert!(
            text.contains('✓'),
            "a finished item still reads as done: {text}"
        );
        assert!(
            text.contains('•'),
            "the running item still reads as running: {text}"
        );
        assert!(text.contains("wire the parser") && text.contains("measure the window"));
    }

    #[test]
    fn an_alerting_status_is_painted_in_the_warning_color() {
        let palette =
            crate::theme::builtin(crate::theme::DEFAULT_THEME, crate::theme::ThemeMode::Dark)
                .expect("theme");
        let mut shell = Shell::new(
            Path::new("."),
            Theme {
                name: crate::theme::DEFAULT_THEME.to_string(),
                palette,
            },
        );
        shell.title.set_status(Some(
            "waiting for model · 40s · no engine signal 20s".into(),
        ));
        shell.title.set_status_alert(true);
        let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(120, 1))
            .expect("test terminal");
        terminal
            .draw(|frame| shell.title.render(frame, frame.area()))
            .expect("draw");
        let cells = &terminal.backend().buffer().content;
        assert!(cells.iter().any(|cell| cell.fg == palette.warning));
        shell.title.set_status_alert(false);
        terminal
            .draw(|frame| shell.title.render(frame, frame.area()))
            .expect("draw");
        let cells = &terminal.backend().buffer().content;
        assert!(cells.iter().all(|cell| cell.fg != palette.warning));
    }

    #[test]
    fn a_status_warning_reads_without_colour() {
        // UX-03: state may not depend on colour alone. A hint that waits on the
        // operator carries a glyph, so it still reads on a monochrome terminal
        // or in a low-colour profile. The TS order keeps the hints at the left
        // of the row, ahead of the model.
        let status = StatusStrip {
            state: None,
            model: Some("fake/model".into()),
            provider: None,
            usage: None,
            hints: vec![
                StatusHint {
                    text: "approve or deny".into(),
                    warning: true,
                    success: false,
                    segment: None,
                },
                StatusHint {
                    text: "ctrl+c to interrupt".into(),
                    warning: false,
                    success: false,
                    segment: None,
                },
            ],
        };
        let painted = paint_composer_footer(&status, None, 80);
        assert!(painted.contains("! approve or deny"), "{painted}");
        assert!(!painted.contains("! ctrl+c"), "{painted}");
        assert!(painted.contains("ctrl+c to interrupt"), "{painted}");
        let model = painted.find("fake/model").expect("the model is painted");
        let warning = painted.find("! approve").expect("the warning is painted");
        assert!(warning < model, "hints lead the row: {painted}");
    }

    /// One routable model paints its label. The 0.3.26 models dialog came up
    /// an empty box: whatever the catalog carried, the frame drew only the
    /// border, the filter row and the hint.
    #[test]
    fn the_models_dialog_paints_its_rows() {
        let palette =
            crate::theme::builtin(crate::theme::DEFAULT_THEME, crate::theme::ThemeMode::Dark)
                .expect("theme");
        let theme = Theme {
            name: crate::theme::DEFAULT_THEME.to_string(),
            palette,
        };
        let models = crate::dialogs::ModelInfo::catalog(&serde_json::json!([
            {"protocol": "openai-chat", "model": "deepseek-v4-1-flash-261017"}
        ]));
        assert_eq!(models.len(), 1);
        let dialog = crate::dialogs::Dialog::models(&models, None);
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(80, 24)).expect("terminal");
        terminal
            .draw(|frame| super::render_dialog(frame, frame.area(), &dialog, Lang::En, &theme))
            .expect("draw");
        let painted = terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|cell| cell.symbol().to_string())
            .collect::<String>();
        assert!(
            painted.contains("deepseek-v4-1-flash-261017"),
            "the model label paints: {painted}"
        );
        assert!(!painted.contains("nothing to show"), "{painted}");
    }

    /// The list marks the row already in effect apart from the cursor: a bullet
    /// of its own and the theme's accent, so "which one am I on" is seen rather
    /// than read while the cursor keeps its own band where it is.
    #[test]
    fn the_row_in_effect_is_painted_apart_from_the_cursor() {
        let theme = home_theme();
        let models = crate::dialogs::ModelInfo::catalog(&serde_json::json!([
            {"protocol": "openai-chat", "model": "glm-5.3-flash"},
            {"protocol": "openai-chat", "model": "deepseek-v4"}
        ]));
        let dialog = crate::dialogs::Dialog::models(&models, Some(&models[1].label()));
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(80, 24)).expect("terminal");
        terminal
            .draw(|frame| super::render_dialog(frame, frame.area(), &dialog, Lang::En, &theme))
            .expect("draw");
        let buffer = terminal.backend().buffer();
        let rows = buffer
            .content
            .chunks(buffer.area.width as usize)
            .map(|cells| {
                let text: String = cells.iter().map(|cell| cell.symbol()).collect();
                (text, cells.to_vec())
            })
            .collect::<Vec<_>>();
        let current = rows
            .iter()
            .find(|(text, _)| text.contains("deepseek-v4"))
            .expect("the model the window runs on");
        assert!(
            current.0.contains('●'),
            "the row in effect carries its own bullet: {}",
            current.0
        );
        assert!(
            current
                .1
                .iter()
                .any(|cell| cell.style().fg == Some(theme.palette.accent)),
            "the row in effect takes the accent colour"
        );
        // The cursor stays where it was, on the first row, in the selection's
        // own style: the marker must not move the keyboard.
        let cursor = rows
            .iter()
            .find(|(text, _)| text.contains("glm-5.3-flash"))
            .expect("the first model");
        assert!(
            cursor.0.contains("▸ "),
            "the cursor keeps its marker: {}",
            cursor.0
        );
        assert!(
            cursor
                .1
                .iter()
                .any(|cell| cell.style().fg == Some(theme.palette.primary)),
            "the cursor keeps the selection colour"
        );
    }

    /// ctrl+o inside the model picker narrows to one provider. The box used to
    /// paint its title and an empty body because the variant never answered
    /// `list()`, so no row reached the frame.
    #[test]
    fn the_provider_filter_paints_its_rows() {
        let theme = home_theme();
        let dialog =
            crate::dialogs::Dialog::model_provider_filter(&["deepseek".into(), "zhipu".into()]);
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(80, 24)).expect("terminal");
        terminal
            .draw(|frame| super::render_dialog(frame, frame.area(), &dialog, Lang::En, &theme))
            .expect("draw");
        let painted = terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|cell| cell.symbol().to_string())
            .collect::<String>();
        assert!(painted.contains("all providers"), "{painted}");
        assert!(painted.contains("deepseek"), "{painted}");
        assert!(painted.contains("zhipu"), "{painted}");
    }

    /// The strip states the model the window runs on, so it carries the accent
    /// the lists mark their row in effect with instead of plain body text.
    #[test]
    fn the_status_strip_marks_the_model_the_window_runs_on() {
        let theme = home_theme();
        let status = StatusStrip {
            model: Some("glm-5.3-flash".into()),
            ..Default::default()
        };
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(60, 1)).expect("terminal");
        terminal
            .draw(|frame| {
                let mut hits = Vec::new();
                super::render_composer_status(
                    frame,
                    frame.area(),
                    &status,
                    None,
                    &mut hits,
                    &theme,
                );
                assert_eq!(
                    hits.len(),
                    1,
                    "the model label is the one clickable fact: {hits:?}"
                );
                assert_eq!(hits[0].segment, FooterSegment::Model);
            })
            .expect("draw");
        let buffer = terminal.backend().buffer();
        let painted: String = buffer.content.iter().map(|cell| cell.symbol()).collect();
        assert!(painted.contains("glm-5.3-flash"), "{painted}");
        // The placeholder text carries its own `g`s, so the search anchors on
        // the model's own name, read straight off the cells.
        let started = buffer
            .content
            .iter()
            .enumerate()
            .filter(|(_, cell)| cell.symbol() == "g")
            .find(|(index, _)| {
                buffer.content[*index..]
                    .iter()
                    .take(13)
                    .map(|cell| cell.symbol())
                    .collect::<String>()
                    == "glm-5.3-flash"
            })
            .map(|(index, _)| index)
            .expect("the model's first glyph");
        assert_eq!(
            buffer.content[started].style().fg,
            Some(theme.palette.accent),
            "the model rides the accent"
        );
    }

    /// The offer a settled turn leaves reads where the rotating example would,
    /// and never claims the `!` line, which runs commands instead.
    #[test]
    fn an_offered_task_replaces_the_example_hint() {
        let theme = home_theme();
        let mut composer = crate::editor::Composer::new(Path::new("."));
        composer.set_hint(crate::editor::ComposerHint::Next(
            "cover the parser with tests".into(),
        ));
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(80, 6)).expect("terminal");
        let painted = |terminal: &mut ratatui::Terminal<ratatui::backend::TestBackend>| {
            terminal
                .backend()
                .buffer()
                .content
                .iter()
                .map(|cell| cell.symbol().to_string())
                .collect::<String>()
        };
        terminal
            .draw(|frame| {
                let _ = super::render_composer(
                    frame,
                    ratatui::layout::Rect::new(0, 0, 80, 6),
                    &composer,
                    &theme,
                );
            })
            .expect("draw");
        let text = painted(&mut terminal);
        assert!(text.contains("Next: cover the parser with tests"), "{text}");
        assert!(text.contains("(tab)"), "{text}");
        assert!(!text.contains("Ask anything"), "{text}");

        // A draft hides the offer: what the operator wrote is the composer.
        composer.editor.insert_str("hello");
        terminal
            .draw(|frame| {
                let _ = super::render_composer(
                    frame,
                    ratatui::layout::Rect::new(0, 0, 80, 6),
                    &composer,
                    &theme,
                );
            })
            .expect("draw");
        let text = painted(&mut terminal);
        assert!(text.contains("hello"), "{text}");
        assert!(!text.contains("Next: cover"), "{text}");
    }

    /// An empty composer hints at what it accepts, the way the agent CLIs do;
    /// a draft replaces the hint instead of stacking on it.
    #[test]
    fn an_empty_composer_hints_at_the_completions() {
        let theme = home_theme();
        let composer = crate::editor::Composer::new(Path::new("."));
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(80, 6)).expect("terminal");
        terminal
            .draw(|frame| {
                let _ = super::render_composer(
                    frame,
                    ratatui::layout::Rect::new(0, 0, 80, 6),
                    &composer,
                    &theme,
                );
            })
            .expect("draw");
        let painted = terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|cell| cell.symbol().to_string())
            .collect::<String>();
        assert!(painted.contains("Ask anything"), "{painted}");

        let mut composer = crate::editor::Composer::new(Path::new("."));
        composer.editor.insert_str("hello");
        terminal
            .draw(|frame| {
                let _ = super::render_composer(
                    frame,
                    ratatui::layout::Rect::new(0, 0, 80, 6),
                    &composer,
                    &theme,
                );
            })
            .expect("draw");
        let painted = terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|cell| cell.symbol().to_string())
            .collect::<String>();
        assert!(painted.contains("hello"), "{painted}");
        assert!(!painted.contains("Ask anything"), "{painted}");
    }

    /// A running turn leaves the empty composer blank.
    ///
    /// The idle example is an invitation to start something; beside a live run
    /// it offered unrelated work while the box title already said the turn was
    /// in flight and how deep its queue was. codex and Claude Code keep their
    /// idle hints to idle only.
    #[test]
    fn a_running_turn_paints_no_example_in_the_empty_composer() {
        let theme = home_theme();
        let painted = |composer: &crate::editor::Composer| {
            let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(80, 6))
                .expect("terminal");
            terminal
                .draw(|frame| {
                    let _ = super::render_composer(
                        frame,
                        ratatui::layout::Rect::new(0, 0, 80, 6),
                        composer,
                        &theme,
                    );
                })
                .expect("draw");
            terminal
                .backend()
                .buffer()
                .content
                .iter()
                .map(|cell| cell.symbol().to_string())
                .collect::<String>()
        };

        // Idle with an empty checklist: the rotating example is the hint.
        let idle = crate::editor::Composer::new(Path::new("."));
        assert!(
            painted(&idle).contains("Ask anything"),
            "the idle box offers an example"
        );

        // A run in flight, with a prompt queued behind it: nothing at all.
        let mut busy = crate::editor::Composer::new(Path::new("."));
        busy.queued = 1;
        busy.set_hint(crate::editor::ComposerHint::Busy);
        let text = painted(&busy);
        assert!(
            !text.contains("Ask anything") && !text.contains("Next:"),
            "a running turn paints no hint: {text:?}"
        );
    }

    /// The terminal's block cursor owns the composer's first cell, and a wide
    /// glyph there is cut in half: the Chinese hint read as another word.
    /// The hint starts one cell right of the caret instead.
    #[test]
    fn a_hint_starts_right_of_the_caret_so_a_wide_first_glyph_survives() {
        use ratatui::backend::Backend;
        let theme = home_theme();
        let mut composer = crate::editor::Composer::new(Path::new("."));
        composer.lang = crate::lang::Lang::Zh;
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(80, 6)).expect("terminal");
        terminal
            .draw(|frame| {
                let _ = super::render_composer(
                    frame,
                    ratatui::layout::Rect::new(0, 0, 80, 6),
                    &composer,
                    &theme,
                );
            })
            .expect("draw");
        let cursor = terminal
            .backend_mut()
            .get_cursor_position()
            .expect("cursor position");
        let buffer = terminal.backend().buffer().clone();
        let first = (0..80u16)
            .find(|x| buffer[(*x, cursor.y)].symbol() == "随")
            .expect("the hint's first glyph is painted");
        assert_eq!(
            first,
            cursor.x + 1,
            "the caret owns a cell of its own before the hint"
        );
    }

    /// Context the engine injected is a history note. Painting it behind the
    /// prompt marker claimed the operator typed words they never wrote.
    #[test]
    fn injected_context_renders_as_a_note_not_a_prompt() {
        let palette =
            crate::theme::builtin(crate::theme::DEFAULT_THEME, crate::theme::ThemeMode::Dark)
                .expect("theme");
        let theme = Theme {
            name: crate::theme::DEFAULT_THEME.to_string(),
            palette,
        };
        let transcript = Transcript {
            entries: vec![Entry::Context {
                source: "engine".into(),
                text: "Task paused: no todo moved.".into(),
            }],
            ..Transcript::default()
        };
        let painted =
            wrapped_text(&transcript_lines(&transcript, &theme, false, None).rows).join("\n");
        assert!(painted.contains("context · engine"), "{painted}");
        assert!(painted.contains("Task paused: no todo moved."), "{painted}");
        assert!(
            !painted.contains('❯'),
            "injected context is not a prompt: {painted}"
        );
        assert!(!painted.contains("<injected-context"), "{painted}");
    }

    fn wrapped_text(rows: &[Row]) -> Vec<String> {
        rows.iter()
            .map(|row| {
                row.line
                    .spans
                    .iter()
                    .map(|span| span.content.as_ref())
                    .collect::<String>()
            })
            .collect()
    }

    fn line_texts(lines: &[Line<'static>]) -> Vec<String> {
        lines
            .iter()
            .map(|line| {
                line.spans
                    .iter()
                    .map(|span| span.content.as_ref())
                    .collect::<String>()
            })
            .collect()
    }

    /// A command's output is projected as `  │ <line>`. When that line is
    /// longer than the pane it wraps, and the wrapped rows have to keep the
    /// gutter: blanking the prefix turned real output into text starting at
    /// column three with no box edge, which is what an operator reads as "the
    /// whole thing piled into one block".
    /// A fenced code block is drawn as `  ╭ … │ … ╰`. A body row longer than
    /// the pane wraps, and every wrapped row has to keep the `│` gutter —
    /// blanking it makes a long line look like the box fell apart, which is
    /// what an operator reports as "the output is all piled into one column".
    #[test]
    fn a_wrapped_code_block_keeps_its_box_edges() {
        let theme = Theme {
            name: crate::theme::DEFAULT_THEME.to_string(),
            palette: crate::theme::builtin(
                crate::theme::DEFAULT_THEME,
                crate::theme::ThemeMode::Dark,
            )
            .expect("theme"),
        };
        let document = "```\nuname -a 输出是 Darwin host.local 25.5.0 Darwin Kernel Version 25.5.0 RELEASE_ARM64_T8112 arm64\n```";
        let rows = prose_lines(document, &theme);
        let wrapped = wrap_rows(&rows, 50);
        let painted = line_texts(&wrapped);
        let body = painted
            .iter()
            .filter(|row| {
                row.contains("Darwin") || row.contains("Version") || row.contains("arm64")
            })
            .collect::<Vec<_>>();
        assert!(body.len() > 1, "the body wrapped: {painted:?}");
        for row in &body {
            assert!(
                row.contains("│"),
                "a wrapped code-block row lost its box edge: {row:?}\n{painted:?}"
            );
        }
    }

    /// `hang` is a display-cell width while a row's cells are one entry per
    /// char: 20 CJK entries span 40 cells, so a prefix measured across them
    /// used to slice past the end of the row and panic the transcript.
    #[test]
    fn a_hang_wider_than_the_row_entries_wraps_instead_of_panicking() {
        let rows = vec![Row::hung(Line::from("界".repeat(20)), 100)];
        let wrapped = wrap_rows(&rows, 30);
        let painted = line_texts(&wrapped);
        assert!(
            painted.iter().any(|row| row.contains("界")),
            "the row survived intact: {painted:?}"
        );
    }

    #[test]
    fn an_appended_projection_rewraps_only_the_new_tail() {
        // Snapshots append committed turns at the tail. The wrapped body must
        // keep every row whose projection is unchanged, or each committed step
        // re-wraps the whole conversation.
        fn paint(pane: &mut TranscriptPane, width: u16) -> Vec<Line<'static>> {
            let mut terminal =
                ratatui::Terminal::new(ratatui::backend::TestBackend::new(width, 12))
                    .expect("terminal");
            terminal
                .draw(|frame| pane.render(frame, frame.area()))
                .expect("draw");
            pane.body.clone()
        }

        let row = |index: usize| {
            Row::plain(Line::from(format!(
                "row {index} carries enough words to fold at a narrow width"
            )))
        };
        let mut rows = (0..200).map(row).collect::<Vec<_>>();
        let mut pane = TranscriptPane::new(home_theme());
        pane.set_rows(rows.clone());
        let body = paint(&mut pane, 40);
        assert_eq!(pane.wrapped_rows_for_tests, 200);
        assert_eq!(body, wrap_rows(&pane.rows, 40));

        // One appended row re-wraps that row, not the 200 already on screen.
        rows.push(row(200));
        pane.set_rows(rows.clone());
        assert_eq!(pane.body_rows, 200, "the unchanged prefix stays wrapped");
        pane.wrapped_rows_for_tests = 0;
        let body = paint(&mut pane, 40);
        assert_eq!(pane.wrapped_rows_for_tests, 1);
        assert_eq!(body, wrap_rows(&pane.rows, 40));

        // A row changing in the middle drops only the wrapped rows below it.
        rows[100] = Row::plain(Line::from("the edit result row changed"));
        pane.set_rows(rows.clone());
        assert_eq!(pane.body_rows, 100);
        pane.wrapped_rows_for_tests = 0;
        let body = paint(&mut pane, 40);
        assert_eq!(pane.wrapped_rows_for_tests, 101);
        assert_eq!(body, wrap_rows(&pane.rows, 40));

        // An identical projection costs no wrapping at all.
        pane.set_rows(rows.clone());
        pane.wrapped_rows_for_tests = 0;
        let body = paint(&mut pane, 40);
        assert_eq!(pane.wrapped_rows_for_tests, 0);
        assert_eq!(body, wrap_rows(&pane.rows, 40));

        // A resize invalidates every row's width.
        pane.wrapped_rows_for_tests = 0;
        let body = paint(&mut pane, 20);
        assert_eq!(pane.wrapped_rows_for_tests, 201);
        assert_eq!(body, wrap_rows(&pane.rows, 20));
    }

    #[test]
    fn a_wrapped_tool_output_keeps_its_gutter() {
        let tool = crate::session::ToolPart {
            id: "call_1".into(),
            name: "bash".into(),
            input: serde_json::json!({"command": "uname -a"}),
            output: Some(
                serde_json::json!({
                    "stdout": "Darwin host.local 25.5.0 Darwin Kernel Version 25.5.0: RELEASE_ARM64_T8112 arm64",
                    "exit_code": 0
                })
                .to_string(),
            ),
            failed: false,
            unreturned: false,
        };
        let theme = Theme {
            name: crate::theme::DEFAULT_THEME.to_string(),
            palette: crate::theme::builtin(
                crate::theme::DEFAULT_THEME,
                crate::theme::ThemeMode::Dark,
            )
            .expect("theme"),
        };
        let lines = crate::tool::lines(&tool, None, &theme, false, None);
        assert!(lines.len() > 1, "the fixture has a header and a body row");

        // 40 columns forces the body to wrap.
        let rows = lines
            .into_iter()
            .map(|line| {
                let (hang, keep) = tool_row_shape(&line);
                Row::hung_with_edge(line, hang, keep)
            })
            .collect::<Vec<_>>();
        let wrapped = wrap_rows(&rows, 40);
        let painted = line_texts(&wrapped);
        let body_rows = painted
            .iter()
            .filter(|row| row.contains("Darwin") || row.contains("Kernel") || row.contains("arm64"))
            .collect::<Vec<_>>();
        assert!(body_rows.len() > 1, "the body wrapped: {painted:?}");
        for row in &body_rows {
            assert!(
                row.starts_with("  │ "),
                "a wrapped command-output row lost its gutter: {row:?}\n{painted:?}"
            );
        }
    }

    fn row_text(row: &Row) -> String {
        row.line
            .spans
            .iter()
            .map(|span| span.content.as_ref())
            .collect()
    }

    #[test]
    fn wrapped_rows_break_on_the_last_blank() {
        let rows = wrap_lines(&[Line::from("hello world again")], 10);
        assert_eq!(line_texts(&rows), vec!["hello ", "world ", "again"]);
    }

    #[test]
    fn a_cjk_row_fills_its_width_instead_of_stopping_at_a_blank() {
        // Chinese breaks between characters, so only a word that would be cut
        // apart pulls the row back to a blank. Ending every row at the last
        // blank left the tail of a sentence alone on a row: the operator sees
        // `自证。` on a line of its own.
        let rows = wrap_lines(&[Line::from("中文 ab 中文文")], 10);
        assert_eq!(line_texts(&rows), vec!["中文 ab 中", "文文"]);
    }

    #[test]
    fn closing_punctuation_never_opens_a_row() {
        let rows = wrap_lines(&[Line::from("中文中文。")], 4);
        assert_eq!(line_texts(&rows), vec!["中文", "中", "文。"]);
        // A word keeps the punctuation company instead of being cut for it.
        let rows = wrap_lines(&[Line::from("ab cd，ef")], 6);
        assert_eq!(line_texts(&rows), vec!["ab ", "cd，ef"]);
    }

    #[test]
    fn a_chinese_sentence_keeps_its_tail_off_a_row_of_its_own() {
        // The reported symptom, in the sentence that showed it: backing off to
        // the last blank produced `[58, 60, 49, 9]` here, so `success。` sat
        // alone. Only a paragraph's own remainder may be short.
        let sentence = "验证：builder 上 fmt、clippy、三个测试全通过；合并后 main 推送的 tui / tui (macos-14)、engine (macos-arm64)、engine / cli (macos-arm64) 全部 success，整个 ci run 结论 success。";
        let rows = wrap_lines(&[Line::from(sentence)], 60);
        let texts = line_texts(&rows);
        assert!(texts.len() > 1, "the sentence wrapped: {texts:?}");
        for row in &texts[..texts.len() - 1] {
            let width = UnicodeWidthStr::width(row.as_str());
            assert!(
                width > 52,
                "a row of the sentence stopped early at {width} cells: {row:?} in {texts:?}"
            );
        }
    }

    #[test]
    fn a_word_longer_than_the_row_is_cut_at_the_edge() {
        let rows = wrap_lines(&[Line::from("abcdefghijkl")], 10);
        assert_eq!(line_texts(&rows), vec!["abcdefghij", "kl"]);
    }

    #[test]
    fn a_wide_character_never_straddles_a_row() {
        let rows = wrap_lines(&[Line::from("中文字符")], 5);
        assert_eq!(line_texts(&rows), vec!["中文", "字符"]);
    }

    #[test]
    fn wrapped_rows_keep_the_span_styles() {
        let line = Line::from(vec![
            Span::styled("plain ", Style::new().fg(ratatui::style::Color::Red)),
            Span::styled("tail", Style::new().fg(ratatui::style::Color::Blue)),
        ]);
        let rows = wrap_lines(&[line], 7);
        assert_eq!(line_texts(&rows), vec!["plain ", "tail"]);
        assert_eq!(rows[1].spans[0].style.fg, Some(ratatui::style::Color::Blue));
    }

    #[test]
    fn a_streamed_draft_is_parsed_on_demand_not_per_delta() {
        let palette =
            crate::theme::builtin(crate::theme::DEFAULT_THEME, crate::theme::ThemeMode::Dark)
                .expect("theme");
        let mut shell = Shell::new(
            Path::new("."),
            Theme {
                name: crate::theme::DEFAULT_THEME.to_string(),
                palette,
            },
        );
        shell.set_draft(&[DraftPart::Text("streamed words".into())]);
        assert!(
            shell.transcript.draft.is_empty(),
            "a delta must not re-parse the whole draft"
        );
        assert!(wrapped_text(shell.draft())
            .join("")
            .contains("streamed words"));
    }

    #[test]
    fn a_row_value_is_one_clipped_line() {
        assert_eq!(fit("first\nsecond", 40), "first second");
        assert_eq!(fit("a    b", 40), "a b");
        let clipped = fit("x".repeat(30).as_str(), 10);
        assert_eq!(UnicodeWidthStr::width(clipped.as_str()), 10);
        assert!(clipped.ends_with('…'));
        // Wide characters count two cells, so the clip never overflows.
        let wide = fit("中文中文中文中文", 9);
        assert!(UnicodeWidthStr::width(wide.as_str()) <= 9, "{wide:?}");
    }

    #[test]
    fn the_draft_shows_the_answer_before_it_is_committed() {
        let palette =
            crate::theme::builtin(crate::theme::DEFAULT_THEME, crate::theme::ThemeMode::Dark)
                .expect("theme");
        let mut shell = Shell::new(
            Path::new("."),
            Theme {
                name: crate::theme::DEFAULT_THEME.to_string(),
                palette,
            },
        );
        shell.set_draft(&[
            DraftPart::Text("streamed words".into()),
            DraftPart::Reasoning("considering".into()),
        ]);
        let draft = shell
            .draft()
            .iter()
            .map(|row| {
                row.line
                    .spans
                    .iter()
                    .map(|span| span.content.as_ref())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n");
        assert!(draft.contains("Thinking · considering"), "{draft}");
        assert!(draft.contains("streamed words"));
        // A projection, or a run that ends, clears it in one assignment.
        shell.set_draft(&[]);
        assert!(shell.draft().is_empty());
    }

    #[test]
    fn the_draft_names_the_thinking_in_one_muted_header() {
        // The TS transcript shows thinking as one header line while it streams
        // and keeps that line once the answer starts; the reasoning text itself
        // never tiles the screen.
        let palette =
            crate::theme::builtin(crate::theme::DEFAULT_THEME, crate::theme::ThemeMode::Dark)
                .expect("theme");
        let mut shell = Shell::new(
            Path::new("."),
            Theme {
                name: crate::theme::DEFAULT_THEME.to_string(),
                palette,
            },
        );
        shell.set_draft(&[DraftPart::Reasoning(
            "reading the diff\nthen the tests".into(),
        )]);
        let draft = shell
            .draft()
            .iter()
            .map(|row| {
                row.line
                    .spans
                    .iter()
                    .map(|span| span.content.as_ref())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n");
        assert_eq!(draft.matches("reading the diff").count(), 1, "{draft}");
        assert!(draft.contains("Thinking · reading the diff"), "{draft}");
        // The first answer token keeps the header and starts the prose.
        shell.set_draft(&[
            DraftPart::Text("partial".into()),
            DraftPart::Reasoning("reading the diff\nthen the tests".into()),
        ]);
        let draft = shell
            .draft()
            .iter()
            .map(|row| {
                row.line
                    .spans
                    .iter()
                    .map(|span| span.content.as_ref())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n");
        assert!(draft.contains("Thinking · reading the diff"), "{draft}");
        assert!(draft.contains("● partial"), "{draft}");
    }

    #[test]
    fn the_prompt_renders_as_one_marked_line() {
        // The operator's own words are one line per line of input: an accent
        // `❯`, the text, and the theme's panel tone behind them so the prompt
        // is recognisable at a glance. The panel it used to be drew a rule
        // above and below as well, so a one-line question took five rows of
        // screen; the band alone keeps the marker and costs no extra rows.
        let palette =
            crate::theme::builtin(crate::theme::DEFAULT_THEME, crate::theme::ThemeMode::Dark)
                .expect("theme");
        let theme = Theme {
            name: crate::theme::DEFAULT_THEME.to_string(),
            palette,
        };
        let transcript = Transcript {
            entries: vec![
                Entry::User {
                    text: "question".into(),
                    seq: 1,
                },
                Entry::Assistant {
                    agent: Some("general".into()),
                    model: Some("glm-5".into()),
                    parts: vec![Part::Text("answer".into())],
                },
            ],
            ..Transcript::default()
        };
        let lines = transcript_lines(&transcript, &theme, false, None).rows;
        let text = row_text;
        assert_eq!(text(&lines[0]), "", "the scrollbox opens with a blank row");
        assert_eq!(text(&lines[1]), "❯ question", "the prompt is one line");
        assert_eq!(
            lines[1].line.style.bg,
            Some(palette.surface),
            "and sits on the theme's panel band"
        );
        assert_eq!(
            text(&lines[2]),
            "",
            "the band adds no padding row: the prompt's own blank row follows it"
        );
        // Prose opens below the prompt's trailing blank row, under a muted
        // bullet, and the step closes with the check footer naming the agent
        // and the model.
        assert_eq!(text(&lines[3]), "");
        assert!(
            text(&lines[4]).starts_with("● answer"),
            "{:?}",
            text(&lines[4])
        );
        assert_eq!(text(&lines[5]), "");
        assert_eq!(text(&lines[6]), "  ✓ General · glm-5");
    }

    /// A monochrome palette has no panel tone to paint. The prompt keeps its
    /// marker, and the invisible band must not add trailing cells that a copy
    /// would pick up.
    #[test]
    fn a_monochrome_prompt_carries_no_band() {
        let palette =
            crate::theme::builtin(crate::theme::DEFAULT_THEME, crate::theme::ThemeMode::Dark)
                .expect("theme")
                .monochrome();
        let theme = Theme {
            name: crate::theme::DEFAULT_THEME.to_string(),
            palette,
        };
        let transcript = Transcript {
            entries: vec![Entry::User {
                text: "question".into(),
                seq: 1,
            }],
            ..Transcript::default()
        };
        let lines = transcript_lines(&transcript, &theme, false, None).rows;
        assert_eq!(
            row_text(&lines[1]),
            "❯ question",
            "the marker and the text survive"
        );
        assert_eq!(lines[1].line.style.bg, None, "no invisible band is added");
    }

    /// The footer names the agent and the model only when the step differs from
    /// the one before it. Repeating the same label under every turn said
    /// nothing the status line did not already show, which is why a transcript
    /// read `✓ Miao · deepseek-v4-1-flash-261017` down the whole pane.
    #[test]
    fn the_step_footer_names_the_identity_only_when_it_changes() {
        let palette =
            crate::theme::builtin(crate::theme::DEFAULT_THEME, crate::theme::ThemeMode::Dark)
                .expect("theme");
        let theme = Theme {
            name: crate::theme::DEFAULT_THEME.to_string(),
            palette,
        };
        let step = |model: &str, text: &str| Entry::Assistant {
            agent: Some("miao".into()),
            model: Some(model.into()),
            parts: vec![Part::Text(text.into())],
        };
        let transcript = Transcript {
            entries: vec![
                step("deepseek-v4", "first"),
                step("deepseek-v4", "second"),
                step("glm-5", "third"),
                step("glm-5", "fourth"),
            ],
            ..Transcript::default()
        };
        let lines = transcript_lines(&transcript, &theme, false, None).rows;
        let footers = lines
            .iter()
            .map(row_text)
            .filter(|text| text.contains('✓'))
            .collect::<Vec<_>>();
        assert_eq!(
            footers,
            ["  ✓ Miao · deepseek-v4", "  ✓", "  ✓ Miao · glm-5", "  ✓"]
        );
    }

    #[test]
    fn consecutive_tools_open_with_a_blank_row() {
        // Each call is its own block, so two calls in a row are separated by
        // one blank row instead of reading as a single crammed block.
        let palette =
            crate::theme::builtin(crate::theme::DEFAULT_THEME, crate::theme::ThemeMode::Dark)
                .expect("theme");
        let theme = Theme {
            name: crate::theme::DEFAULT_THEME.to_string(),
            palette,
        };
        let tool = |id: &str, name: &str, input: serde_json::Value| crate::session::ToolPart {
            id: id.into(),
            name: name.into(),
            input,
            output: None,
            failed: false,
            unreturned: false,
        };
        let transcript = Transcript {
            entries: vec![Entry::Assistant {
                agent: None,
                model: None,
                parts: vec![
                    Part::Tool(tool(
                        "c1",
                        "webfetch",
                        serde_json::json!({"url": "http://a"}),
                    )),
                    Part::Tool(tool("c2", "websearch", serde_json::json!({"query": "q"}))),
                    Part::Text("note".into()),
                    Part::Tool(tool(
                        "c3",
                        "webfetch",
                        serde_json::json!({"url": "http://b"}),
                    )),
                ],
            }],
            ..Transcript::default()
        };
        let lines = transcript_lines(&transcript, &theme, false, None).rows;
        let rendered = wrapped_text(&lines);
        let fetch_a = rendered
            .iter()
            .position(|line| line.contains("http://a"))
            .expect("first fetch");
        assert_eq!(
            rendered[fetch_a + 1],
            "",
            "the second call opens with a blank row"
        );
        assert_eq!(rendered[fetch_a + 2], "· WebSearch  q");
        let note = rendered
            .iter()
            .position(|line| line.contains("note"))
            .expect("prose");
        assert_eq!(rendered[note - 1], "", "prose opens with a blank row");
        assert_eq!(
            rendered[note + 1],
            "",
            "and leaves one before the next tool"
        );
        assert!(rendered[note + 2].contains("http://b"));
    }

    /// A tool header keeps the page ground: no cell is filled, so a column of
    /// calls reads as prose rather than a stack of coloured blocks. The blank
    /// row between calls is what separates them now.
    #[test]
    fn a_tool_header_keeps_the_page_ground() {
        let palette =
            crate::theme::builtin(crate::theme::DEFAULT_THEME, crate::theme::ThemeMode::Dark)
                .expect("theme");
        let theme = Theme {
            name: crate::theme::DEFAULT_THEME.to_string(),
            palette,
        };
        let transcript = Transcript {
            entries: vec![Entry::Assistant {
                agent: None,
                model: None,
                parts: vec![Part::Tool(crate::session::ToolPart {
                    id: "call_ls".into(),
                    name: "run_command".into(),
                    input: serde_json::json!({"argv": ["ls"]}),
                    output: Some(serde_json::json!({"stdout": "a\nb", "exit_code": 0}).to_string()),
                    failed: false,
                    unreturned: false,
                })],
            }],
            ..Transcript::default()
        };
        let mut shell = Shell::new(Path::new("."), theme);
        shell.set_transcript(&transcript);
        let width = 60u16;
        let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(width, 16))
            .expect("terminal");
        terminal
            .draw(|frame| shell.transcript.render(frame, frame.area()))
            .expect("draw");
        let buffer = terminal.backend().buffer();
        let rows = buffer.content.chunks(width as usize).collect::<Vec<_>>();
        let header = rows
            .iter()
            .position(|row| {
                row.iter()
                    .map(|cell| cell.symbol())
                    .collect::<String>()
                    .contains("bash")
            })
            .expect("the tool header is painted");
        // Every cell, up to the pane's right edge, sits on the page background.
        for (column, cell) in rows[header].iter().enumerate() {
            assert!(
                cell.bg == palette.background,
                "column {column} paints {:?} outside the page ground",
                cell.bg
            );
        }
        assert_eq!(
            rows[header][width as usize - 1].bg,
            palette.background,
            "the row does not paint a band to the edge"
        );
    }

    #[test]
    fn a_changed_diff_row_paints_to_the_pane_edge() {
        // The changed rows of one block are not padded to the block's longest
        // line: a row keeps its own text and the pane fills the rest in the
        // row's colour, so a short change and a long one are bands of the same
        // width and the block's right edge is straight.
        let palette =
            crate::theme::builtin(crate::theme::DEFAULT_THEME, crate::theme::ThemeMode::Dark)
                .expect("theme");
        let theme = Theme {
            name: crate::theme::DEFAULT_THEME.to_string(),
            palette,
        };
        let mut displays = HashMap::new();
        displays.insert(
            "call_diff".to_string(),
            vec![crate::session::DisplayFile {
                path: "src/lib.rs".into(),
                action: "update".into(),
                patch: "@@ -1,2 +1,2 @@\n-short\n+short changed but longer\n kept\n".into(),
                additions: 1,
                deletions: 1,
            }],
        );
        let transcript = Transcript {
            entries: vec![Entry::Assistant {
                agent: None,
                model: None,
                parts: vec![Part::Tool(crate::session::ToolPart {
                    id: "call_diff".into(),
                    name: "edit".into(),
                    input: serde_json::json!({"path": "src/lib.rs"}),
                    output: Some(serde_json::json!({"applied": true}).to_string()),
                    failed: false,
                    unreturned: false,
                })],
            }],
            displays,
            ..Transcript::default()
        };
        let mut shell = Shell::new(Path::new("."), theme);
        shell.set_transcript(&transcript);
        let width = 60u16;
        let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(width, 16))
            .expect("terminal");
        terminal
            .draw(|frame| shell.transcript.render(frame, frame.area()))
            .expect("draw");
        let buffer = terminal.backend().buffer();
        let rows = buffer.content.chunks(width as usize).collect::<Vec<_>>();
        let find = |needle: &str| {
            rows.iter()
                .position(|row| {
                    row.iter()
                        .map(|cell| cell.symbol())
                        .collect::<String>()
                        .contains(needle)
                })
                .unwrap_or_else(|| panic!("no row holds {needle}"))
        };
        let last = width as usize - 1;
        for (needle, tint) in [
            ("+short changed but longer", palette.diff_block(true)),
            ("-short", palette.diff_block(false)),
        ] {
            let row = rows[find(needle)];
            for column in [0, last] {
                assert_eq!(
                    row[column].bg, tint,
                    "{needle:?} paints column {column} as its own band"
                );
            }
        }
    }

    #[test]
    fn the_composer_title_names_the_run_the_queue_and_notices() {
        // The box's title is where the run's state lives: what the run is
        // doing, what is waiting, and anything the operator must know. An idle
        // Session says only the box's own name.
        let palette =
            crate::theme::builtin(crate::theme::DEFAULT_THEME, crate::theme::ThemeMode::Dark)
                .expect("theme");
        let theme = Theme {
            name: crate::theme::DEFAULT_THEME.to_string(),
            palette,
        };
        let mut composer = crate::editor::Composer::new(Path::new("."));
        // An idle box carries no widget label: the word "composer" named the
        // widget rather than saying anything about the run.
        assert_eq!(
            draw_composer(&mut composer, &theme),
            "┌──────────────────────────────────────┐",
            "an idle session names nothing"
        );

        composer.phase = Some("Running bash".into());
        composer.queued = 2;
        let titled = draw_composer(&mut composer, &theme);
        assert!(titled.contains("Running bash"), "{titled}");
        assert!(titled.contains("2 queued"), "{titled}");

        composer.phase = None;
        composer.queued = 0;
        composer.idle = Some("Worked for 1m 35s".into());
        let settled = draw_composer(&mut composer, &theme);
        assert!(settled.contains("Worked for 1m 35s"), "{settled}");
    }

    #[test]
    fn a_waiting_run_in_the_composer_title_turns_warning_colored() {
        // The tone is the only signal that separates a model still thinking
        // from one that has gone quiet; a monochrome title left the operator to
        // read the words every frame.
        let palette =
            crate::theme::builtin(crate::theme::DEFAULT_THEME, crate::theme::ThemeMode::Dark)
                .expect("theme");
        let theme = Theme {
            name: crate::theme::DEFAULT_THEME.to_string(),
            palette,
        };
        let mut composer = crate::editor::Composer::new(Path::new("."));
        composer.phase = Some("Waiting for model".into());
        composer.phase_alert = true;
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(40, 3)).expect("terminal");
        terminal
            .draw(|frame| {
                let _ = render_composer(frame, frame.area(), &composer, &theme);
            })
            .expect("draw");
        let warning = theme.palette.warning;
        let painted = (0..40).any(|x| terminal.backend().buffer()[(x, 0)].fg == warning);
        assert!(painted, "the alerting title uses the warning tone");
    }

    /// A draft wider than the box wraps onto the next input row instead of
    /// sliding its head out of view, so the operator can read what they typed
    /// rather than only its tail.
    #[test]
    fn a_long_draft_wraps_inside_the_box() {
        let palette =
            crate::theme::builtin(crate::theme::DEFAULT_THEME, crate::theme::ThemeMode::Dark)
                .expect("theme");
        let theme = Theme {
            name: crate::theme::DEFAULT_THEME.to_string(),
            palette,
        };
        let mut composer = crate::editor::Composer::new(Path::new("."));
        composer.editor.set_text(&"abcdefghij".repeat(8));
        let rows = paint_composer(&composer, &theme, 40, 8);
        assert!(rows[2].contains("abcdefghij"), "the head stays visible");
        assert!(
            rows[3].trim_end().chars().count() > 2,
            "the draft continues on the next row: {:?}",
            rows
        );
    }

    /// The landing prompt grows with its draft the way the Session composer
    /// does, up to the TypeScript prompt's `max_height` of `max(6, height/3)`.
    #[test]
    fn the_landing_prompt_grows_with_its_draft() {
        let mut composer = crate::editor::Composer::new(Path::new("."));
        assert_eq!(composer_height(&composer, 75, 40), 3, "one row and borders");
        composer.editor.set_text(&"x".repeat(200));
        // 200 cells wrap at the 71 columns the box leaves for text.
        assert_eq!(composer_height(&composer, 75, 40), 2 + 3);
        // A tall draft stops at the cap the TS prompt uses, not a fixed eight.
        composer.editor.set_text(&"x".repeat(2000));
        assert_eq!(composer_height(&composer, 75, 12), 2 + 6);
    }

    /// The landing is the Session's screen with an empty transcript: the same
    /// columns — a sidebar above its divider on the right — the same closed
    /// composer box pinned above the facts row, and the header riding in the
    /// body until the first answer claims it. Nothing about the screen moves
    /// or restyles when the prompt is sent.
    #[test]
    fn the_landing_is_the_session_screen_with_an_empty_transcript() {
        let theme = home_theme();
        let mut shell = Shell::new(Path::new("/repo/landing"), theme.clone());
        let mut home = Home::new(theme.clone());
        home.set_workspace(PathBuf::from("/repo/landing"));
        shell.status.model = Some("glm-5".into());
        shell.status.provider = Some("zhipuai · openai-chat".into());
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(140, 30)).expect("terminal");
        terminal
            .draw(|frame| shell.render_landing(frame, &mut home))
            .expect("draw");
        let buffer = terminal.backend().buffer().clone();
        let row = |y: u16| {
            (0..140)
                .map(|x| buffer[(x, y)].symbol().to_string())
                .collect::<String>()
        };
        // The header rides in the body, top left: the mark, the build, the
        // model the next prompt would run on, the workspace.
        let banner_row = row(2);
        assert!(banner_row.contains("/\\/\\"), "{banner_row:?}");
        assert_eq!(banner_row.find('/'), Some(3), "{banner_row:?}");
        assert!(banner_row.contains('█'), "{banner_row:?}");
        assert!(row(7).contains("miao v"), "{:?}", row(7));
        assert!(row(8).contains("glm-5"), "{:?}", row(8));
        assert!(row(8).contains("zhipuai"), "{:?}", row(8));
        assert!(row(9).contains("/repo/landing"), "{:?}", row(9));
        // The right column is the Session's sidebar above its divider, not a
        // placeholder naming a session that does not exist yet.
        assert_eq!(
            buffer[(97, 10)].symbol(),
            DIVIDER_RULE,
            "the sidebar divider paints: {:?}",
            row(10)
        );
        assert!(!row(2).contains("no Session selected"));
        // The composer is the Session's closed box: a side border, the empty
        // hint one cell right of the caret's own cell inside it.
        let interior = (0..30)
            .position(|y| row(y).contains("Ask anything"))
            .expect("the landing hint paints inside the box") as u16;
        assert_eq!(
            buffer[(0, interior)].symbol(),
            "│",
            "the box's side border paints: {:?}",
            row(interior)
        );
        assert_eq!(buffer[(3, interior)].symbol(), "A");
        // The facts row sits on the window's last row and names the model,
        // exactly as a Session's does.
        assert!(row(29).contains("glm-5"), "{:?}", row(29));
        assert!(row(29).contains("miao"), "{:?}", row(29));
    }

    /// The landing box is not a one-row field: a draft with newlines in it
    /// grows the box and shows every line, which is what makes `shift+enter`
    /// (or a pasted multi-line prompt) usable before a Session exists.
    #[test]
    fn the_landing_box_shows_every_line_of_its_draft() {
        let theme = home_theme();
        let mut shell = Shell::new(Path::new("."), theme.clone());
        let mut home = Home::new(theme);
        shell
            .composer
            .editor
            .set_text("first line\nsecond line\nthird line");
        // Borders plus one row per draft line.
        assert_eq!(composer_height(&shell.composer, 120, 30), 2 + 3);
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(120, 30)).expect("terminal");
        terminal
            .draw(|frame| shell.render_landing(frame, &mut home))
            .expect("draw");
        let rows = terminal
            .backend()
            .buffer()
            .content
            .chunks(120)
            .map(|row| row.iter().map(|cell| cell.symbol()).collect::<String>())
            .collect::<Vec<_>>();
        for (offset, line) in ["first line", "second line", "third line"]
            .iter()
            .enumerate()
        {
            assert!(
                rows.iter().any(|row| row.contains(line)),
                "line {offset} of the draft is missing: {rows:?}"
            );
        }
    }

    /// A queued prompt names itself above the input, under a filled count chip:
    /// the title only carried a count, which read as a lost message.
    #[test]
    fn a_queued_prompt_is_named_above_the_input() {
        let palette =
            crate::theme::builtin(crate::theme::DEFAULT_THEME, crate::theme::ThemeMode::Dark)
                .expect("theme");
        let theme = Theme {
            name: crate::theme::DEFAULT_THEME.to_string(),
            palette,
        };
        let mut shell = Shell::new(Path::new("."), theme);
        shell.set_pending_prompts(&["finish every issue".to_string()]);
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(120, 24)).expect("terminal");
        terminal.draw(|frame| shell.render(frame)).expect("draw");
        let rows = terminal
            .backend()
            .buffer()
            .content
            .chunks(120)
            .map(|row| row.iter().map(|cell| cell.symbol()).collect::<String>())
            .collect::<Vec<_>>();
        let queued = rows
            .iter()
            .position(|row| row.contains("finish every issue"))
            .expect("the queued prompt is painted");
        let chip = rows
            .iter()
            .position(|row| row.contains("Queued (1)"))
            .expect("the queue depth is painted");
        // The count rides a filled chip: the page colour on the warning hue, so
        // a queue reads at a glance instead of as one more muted line.
        let cell = terminal
            .backend()
            .buffer()
            .cell((2, chip as u16))
            .expect("the chip's first cell");
        assert_eq!(
            cell.fg, palette.background,
            "the chip's text is the page colour"
        );
        assert_eq!(cell.bg, palette.warning, "the chip is filled");
        assert!(chip < queued, "the count sits above the prompts");
        // The idle box carries no label, so the box's own rule is what locates
        // it now.
        let input = rows
            .iter()
            .position(|row| row.trim_start().starts_with('┌'))
            .expect("the input is painted");
        assert!(queued < input, "the queue sits above the input");
    }

    #[test]
    fn the_runnable_offer_stays_inside_the_box() {
        let theme = home_theme();
        let mut shell = Shell::new(Path::new("."), theme);
        shell.composer.lang = crate::lang::Lang::En;
        shell
            .composer
            .set_hint(ComposerHint::Next("build the map dump".into()));
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(120, 24)).expect("terminal");
        terminal.draw(|frame| shell.render(frame)).expect("draw");
        let rows = terminal
            .backend()
            .buffer()
            .content
            .chunks(120)
            .map(|row| row.iter().map(|cell| cell.symbol()).collect::<String>())
            .collect::<Vec<_>>();
        let offer = rows
            .iter()
            .position(|row| row.contains("Next: build the map dump"))
            .expect("the runnable offer is painted");
        let input = rows
            .iter()
            .position(|row| row.trim_start().starts_with('┌'))
            .expect("the input is painted");
        assert!(offer > input, "the Tab-promotable offer stays in the box");
    }

    /// The queue, the input and the status strip belong to the conversation's
    /// column. Painted at the window's width, a long queued prompt and the build
    /// at the row's right edge ran under the sidebar's rule — the footer read as
    /// crossing into the sidebar.
    #[test]
    fn the_footer_band_stops_at_the_sidebar_rule() {
        let theme = home_theme();
        let mut shell = Shell::new(Path::new("."), theme);
        shell.set_pending_prompts(&[
            "a queued prompt long enough to reach the sidebar when the band is painted at the window's width, and then some more".to_string(),
        ]);
        let width = 160u16;
        let (_, sidebar) = body_columns(Rect::new(0, 0, width, 1));
        let column = sidebar.expect("the sidebar is shown").x;
        assert!(
            column < width - 1,
            "the sidebar takes columns from the band"
        );
        let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(width, 24))
            .expect("terminal");
        terminal.draw(|frame| shell.render(frame)).expect("draw");
        let buffer = terminal.backend().buffer();
        let rows = buffer.content.chunks(width as usize).collect::<Vec<_>>();
        let text = |row: &[ratatui::buffer::Cell]| {
            row.iter().map(|cell| cell.symbol()).collect::<String>()
        };
        let queued = rows
            .iter()
            .position(|row| text(row).contains("long enough to reach"))
            .expect("the queued prompt is painted");
        // The queue row and the status row live left of the sidebar's rule.
        for (y, row) in [
            (queued, rows[queued]),
            (rows.len() - 1, rows[rows.len() - 1]),
        ] {
            // The rule cell itself belongs to the sidebar; the band must not
            // paint past it.
            for (x, cell) in row.iter().enumerate().skip(column as usize + 1) {
                assert_eq!(
                    cell.symbol(),
                    " ",
                    "row {y} column {x} paints {:?} inside the sidebar's column",
                    cell.symbol()
                );
            }
        }
    }

    /// Paint the composer into a fixed frame and read its rows back as strings.
    fn paint_composer(
        composer: &crate::editor::Composer,
        theme: &Theme,
        width: u16,
        height: u16,
    ) -> Vec<String> {
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(width, height))
                .expect("terminal");
        terminal
            .draw(|frame| {
                let _ = render_composer(frame, frame.area(), composer, theme);
            })
            .expect("draw");
        terminal
            .backend()
            .buffer()
            .content
            .chunks(width as usize)
            .map(|row| row.iter().map(|cell| cell.symbol()).collect::<String>())
            .collect()
    }

    /// Paint the Session composer with its facts row and return that row: the
    /// line under the box, where the model and exceptions live.
    fn paint_composer_footer(status: &StatusStrip, leader: Option<&str>, width: u16) -> String {
        let theme = home_theme();
        let composer = crate::editor::Composer::new(Path::new("."));
        let height = 6u16;
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(width, height))
                .expect("terminal");
        terminal
            .draw(|frame| {
                let _ = render_composer(
                    frame,
                    ratatui::layout::Rect::new(0, 0, width, height - 1),
                    &composer,
                    &theme,
                );
                let mut hits = Vec::new();
                render_composer_status(
                    frame,
                    ratatui::layout::Rect::new(0, height - 1, width, 1),
                    status,
                    leader,
                    &mut hits,
                    &theme,
                );
            })
            .expect("draw");
        let last = height - 1;
        (0..width)
            .map(|x| terminal.backend().buffer()[(x, last)].symbol())
            .collect::<String>()
            .trim_end()
            .to_string()
    }

    /// Paint the composer at a fixed width and return its top border row,
    /// trimmed, so a test can read the title the box carries.
    fn draw_composer(composer: &mut crate::editor::Composer, theme: &Theme) -> String {
        let width = 40u16;
        let height = 3u16;
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(width, height))
                .expect("terminal");
        terminal
            .draw(|frame| {
                let _ = render_composer(frame, frame.area(), composer, theme);
            })
            .expect("draw");
        (0..width)
            .map(|x| terminal.backend().buffer()[(x, 0)].symbol())
            .collect::<String>()
            .trim_end()
            .to_string()
    }

    #[test]
    fn the_status_strip_carries_the_queued_count_like_the_typescript_hints() {
        let mut status = StatusStrip {
            model: Some("glm-5".into()),
            ..StatusStrip::default()
        };
        status.hints.push(StatusHint {
            text: "queued (2)".to_string(),
            warning: false,
            success: false,
            segment: None,
        });
        let painted = paint_composer_footer(&status, None, 80);
        assert!(painted.contains("queued (2)"), "{painted}");
        assert!(painted.contains("glm-5"), "{painted}");
    }

    #[test]
    fn the_status_strip_pins_the_running_build_at_its_right_edge() {
        let status = StatusStrip {
            model: Some("glm-5".into()),
            ..StatusStrip::default()
        };
        let painted = paint_composer_footer(&status, None, 80);
        let version = format!("miao {}", crate::VERSION);
        assert!(
            painted.contains(&version),
            "the facts row names the build: {painted}"
        );
        assert!(
            painted.trim_end().ends_with(version.trim()),
            "the build sits at the right edge: {painted}"
        );
    }

    /// A leader that is still waiting takes the facts row over with its
    /// chords, the way it took the strip over.
    #[test]
    fn an_armed_leader_takes_the_facts_row_over() {
        let status = StatusStrip {
            model: Some("glm-5".into()),
            ..StatusStrip::default()
        };
        let painted = paint_composer_footer(&status, Some("ctrl+x · q app exit"), 80);
        assert!(
            painted.contains("ctrl+x · q app exit"),
            "the chords paint on the border: {painted}"
        );
        assert!(
            !painted.contains("glm-5"),
            "the chords replace the facts while armed: {painted}"
        );
    }

    /// The state sits on the box's own title while the facts take the line
    /// under it: the border keeps no model, and the model no longer shares the
    /// row with the state and the interrupt chord.
    #[test]
    fn the_facts_row_sits_below_the_composer_frame() {
        let palette =
            crate::theme::builtin(crate::theme::DEFAULT_THEME, crate::theme::ThemeMode::Dark)
                .expect("theme");
        let mut shell = Shell::new(
            Path::new("."),
            Theme {
                name: crate::theme::DEFAULT_THEME.to_string(),
                palette,
            },
        );
        let transcript = Transcript {
            entries: vec![Entry::User {
                text: "question".into(),
                seq: 1,
            }],
            ..Transcript::default()
        };
        shell.set_transcript(&transcript);
        shell.composer.phase = Some("Working".into());
        shell.composer.phase_elapsed = Some("2.1m".into());
        shell.composer.phase_action = Some("Esc interrupt".into());
        shell.status.model = Some("glm-5".into());
        let height = 12u16;
        let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(60, height))
            .expect("terminal");
        terminal.draw(|frame| shell.render(frame)).expect("draw");
        let row = |y: u16| {
            (0..60u16)
                .map(|x| terminal.backend().buffer()[(x, y)].symbol())
                .collect::<String>()
        };
        let title = row(height - 4);
        assert!(
            title.contains("Working") && title.contains("Esc interrupt"),
            "the box's top-left names the state and its chord: {title:?}"
        );
        let border = row(height - 2);
        assert!(
            border.contains('└'),
            "the box's bottom border is the row above the facts: {border:?}"
        );
        assert!(
            !border.contains("glm-5"),
            "the border carries no facts: {border:?}"
        );
        let facts = row(height - 1);
        assert!(
            facts.contains("glm-5"),
            "the facts row under the box names the model: {facts:?}"
        );
        assert!(
            !facts.contains('│'),
            "the facts row is a plain line, not the box: {facts:?}"
        );
    }

    /// The facts row is never empty: it leads with the state the screen is in,
    /// even when no model has resolved yet. Without it the row painted only the
    /// build marker at its right edge, which reads as a status line that
    /// stopped working rather than a landing screen that is ready.
    #[test]
    fn the_facts_row_leads_with_its_state() {
        let theme = home_theme();
        let mut shell = Shell::new(Path::new("/repo/landing"), theme.clone());
        let mut home = Home::new(theme);
        shell.status.state = Some("Ready".into());
        shell.status.model = Some("glm-5".into());
        shell.status.hints = vec![StatusHint {
            text: "ask approval".into(),
            warning: false,
            success: false,
            segment: Some(FooterSegment::ApprovalMode),
        }];
        let height = 24u16;
        let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(80, height))
            .expect("terminal");
        terminal
            .draw(|frame| shell.render_landing(frame, &mut home))
            .expect("draw");
        let row = |y: u16| {
            (0..80u16)
                .map(|x| terminal.backend().buffer()[(x, y)].symbol())
                .collect::<String>()
        };
        let facts = row(height - 1);
        let state = facts.find("Ready").expect("the state is on the row");
        let policy = facts
            .find("ask approval")
            .expect("the policy fact is on the row");
        let model = facts.find("glm-5").expect("the model is on the row");
        assert!(
            state < policy && policy < model,
            "the row reads state, policy, then model: {facts:?}"
        );
        // An install with nothing in the catalog still says it is ready: the
        // state is the row's own fact, not a consequence of a model resolving.
        shell.status.model = None;
        shell.status.hints.clear();
        let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(80, height))
            .expect("terminal");
        terminal
            .draw(|frame| shell.render_landing(frame, &mut home))
            .expect("draw");
        let bare = {
            (0..80u16)
                .map(|x| terminal.backend().buffer()[(x, height - 1)].symbol())
                .collect::<String>()
        };
        assert!(
            bare.contains("Ready"),
            "the state survives an empty facts row: {bare:?}"
        );
    }

    /// The landing names the model on the facts row under the composer box,
    /// the row a Session's model reads on, and the header's own build line is
    /// the landing screen's build marker.
    #[test]
    fn the_landing_facts_row_names_the_model_like_a_session() {
        let theme = home_theme();
        let mut shell = Shell::new(Path::new("."), theme.clone());
        let mut home = Home::new(theme);
        shell.status.model = Some("glm-5".into());
        let height = 24u16;
        let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(60, height))
            .expect("terminal");
        terminal
            .draw(|frame| shell.render_landing(frame, &mut home))
            .expect("draw");
        let row = |y: u16| {
            (0..60u16)
                .map(|x| terminal.backend().buffer()[(x, y)].symbol())
                .collect::<String>()
        };
        // The row is a plain line under the box, not the box itself: the model
        // reads on it without a side border in the way.
        assert!(
            row(height - 1).contains("glm-5"),
            "the facts row names the model: {:?}",
            row(height - 1)
        );
        assert!(
            !row(height - 1).contains('│'),
            "the facts row is a plain line, not the box: {:?}",
            row(height - 1)
        );

        // An empty strip still paints the row: the build marker keeps its
        // place at the right edge.
        shell.status.model = None;
        let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(60, height))
            .expect("terminal");
        terminal
            .draw(|frame| shell.render_landing(frame, &mut home))
            .expect("draw");
        let empty_row = |y: u16| {
            (0..60u16)
                .map(|x| terminal.backend().buffer()[(x, y)].symbol())
                .collect::<String>()
        };
        assert!(
            empty_row(height - 1).contains("miao"),
            "the build marker survives an empty strip: {:?}",
            empty_row(height - 1)
        );
    }

    /// The landing header is the transcript's first block. The first
    /// projection appends below it instead of replacing it, so submitting does
    /// not look like a clear or a jump to another page.
    #[test]
    fn the_first_projection_keeps_the_landing_header_above_it() {
        let theme = home_theme();
        let mut shell = Shell::new(Path::new("/repo/landing"), theme.clone());
        let mut home = Home::new(theme);
        home.set_workspace(std::path::PathBuf::from("/repo/landing"));
        shell.status.model = Some("glm-5".into());
        let height = 24u16;
        let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(80, height))
            .expect("terminal");
        terminal
            .draw(|frame| shell.render_landing(frame, &mut home))
            .expect("draw");
        let rows = |terminal: &ratatui::Terminal<ratatui::backend::TestBackend>| {
            (0..height)
                .map(|y| {
                    (0..80u16)
                        .map(|x| terminal.backend().buffer()[(x, y)].symbol())
                        .collect::<String>()
                })
                .collect::<Vec<_>>()
        };
        let landing = rows(&terminal);
        let header = landing
            .iter()
            .position(|row| row.contains("miao v"))
            .expect("the landing header paints");
        assert!(landing.iter().any(|row| row.contains("/repo/landing")));
        assert!(landing.iter().any(|row| row.contains("glm-5")));

        // The first projection is one user turn. It joins the same body below
        // the header rather than claiming the body for itself.
        shell.set_transcript(&Transcript {
            entries: vec![Entry::User {
                text: "hello".into(),
                seq: 1,
            }],
            ..Transcript::default()
        });
        terminal.draw(|frame| shell.render(frame)).expect("draw");
        let after = rows(&terminal);
        let still_header = after
            .iter()
            .position(|row| row.contains("miao v"))
            .expect("the header stays on the Session screen");
        let message = after
            .iter()
            .position(|row| row.contains("hello"))
            .expect("the first message paints");
        assert_eq!(still_header, header, "the header does not move: {after:?}");
        assert!(
            message > still_header,
            "the message joins below the header: {after:?}"
        );
    }

    #[test]
    fn a_running_tool_rides_the_tail_as_one_spinner_row() {
        let palette =
            crate::theme::builtin(crate::theme::DEFAULT_THEME, crate::theme::ThemeMode::Dark)
                .expect("theme");
        let mut shell = Shell::new(
            Path::new("."),
            Theme {
                name: crate::theme::DEFAULT_THEME.to_string(),
                palette,
            },
        );
        let transcript = Transcript {
            entries: vec![
                Entry::User {
                    text: "question".into(),
                    seq: 1,
                },
                Entry::Assistant {
                    agent: None,
                    model: None,
                    parts: vec![Part::Text("answer. ".repeat(90).trim_end().into())],
                },
            ],
            ..Transcript::default()
        };
        shell.set_transcript(&transcript);
        shell.set_running_tool(Some("bash".into()));
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(60, 12)).expect("terminal");
        terminal
            .draw(|frame| shell.transcript.render(frame, frame.area()))
            .expect("draw");
        let text = |terminal: &ratatui::Terminal<ratatui::backend::TestBackend>| {
            (0..12)
                .map(|y| {
                    (0..60)
                        .map(|x| {
                            terminal
                                .backend()
                                .buffer()
                                .cell(ratatui::prelude::Position::new(x, y))
                                .map(|cell| cell.symbol().to_string())
                                .unwrap_or_default()
                        })
                        .collect::<String>()
                })
                .collect::<Vec<_>>()
        };
        let rows = text(&terminal);
        assert!(
            rows.iter().any(|row| row.contains("running bash")),
            "{rows:?}"
        );
        // Scrolling back detaches from the tail, and the row belongs to the
        // tail: history keeps the rows the run has already produced.
        shell.scroll_transcript(-5);
        terminal
            .draw(|frame| shell.transcript.render(frame, frame.area()))
            .expect("draw");
        assert!(
            !text(&terminal)
                .iter()
                .any(|row| row.contains("running bash")),
            "{:?}",
            text(&terminal)
        );
    }

    /// A compaction pass names itself where the conversation is, not only in
    /// the strip: the summary runs on its own model calls, and an unmoving
    /// transcript read as a stalled turn.
    #[test]
    fn a_compacting_pass_names_itself_at_the_tail() {
        let mut shell = Shell::new(Path::new("/tmp/pane-test"), home_theme());
        let transcript = Transcript {
            entries: vec![Entry::User {
                text: "question".into(),
                seq: 1,
            }],
            ..Transcript::default()
        };
        shell.set_transcript(&transcript);
        shell.set_running_compaction(Some(CompactionView::new(2, 3, String::new())));
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(60, 12)).expect("terminal");
        terminal
            .draw(|frame| shell.transcript.render(frame, frame.area()))
            .expect("draw");
        let rows = |terminal: &ratatui::Terminal<ratatui::backend::TestBackend>| {
            (0..12)
                .map(|y| {
                    (0..60)
                        .map(|x| {
                            terminal
                                .backend()
                                .buffer()
                                .cell(ratatui::prelude::Position::new(x, y))
                                .map(|cell| cell.symbol().to_string())
                                .unwrap_or_default()
                        })
                        .collect::<String>()
                })
                .collect::<Vec<_>>()
        };
        let painted = rows(&terminal);
        assert!(
            painted
                .iter()
                .any(|row| row.contains("compacting context 2/3")),
            "{painted:?}"
        );
        // The pass ended, so the row goes with it; the finished banner is the
        // projection's job, not this row's.
        shell.set_running_compaction(None);
        terminal
            .draw(|frame| shell.transcript.render(frame, frame.area()))
            .expect("draw");
        assert!(
            !rows(&terminal)
                .iter()
                .any(|row| row.contains("compacting context")),
            "{:?}",
            rows(&terminal)
        );
    }

    /// The tail row names the scale and how long the pass has been running, so
    /// a six-minute summary reads as progress instead of a stalled turn.
    #[test]
    fn a_compacting_pass_names_its_scale_and_elapsed_time() {
        let mut shell = Shell::new(Path::new("/tmp/pane-test"), home_theme());
        let mut view = CompactionView::new(
            1,
            1,
            "240 messages · 910.0k/934.0k tokens · threshold".into(),
        );
        view.since = Instant::now() - Duration::from_secs(366);
        shell.set_running_compaction(Some(view));
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(120, 12)).expect("terminal");
        terminal
            .draw(|frame| shell.transcript.render(frame, frame.area()))
            .expect("draw");
        let text = (0..12)
            .map(|y| {
                (0..120)
                    .map(|x| {
                        terminal
                            .backend()
                            .buffer()
                            .cell(ratatui::prelude::Position::new(x, y))
                            .map(|cell| cell.symbol().to_string())
                            .unwrap_or_default()
                    })
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n");
        assert!(text.contains("compacting context 1/1"), "{text}");
        assert!(text.contains("6m"), "{text}");
        assert!(text.contains("240 messages"), "{text}");
        assert!(text.contains("910.0k/934.0k tokens"), "{text}");
    }

    /// A finished answer must not disappear under a reader who is in history.
    /// The commit clears the streamed draft, and the projection that carries
    /// the same words used to be held until the reader pressed End: a
    /// transcript whose tail the viewport still covered went blank where the
    /// answer had just streamed. A projection that only appends to the loaded
    /// entries drops no page, so it paints in place.
    #[test]
    fn a_committed_answer_keeps_painting_while_the_reader_is_in_history() {
        let mut shell = Shell::new(Path::new("/tmp/pane-test"), home_theme());
        let opening = Transcript {
            entries: vec![
                Entry::User {
                    text: "question".into(),
                    seq: 1,
                },
                Entry::Assistant {
                    agent: None,
                    model: None,
                    parts: vec![Part::Text("answer. ".repeat(40).trim_end().into())],
                },
            ],
            ..Transcript::default()
        };
        shell.set_transcript(&opening);
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(40, 12)).expect("terminal");
        terminal.draw(|frame| shell.render(frame)).expect("draw");
        // The answer streams into the tail, and the operator wheels back a
        // notch while it is still provisional.
        let answer = "the committed answer ".repeat(8).trim_end().to_string();
        shell.set_draft(&[DraftPart::Text(answer.clone())]);
        terminal.draw(|frame| shell.render(frame)).expect("draw");
        assert!(
            painted_rows(&terminal)
                .iter()
                .any(|row| row.contains("the committed answer")),
            "the streamed draft is on screen: {:?}",
            painted_rows(&terminal)
        );
        shell.scroll_transcript(-3);
        assert!(!shell.following(), "the wheel detaches");
        // The message commits: the draft is cleared first, then the projection
        // carrying the same words as an entry arrives.
        shell.set_draft(&[]);
        let mut committed = opening.clone();
        committed.entries.push(Entry::Assistant {
            agent: None,
            model: None,
            parts: vec![Part::Text(answer)],
        });
        shell.set_transcript(&committed);
        terminal.draw(|frame| shell.render(frame)).expect("draw");
        let painted = painted_rows(&terminal);
        assert!(
            painted
                .iter()
                .any(|row| row.contains("the committed answer")),
            "the finished answer vanished from the transcript: {painted:?}"
        );
    }

    /// A detached viewport outlived the rows its offset was measured against:
    /// switching into a shorter Session lands a shorter transcript in the same
    /// pane while the reader stays where the old rows left them. Rendering used
    /// to start at `scroll.min(rows - 1)` without clamping the offset, which
    /// painted one row at the top and left the rest of the viewport blank. The
    /// paint now clamps the detached offset to the rows it wrapped.
    #[test]
    fn a_detached_viewport_past_the_new_rows_paints_the_tail() {
        let mut shell = Shell::new(Path::new("/tmp/pane-test"), home_theme());
        let mut long = Transcript::default();
        for index in 0..40 {
            long.entries.push(Entry::User {
                text: format!("message {index}"),
                seq: index + 1,
            });
        }
        shell.set_transcript(&long);
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(40, 12)).expect("terminal");
        terminal.draw(|frame| shell.render(frame)).expect("draw");
        shell.scroll_transcript(-5);
        assert!(!shell.following(), "the wheel detaches");
        // The rows shrink under the reader, as a Session switch does, while the
        // stored offset still belongs to the old rows.
        let short = Transcript {
            entries: vec![
                Entry::User {
                    text: "alpha".into(),
                    seq: 1,
                },
                Entry::User {
                    text: "beta".into(),
                    seq: 2,
                },
            ],
            ..Transcript::default()
        };
        shell.apply_transcript(&short);
        shell.transcript.follow = false;
        shell.transcript.scroll = 500;
        terminal.draw(|frame| shell.render(frame)).expect("draw");
        let painted = painted_rows(&terminal);
        assert!(
            painted.iter().any(|row| row.contains("alpha")),
            "a stale offset skipped the transcript it no longer fits: {painted:?}"
        );
    }

    fn painted_rows(terminal: &ratatui::Terminal<ratatui::backend::TestBackend>) -> Vec<String> {
        let area = terminal.backend().buffer().area;
        (0..area.height)
            .map(|y| {
                (0..area.width)
                    .map(|x| {
                        terminal
                            .backend()
                            .buffer()
                            .cell(ratatui::prelude::Position::new(x, y))
                            .map(|cell| cell.symbol().to_string())
                            .unwrap_or_default()
                    })
                    .collect::<String>()
            })
            .collect()
    }

    /// Active children paint as one block each: title, live clock and tokens,
    /// then the tail of their tool calls. The blocks sit above the single
    /// running-tool row, so the host row still names what this Session does.
    #[test]
    fn active_children_paint_as_dashboard_blocks_above_the_running_tool() {
        let mut shell = Shell::new(Path::new("."), home_theme());
        shell.set_transcript(&Transcript::default());
        shell.set_subagents(&[
            crate::event::SubagentRow {
                id: "child-1".into(),
                title: "Explore fusion/mapping/nav".into(),
                busy: true,
                started_at_ms: Some(now_ms().saturating_sub(73_000)),
                idle_ms: Some(600_000),
                stalled: true,
                messages: 2,
                explore: true,
                tokens: 69_600,
                tools: vec![
                    crate::event::SubagentTool {
                        name: "read_file".into(),
                        detail: "robot/local_vlm/README.md".into(),
                        state: "completed".into(),
                    },
                    crate::event::SubagentTool {
                        name: "grep".into(),
                        detail: "semantic in server/internal/http".into(),
                        state: "dispatched".into(),
                    },
                ],
            },
            crate::event::SubagentRow {
                id: "child-2".into(),
                title: "Explore glasses/AI interaction".into(),
                busy: true,
                started_at_ms: Some(now_ms().saturating_sub(55_000)),
                idle_ms: None,
                stalled: false,
                messages: 1,
                explore: true,
                tokens: 34_200,
                tools: vec![crate::event::SubagentTool {
                    name: "list_files".into(),
                    detail: "server/internal/agent".into(),
                    state: "planned".into(),
                }],
            },
        ]);
        shell.set_running_tool(Some("bash".into()));
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(80, 16)).expect("terminal");
        terminal
            .draw(|frame| shell.transcript.render(frame, frame.area()))
            .expect("draw");
        let rows = (0..16)
            .map(|y| {
                (0..80)
                    .map(|x| {
                        terminal
                            .backend()
                            .buffer()
                            .cell(ratatui::prelude::Position::new(x, y))
                            .map(|cell| cell.symbol().to_string())
                            .unwrap_or_default()
                    })
                    .collect::<String>()
            })
            .collect::<Vec<_>>();
        assert!(
            rows.iter()
                .any(|row| row.contains("EXPLORE") && row.contains("Explore fusion/mapping/nav")),
            "{rows:?}"
        );
        assert!(
            rows.iter().any(
                |row| row.contains("EXPLORE") && row.contains("Explore glasses/AI interaction")
            ),
            "{rows:?}"
        );
        assert!(
            rows.iter()
                .any(|row| row.contains("running ") && row.contains("69.6k tokens")),
            "{rows:?}"
        );
        assert!(
            rows.iter().any(|row| row.contains("no progress 10m 00s")),
            "a stalled child is named as such: {rows:?}"
        );
        assert!(
            rows.iter()
                .any(|row| row.contains("READ robot/local_vlm/README.md")),
            "{rows:?}"
        );
        assert!(
            rows.iter()
                .any(|row| row.contains("SEARCH semantic in server/internal/http")),
            "{rows:?}"
        );
        let block = rows
            .iter()
            .position(|row| row.contains("EXPLORE"))
            .expect("block");
        let running = rows
            .iter()
            .position(|row| row.contains("running bash"))
            .expect("running tool");
        assert!(
            block < running,
            "dashboard sits above the running row: {rows:?}"
        );
    }

    /// The in-flight call's row never passes the wrapper that clips completed
    /// rows, so a long label used to ride the tail across the divider into the
    /// sidebar column. The painted row ends inside the transcript column, at
    /// the ellipsis `fit` writes for a clip, and the sidebar's rule keeps its
    /// own cell.
    #[test]
    fn a_long_running_tool_label_clips_to_the_transcript_column() {
        let palette =
            crate::theme::builtin(crate::theme::DEFAULT_THEME, crate::theme::ThemeMode::Dark)
                .expect("theme");
        let mut shell = Shell::new(
            Path::new("."),
            Theme {
                name: crate::theme::DEFAULT_THEME.to_string(),
                palette,
            },
        );
        let transcript = Transcript {
            entries: vec![
                Entry::User {
                    text: "question".into(),
                    seq: 1,
                },
                Entry::Assistant {
                    agent: None,
                    model: None,
                    parts: vec![Part::Text("answer. ".repeat(90).trim_end().into())],
                },
            ],
            ..Transcript::default()
        };
        shell.set_transcript(&transcript);
        let label = "巡检 4 个从零子会话(TOOL-01 · 分支 · worktrees)".repeat(6);
        shell.set_running_tool(Some(label));
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(120, 24)).expect("terminal");
        terminal.draw(|frame| shell.render(frame)).expect("draw");
        let rows = (0..24)
            .map(|y| {
                (0..120)
                    .map(|x| {
                        terminal
                            .backend()
                            .buffer()
                            .cell(ratatui::prelude::Position::new(x, y))
                            .map(|cell| cell.symbol().to_string())
                            .unwrap_or_default()
                    })
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();
        // On a 120-column window the transcript ends on column 76 and the
        // sidebar's rule sits on 77: exactly the boundary the row crossed.
        let (y, row) = rows
            .iter()
            .enumerate()
            .find(|(_, row)| row[..77].concat().contains("running"))
            .expect("the spinner row is painted");
        let left = row[..77].concat();
        assert!(
            left.trim_end().ends_with('…'),
            "the label clips at the column edge: {left:?}"
        );
        assert_eq!(
            row[77], DIVIDER_RULE,
            "the sidebar's rule keeps its cell: row {y}"
        );
    }

    #[test]
    fn thinking_folds_away_once_the_step_has_prose() {
        // The TS default ("hide") drops reasoning that produced prose; a step
        // with no text keeps one duration header so a model that narrates
        // between tools still reads as having thought.
        let palette =
            crate::theme::builtin(crate::theme::DEFAULT_THEME, crate::theme::ThemeMode::Dark)
                .expect("theme");
        let theme = Theme {
            name: crate::theme::DEFAULT_THEME.to_string(),
            palette,
        };
        let reasoning = Part::Reasoning(crate::session::Reasoning {
            text: "**Plan**\n\nread the files first".into(),
            created_ms: Some(1_000),
            completed_ms: Some(4_200),
        });
        let rendered = |parts: Vec<Part>| {
            transcript_lines(
                &Transcript {
                    entries: vec![Entry::Assistant {
                        agent: None,
                        model: None,
                        parts,
                    }],
                    ..Transcript::default()
                },
                &theme,
                false,
                None,
            )
            .rows
            .iter()
            .map(|row| {
                row.line
                    .spans
                    .iter()
                    .map(|span| span.content.as_ref())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
        };
        let with_prose = rendered(vec![reasoning.clone(), Part::Text("the answer".into())]);
        assert!(
            with_prose
                .iter()
                .all(|line| !line.contains("Thought") && !line.contains("Plan")),
            "{with_prose:?}"
        );
        let without_prose = rendered(vec![reasoning]);
        let header = without_prose
            .iter()
            .find(|line| line.contains("Plan"))
            .expect("the step without prose keeps its thinking header");
        assert!(header.contains("Thought for 3.2s"), "{header}");
    }

    #[test]
    fn a_reasoning_summary_prefers_the_bold_title() {
        // OpenAI-style summaries open with a bolded title block; the header
        // names that instead of the body's first line.
        assert_eq!(
            reasoning_title("**Plan**\n\nbody"),
            Some("Plan".to_string())
        );
        assert_eq!(reasoning_title("not closed **"), None);
        assert_eq!(
            reasoning_summary("plain first line\nsecond"),
            "plain first line"
        );
    }

    #[test]
    fn a_failed_turn_renders_its_message_as_an_error_line() {
        let palette =
            crate::theme::builtin(crate::theme::DEFAULT_THEME, crate::theme::ThemeMode::Dark)
                .expect("theme");
        let theme = Theme {
            name: crate::theme::DEFAULT_THEME.to_string(),
            palette,
        };
        let transcript = Transcript {
            entries: vec![Entry::Error {
                message: "provider unavailable".into(),
            }],
            ..Transcript::default()
        };
        let lines = transcript_lines(&transcript, &theme, false, None).rows;
        assert_eq!(row_text(&lines[2]), "✗ provider unavailable");
        assert_eq!(lines[2].line.spans[0].style.fg, Some(theme.palette.error));
    }

    #[test]
    fn an_interrupted_turn_says_so_and_names_its_origin() {
        let palette =
            crate::theme::builtin(crate::theme::DEFAULT_THEME, crate::theme::ThemeMode::Dark)
                .expect("theme");
        let theme = Theme {
            name: crate::theme::DEFAULT_THEME.to_string(),
            palette,
        };
        let transcript = Transcript {
            entries: vec![Entry::Interrupted {
                by: Some("operator".into()),
            }],
            ..Transcript::default()
        };
        let lines = transcript_lines(&transcript, &theme, false, None).rows;
        assert_eq!(
            row_text(&lines[2]),
            "⏹ Interrupted · stopped by the operator (Esc). Nothing is running now; send a message to continue."
        );
        assert_eq!(lines[2].line.spans[0].style.fg, Some(theme.palette.warning));
        // An origin this build has not learned yet is printed as recorded.
        assert!(interrupt_reason(Some("remote")).contains("remote"));
        // A stop the engine decided on names itself instead of reading like a
        // dead turn: these two are why a stalled ledger used to look like nothing.
        assert!(interrupt_reason(Some("lease_lost")).contains("another window"));
        assert!(interrupt_reason(Some("lease_unavailable")).contains("could not be renewed"));
        assert!(interrupt_reason(None).contains("send a message to continue"));
    }

    #[test]
    fn the_last_response_is_the_newest_assistant_text() {
        let palette =
            crate::theme::builtin(crate::theme::DEFAULT_THEME, crate::theme::ThemeMode::Dark)
                .expect("theme");
        let mut shell = Shell::new(
            Path::new("."),
            Theme {
                name: crate::theme::DEFAULT_THEME.to_string(),
                palette,
            },
        );
        let transcript = Transcript {
            entries: vec![
                Entry::Assistant {
                    agent: None,
                    model: None,
                    parts: vec![Part::Text("first".into())],
                },
                Entry::User {
                    text: "question".into(),
                    seq: 3,
                },
                Entry::Assistant {
                    agent: None,
                    model: None,
                    parts: vec![
                        Part::Reasoning(crate::session::Reasoning {
                            text: "thinking".into(),
                            created_ms: None,
                            completed_ms: None,
                        }),
                        Part::Text("second".into()),
                    ],
                },
            ],
            ..Transcript::default()
        };
        shell.set_transcript(&transcript);
        assert_eq!(shell.last_response().as_deref(), Some("second"));
        assert_eq!(
            Shell::new(Path::new("."), shell.theme().clone()).last_response(),
            None
        );
    }

    #[test]
    fn the_status_line_lines_up_with_the_body() {
        // The TS status line starts two cells in from the edge, whatever the
        // body or the sidebar is doing beside it.
        let theme = Theme {
            name: crate::theme::DEFAULT_THEME.to_string(),
            palette: crate::theme::builtin(
                crate::theme::DEFAULT_THEME,
                crate::theme::ThemeMode::Dark,
            )
            .expect("theme"),
        };
        let mut shell = Shell::new(Path::new("."), theme);
        shell.status.model = Some("fake/model".into());
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(200, 20)).expect("terminal");
        terminal.draw(|frame| shell.render(frame)).expect("draw");
        let buffer = terminal.backend().buffer();
        let area = buffer.area;
        let status = buffer
            .content
            .chunks(area.width as usize)
            .last()
            .expect("the facts row under the box");
        let first = status
            .iter()
            .position(|cell| !cell.symbol().trim().is_empty())
            .expect("the model is painted");
        assert_eq!(
            first, 2,
            "the facts row starts two cells in from the edge, as the TS one does"
        );
        assert!(
            status
                .iter()
                .map(|cell| cell.symbol())
                .collect::<String>()
                .contains("fake/model"),
            "and it is still painted"
        );
    }

    #[test]
    fn the_body_fills_the_window() {
        // The prose keeps everything the sidebar does not: a capped, centred
        // column left a band of empty cells on both sides of a wide terminal.
        let area = Rect::new(0, 0, 200, 20);
        let (prose, sidebar) = body_columns(area);
        let sidebar = sidebar.expect("wide enough for both");
        assert_eq!(prose.x, 0, "the prose starts at the window's edge");
        // One column for the rule and one empty column left of it.
        assert_eq!(prose.width, 200 - SIDEBAR_WIDTH - 2);
        assert_eq!(sidebar.width, SIDEBAR_WIDTH + 1);
        assert_eq!(
            sidebar.x,
            prose.right() + 1,
            "one empty column, then the sidebar on the divider column"
        );
        assert_eq!(sidebar.right(), area.right(), "and it holds the right edge");
    }

    #[test]
    fn a_narrow_body_still_gives_the_sidebar_its_columns() {
        // Below the width that holds both with air between them, the sidebar
        // takes its columns from the right and the prose uses what is left.
        let area = Rect::new(0, 0, 120, 20);
        let (prose, sidebar) = body_columns(area);
        let sidebar = sidebar.expect("120 columns show it");
        // The sidebar starts on the divider column and owns it: a column
        // belonging to neither pane kept the terminal's default background.
        // The empty column left of the rule is the divider's, not the prose's.
        assert_eq!(sidebar.x, prose.right() + 1);
        // The divider column is the sidebar's, so its rectangle is one wider
        // than the content column it holds.
        assert_eq!(sidebar.width, SIDEBAR_WIDTH + 1);
        assert_eq!(prose.width, 120 - SIDEBAR_WIDTH - 2);
        // A body narrower than the threshold has no sidebar at all.
        let (prose, sidebar) = body_columns(Rect::new(0, 0, 99, 20));
        assert!(sidebar.is_none());
        assert_eq!(prose.width, 99);
    }

    /// The sidebar owns its column for the window's whole height: the rule used
    /// to stop where the footer band began, so the column read as ending in
    /// mid-air above the input.
    #[test]
    fn the_sidebar_rule_runs_to_the_last_row() {
        let theme = home_theme();
        let mut shell = Shell::new(Path::new("."), theme);
        let width = 160u16;
        let height = 24u16;
        let column = body_columns(Rect::new(0, 0, width, 1))
            .1
            .expect("the sidebar is shown")
            .x;
        let border = shell.transcript.theme.palette.border;
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(width, height))
                .expect("terminal");
        terminal.draw(|frame| shell.render(frame)).expect("draw");
        let buffer = terminal.backend().buffer();
        let rows = buffer.content.chunks(width as usize).collect::<Vec<_>>();
        for (y, row) in rows.iter().enumerate() {
            assert_eq!(
                row[column as usize].symbol(),
                DIVIDER_RULE,
                "row {y} column {column} is the sidebar's rule"
            );
            assert_eq!(
                row[column as usize].fg, border,
                "row {y} draws the rule in a text colour rather than the border's"
            );
        }
    }

    /// A transcript row used to run right up to the rule. A glyph in that last
    /// column that the terminal lays out two columns wide then covered it: on
    /// Windows the rule came back broken. Rows now end a column short of it.
    #[test]
    fn transcript_rows_stop_one_column_short_of_the_rule() {
        let theme = home_theme();
        let mut shell = Shell::new(Path::new("."), theme);
        shell.set_transcript(&Transcript {
            entries: vec![Entry::User {
                text: "a ".repeat(400),
                seq: 1,
            }],
            ..Transcript::default()
        });
        let width = 160u16;
        let column = body_columns(Rect::new(0, 0, width, 1))
            .1
            .expect("the sidebar is shown")
            .x;
        let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(width, 24))
            .expect("terminal");
        terminal.draw(|frame| shell.render(frame)).expect("draw");
        // The transcript is laid out to stop there, not painted across and
        // erased afterwards.
        assert_eq!(
            shell.transcript.area.right(),
            column - 1,
            "the transcript is laid out over the column beside the rule"
        );
        let buffer = terminal.backend().buffer();
        let rows = buffer.content.chunks(width as usize).collect::<Vec<_>>();
        assert!(
            rows.iter()
                .any(|row| row[(column - 2) as usize].symbol() != " "),
            "no row reaches the conversation's last column"
        );
        for (y, row) in rows.iter().enumerate() {
            assert_eq!(
                row[(column - 1) as usize].symbol(),
                " ",
                "row {y} prints beside the rule"
            );
            assert_eq!(
                row[column as usize].symbol(),
                DIVIDER_RULE,
                "row {y} lost the rule"
            );
        }
    }

    #[test]
    fn a_wide_frame_closes_the_input_box_at_the_sidebar_rule() {
        // The composer is a named box inside the conversation's column: it opens
        // on the window's first column and closes on that column's last one,
        // because the sidebar owns everything to its right. Painted corner to
        // corner it ran under the sidebar's rule and read as crossing into it.
        let theme = Theme {
            name: crate::theme::DEFAULT_THEME.to_string(),
            palette: crate::theme::builtin(
                crate::theme::DEFAULT_THEME,
                crate::theme::ThemeMode::Dark,
            )
            .expect("theme"),
        };
        let mut shell = Shell::new(Path::new("."), theme);
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(200, 20)).expect("terminal");
        terminal.draw(|frame| shell.render(frame)).expect("draw");
        let buffer = terminal.backend().buffer();
        let rows = buffer.content.chunks(200).collect::<Vec<_>>();
        let placeholder = rows
            .iter()
            .position(|row| {
                row.iter()
                    .map(|cell| cell.symbol())
                    .collect::<String>()
                    .contains("Ask anything")
            })
            .expect("the composer is painted");
        let column = body_columns(Rect::new(0, 0, 200, 1)).0.width as usize;
        let top = &rows[placeholder - 1];
        assert_eq!(top[0].symbol(), "┌", "the box opens on the window's edge");
        assert_eq!(
            top[column - 1].symbol(),
            "┐",
            "and closes at the conversation column's last cell"
        );
        assert_ne!(
            top[199].symbol(),
            "┐",
            "the sidebar's column is not the box's to close"
        );
    }

    /// The composer must start on the same column as the text it answers. It
    /// used to be centred over the window, so on any frame wide enough for the
    /// sidebar the input sat ~20 columns to the right of the transcript.
    #[test]
    fn the_input_starts_on_the_transcripts_column() {
        let theme = Theme {
            name: crate::theme::DEFAULT_THEME.to_string(),
            palette: crate::theme::builtin(
                crate::theme::DEFAULT_THEME,
                crate::theme::ThemeMode::Dark,
            )
            .expect("theme"),
        };
        let mut shell = Shell::new(Path::new("."), theme);
        shell.set_transcript(&Transcript {
            entries: vec![Entry::User {
                text: "hello".into(),
                seq: 1,
            }],
            ..Transcript::default()
        });
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(200, 24)).expect("terminal");
        terminal.draw(|frame| shell.render(frame)).expect("draw");
        let buffer = terminal.backend().buffer();
        let rows = buffer.content.chunks(200).collect::<Vec<_>>();
        let column_of = |needle: &str| {
            rows.iter()
                .find(|row| {
                    row.iter()
                        .map(|cell| cell.symbol())
                        .collect::<String>()
                        .contains(needle)
                })
                .map(|row| {
                    row.iter()
                        .position(|cell| cell.symbol() != " ")
                        .expect("a painted cell")
                })
                .expect("the row is painted")
        };
        // The transcript and the composer share their left edge: the box opens
        // on the window's first column and so does the transcript's `❯`, so the
        // text an operator typed sits directly above the box they type into.
        let input = column_of("┌");
        let marker = column_of("❯");
        assert_eq!(input, 0, "the composer box opens on the window edge");
        assert_eq!(marker, 0, "and the transcript starts on that same column");
    }

    #[test]
    fn a_wide_frame_keeps_the_transcript_at_a_readable_measure() {
        // A 200-column terminal should give the prose margins rather than
        // 200-column lines: the same rule the session list follows.
        let theme = Theme {
            name: crate::theme::DEFAULT_THEME.to_string(),
            palette: crate::theme::builtin(
                crate::theme::DEFAULT_THEME,
                crate::theme::ThemeMode::Dark,
            )
            .expect("theme"),
        };
        let mut shell = Shell::new(Path::new("."), theme);
        shell.set_transcript(&Transcript {
            entries: vec![Entry::User {
                text: "a sentence long enough to need the whole measure of the column".into(),
                seq: 1,
            }],
            ..Transcript::default()
        });
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(200, 10)).expect("terminal");
        terminal
            .draw(|frame| shell.transcript.render(frame, frame.area()))
            .expect("draw");
        // The transcript owns the whole area it is given: text may paint anywhere
        // in it, and nothing spills past its right edge.
        let buffer = terminal.backend().buffer();
        let painted = buffer
            .content
            .iter()
            .enumerate()
            .filter(|(_, cell)| cell.symbol() != " ")
            .map(|(index, _)| index % 200)
            .max()
            .expect("the sentence is painted");
        assert!(painted < 200, "the text stays inside the window");
        let painted = buffer
            .content
            .iter()
            .map(|cell| cell.symbol())
            .collect::<String>();
        assert!(
            painted.contains("a sentence long enough"),
            "the text is still painted: {painted}"
        );
    }

    #[test]
    fn prose_wrap_continuations_keep_the_bullet_indent() {
        // The TS TextPart wraps its markdown inside a container indented under
        // the `● ` bullet: every wrapped row — first and continuation alike —
        // keeps the text inside the same width, and continuations start at the
        // bullet column, never at column zero.
        let palette =
            crate::theme::builtin(crate::theme::DEFAULT_THEME, crate::theme::ThemeMode::Dark)
                .expect("theme");
        let theme = Theme {
            name: crate::theme::DEFAULT_THEME.to_string(),
            palette,
        };
        let rows = wrap_rows(&prose_lines("word ".repeat(30).trim_end(), &theme), 30);
        assert!(rows.len() > 1, "the prose wraps: {:?}", line_texts(&rows));
        let painted = line_texts(&rows);
        assert!(painted[0].starts_with("● "), "{painted:?}");
        for row in &painted[1..] {
            // The two hanging cells are blank on continuations, so the text
            // starts at the bullet's text column rather than at column zero.
            assert!(
                row.starts_with("  "),
                "a continuation row hangs under the bullet column: {row:?}"
            );
        }
        // Every row keeps its text inside the container width: the bullet's
        // two cells plus the wrap budget, never the full row width.
        let body_width = 30 - 2;
        for row in &painted {
            let text: String = row.chars().skip(2).collect();
            let text = text.trim_end();
            assert!(
                UnicodeWidthStr::width(text) <= body_width,
                "row text exceeds the container budget: {row:?}"
            );
        }
    }

    #[test]
    fn a_long_prompt_wraps_under_the_panel_edge_without_repeating_the_marker() {
        // The TS prompt panel paints `❯ ` once, before the first row; wrapped
        // and multi-line continuations start at the marker column with the
        // panel edge and background intact.
        let palette =
            crate::theme::builtin(crate::theme::DEFAULT_THEME, crate::theme::ThemeMode::Dark)
                .expect("theme");
        let theme = Theme {
            name: crate::theme::DEFAULT_THEME.to_string(),
            palette,
        };
        let transcript = Transcript {
            entries: vec![Entry::User {
                text: "please check whether ".to_string()
                    + &"the build ".repeat(12)
                    + "is reproducible",
                seq: 1,
            }],
            ..Transcript::default()
        };
        let rows = transcript_lines(&transcript, &theme, false, None).rows;
        let wrapped = wrap_rows(&rows, 30);
        let painted = line_texts(&wrapped);
        let marker_rows = painted
            .iter()
            .filter(|row| row.contains("❯"))
            .collect::<Vec<_>>();
        assert_eq!(
            marker_rows.len(),
            1,
            "the ❯ marker leads exactly one row: {painted:?}"
        );
        let text_rows = painted
            .iter()
            .filter(|row| row.contains("build") || row.contains("please"))
            .collect::<Vec<_>>();
        assert!(text_rows.len() > 1, "the prompt wraps: {painted:?}");
        for row in &text_rows[1..] {
            assert!(
                row.starts_with("  "),
                "a continuation hangs under the marker column: {row:?}"
            );
        }
        for line in wrapped.iter().filter(|line| !line.spans.is_empty()) {
            assert_eq!(
                line.style.bg,
                Some(palette.surface),
                "the prompt band survives every wrapped row: {:?}",
                line_texts(std::slice::from_ref(line))
            );
        }
    }

    /// The band is a row background, not a span tint: the renderer paints it
    /// out to the pane's last column, so the prompt reads as one block the way
    /// the reference layout's input box does.
    #[test]
    fn the_prompt_band_reaches_the_pane_edge() {
        let palette =
            crate::theme::builtin(crate::theme::DEFAULT_THEME, crate::theme::ThemeMode::Dark)
                .expect("theme");
        let theme = Theme {
            name: crate::theme::DEFAULT_THEME.to_string(),
            palette,
        };
        let transcript = Transcript {
            entries: vec![Entry::User {
                text: "short".into(),
                seq: 1,
            }],
            ..Transcript::default()
        };
        let width = 40u16;
        let rows = transcript_lines(&transcript, &theme, false, None).rows;
        let mut pane = TranscriptPane::new(theme);
        pane.set_rows(rows);
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(width, 6)).expect("terminal");
        terminal
            .draw(|frame| pane.render(frame, frame.area()))
            .expect("draw");
        let buffer = terminal.backend().buffer();
        let cell = |x: u16, y: u16| buffer.cell(ratatui::prelude::Position::new(x, y));
        let prompt_row = (0..6)
            .find(|y| (0..width).any(|x| cell(x, *y).is_some_and(|c| c.symbol() == "❯")))
            .expect("the prompt is painted");
        let row = (0..width)
            .map(|x| {
                cell(x, prompt_row)
                    .map(|c| c.symbol().to_string())
                    .unwrap_or_default()
            })
            .collect::<String>();
        assert!(row.trim_start().starts_with("❯ short"), "{row:?}");
        assert_eq!(
            cell(width - 1, prompt_row).map(|c| c.bg),
            Some(palette.surface),
            "the band reaches the pane's last column"
        );
    }

    #[test]
    fn the_thought_header_clips_instead_of_folding() {
        // TS ReasoningHeader is `wrapMode="none"`: a long summary is cut at the
        // row, never folded into a second line.
        let palette =
            crate::theme::builtin(crate::theme::DEFAULT_THEME, crate::theme::ThemeMode::Dark)
                .expect("theme");
        let theme = Theme {
            name: crate::theme::DEFAULT_THEME.to_string(),
            palette,
        };
        let reasoning = Part::Reasoning(crate::session::Reasoning {
            text: "a very long thought that will not fit".into(),
            created_ms: None,
            completed_ms: None,
        });
        let transcript = Transcript {
            entries: vec![Entry::Assistant {
                agent: None,
                model: None,
                parts: vec![reasoning],
            }],
            ..Transcript::default()
        };
        let rows = transcript_lines(&transcript, &theme, false, None).rows;
        let header = rows
            .iter()
            .find(|row| {
                row.line
                    .spans
                    .iter()
                    .any(|span| span.content.contains("Thought"))
            })
            .expect("the thought header is projected");
        assert!(!header.wrap, "the header clips, it never folds");
        let wrapped = wrap_rows(&rows, 20);
        assert_eq!(
            wrapped.len(),
            rows.len(),
            "clipping adds no rows: {:?}",
            line_texts(&wrapped)
        );
    }

    #[test]
    fn the_phase_row_right_aligns_the_elapsed_time_like_the_typescript_row() {
        // The elapsed time rides the phase it measures, inside the composer's
        // title: one fact on one line, in the box the operator is typing into.
        let palette =
            crate::theme::builtin(crate::theme::DEFAULT_THEME, crate::theme::ThemeMode::Dark)
                .expect("theme");
        let mut shell = Shell::new(
            Path::new("."),
            Theme {
                name: crate::theme::DEFAULT_THEME.to_string(),
                palette,
            },
        );
        shell.composer.phase = Some("Waiting for model".into());
        shell.composer.phase_elapsed = Some("2.0s".into());
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(60, 12)).expect("terminal");
        terminal.draw(|frame| shell.render(frame)).expect("draw");
        let buffer = terminal.backend().buffer();
        let row_at = |y: u16| {
            (0..60)
                .map(|x| {
                    buffer
                        .cell(ratatui::prelude::Position::new(x, y))
                        .map(|cell| cell.symbol().to_string())
                        .unwrap_or_default()
                })
                .collect::<String>()
        };
        let phase_row = (0..12)
            .map(row_at)
            .find(|row| row.contains("Waiting for model"))
            .expect("the phase row is painted");
        assert!(
            phase_row.contains("2.0s"),
            "the elapsed time rides the phase: {phase_row:?}"
        );
    }

    fn question(multi: bool) -> QuestionView {
        QuestionView {
            question_id: "run-1/call_2".into(),
            input_hash: "b".repeat(64),
            expires_at_ms: None,
            questions: vec![QuestionItem {
                question: "Which files?".into(),
                header: "Files".into(),
                options: vec![
                    Choice {
                        label: "src".into(),
                        description: String::new(),
                    },
                    Choice {
                        label: "docs".into(),
                        description: String::new(),
                    },
                ],
                multi_select: multi,
                custom: true,
            }],
        }
    }

    #[test]
    fn a_single_choice_question_answers_on_enter() {
        let mut panel = Panel::question(question(false));
        panel.move_cursor(1);
        let answer = panel.submit().expect("answer");
        assert_eq!(answer["question_id"], "run-1/call_2");
        assert_eq!(answer["input_hash"], "b".repeat(64));
        assert_eq!(answer["answers"], serde_json::json!([["docs"]]));
    }

    /// The renderer marks exactly the selected cells, and a row that starts
    /// partway into the logical line highlights by the logical cell rather than
    /// by its position on the row.
    #[test]
    fn the_composer_line_highlights_only_the_selected_cells() {
        let text = Style::new().fg(ratatui::style::Color::Reset);
        let highlighted = Style::new().bg(ratatui::style::Color::Indexed(4));
        let line = composer_line("ab cd", 0, Some((1, 3)), text, highlighted);
        let spans = line
            .spans
            .iter()
            .map(|span| (span.content.to_string(), span.style))
            .collect::<Vec<_>>();
        assert_eq!(spans.len(), 3, "before, selected, after: {spans:?}");
        assert_eq!(spans[0], ("a".to_string(), text));
        assert_eq!(spans[1].0, "b ");
        assert_eq!(spans[1].1, highlighted);
        assert_eq!(spans[2], ("cd".to_string(), text));

        // Two CJK characters are four cells, so the selection covers both.
        let line = composer_line("你好世界", 0, Some((0, 4)), text, highlighted);
        assert_eq!(line.spans.len(), 2);
        assert_eq!(line.spans[0].content.to_string(), "你好");
        // A wrapped row carries the cells it starts at, so the highlight still
        // lands on the character the operator selected.
        let line = composer_line("好世界", 2, Some((2, 4)), text, highlighted);
        let spans = line
            .spans
            .iter()
            .map(|span| (span.content.to_string(), span.style))
            .collect::<Vec<_>>();
        assert_eq!(
            spans,
            vec![("好".to_string(), highlighted), ("世界".to_string(), text)]
        );
    }

    #[test]
    fn a_long_menu_is_cut_between_chords_not_inside_one() {
        // `fit` cuts at a cell, which turns `n session new` into `n session n…`
        // and teaches nothing. A menu drops whole chords instead and says how
        // many are left; the rest are one `/help` away.
        let menu = "ctrl+x · q app exit · n session new · g workspace changes · m models";
        for width in [24usize, 34, 44] {
            let narrow = fit_chords(menu, width);
            assert!(
                UnicodeWidthStr::width(narrow.as_str()) <= width,
                "{width} columns overflow: {narrow}"
            );
            let whole = menu.split(" · ").collect::<Vec<_>>();
            for part in narrow.split(" · ") {
                if part == "ctrl+x" || part.starts_with('…') {
                    continue;
                }
                assert!(
                    whole.contains(&part),
                    "{part:?} is half a chord in {narrow:?}"
                );
            }
        }
        // A menu that fits is painted as it is.
        assert_eq!(fit_chords("ctrl+x · q app exit", 40), "ctrl+x · q app exit");
    }

    #[test]
    fn a_command_completion_row_says_what_the_command_does() {
        let theme = Theme {
            name: crate::theme::DEFAULT_THEME.to_string(),
            palette: crate::theme::builtin(
                crate::theme::DEFAULT_THEME,
                crate::theme::ThemeMode::Dark,
            )
            .expect("theme"),
        };
        let mut composer = Composer::new(Path::new("."));
        composer.completion = crate::editor::Completion {
            kind: CompletionKind::Command,
            query: String::new(),
            token_start: 0,
            items: vec!["status".to_string()],
            selected: 0,
        };
        composer.set_command_details(vec![(
            "status".to_string(),
            "Session status and usage".to_string(),
        )]);
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(70, 8)).expect("terminal");
        terminal
            .draw(|frame| {
                let _ = render_composer(frame, frame.area(), &composer, &theme);
            })
            .expect("draw");
        let visible = terminal
            .backend()
            .buffer()
            .content
            .iter()
            .flat_map(|cell| cell.symbol().chars())
            .filter(|character| !character.is_whitespace())
            .collect::<String>();
        assert!(visible.contains("status"), "{visible}");
        assert!(visible.contains("Sessionstatusandusage"), "{visible}");
    }

    /// The composer already knew how to select with the keyboard; the pointer
    /// had nowhere to land, so a draft could not be copied at all.
    #[test]
    fn a_drag_over_the_session_draft_copies_what_it_covered() {
        let mut shell = Shell::new(Path::new("."), home_theme());
        shell.composer.editor.set_text("hello world");
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(60, 12)).expect("terminal");
        terminal.draw(|frame| shell.render(frame)).expect("draw");
        let draft = shell.composer_text.expect("the composer painted its draft");
        assert!(
            shell.begin_selection(Position::new(draft.input.x, draft.input.y)),
            "a press on the draft belongs to the composer"
        );
        shell.update_selection(Position::new(draft.input.x + 4, draft.input.y));
        assert_eq!(
            shell.take_selection().as_deref(),
            Some("hell"),
            "the drag covered the first four cells"
        );
    }

    /// Queued prompts are painted text with no editing model, and they could not
    /// be selected either: the band above the input takes a drag the way the
    /// transcript does, and the release copies the row it covered.
    #[test]
    fn a_drag_over_the_queued_rows_copies_them() {
        let mut shell = Shell::new(Path::new("."), home_theme());
        shell.set_pending_prompts(&["queued prompt".to_string()]);
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(60, 14)).expect("terminal");
        terminal.draw(|frame| shell.render(frame)).expect("draw");
        let area = shell.queued.area;
        assert!(area.height > 1, "the queue band painted: {area:?}");
        // The band opens with the count chip, so the prompt sits on the row
        // below it; the drag copies the row it covers.
        let row = area.y + 1;
        assert!(
            shell.begin_selection(Position::new(area.x, row)),
            "the press belongs to the queued rows"
        );
        // The loop draws between the press and the drag; a repaint must keep
        // the anchor instead of starting a fresh band each frame.
        terminal.draw(|frame| shell.render(frame)).expect("draw");
        shell.update_selection(Position::new(area.right().saturating_sub(1), row));
        let copied = shell.take_selection().expect("the drag copies the row");
        assert!(
            copied.contains("queued prompt"),
            "the copy is what was painted: {copied:?}"
        );
    }

    /// The landing composer is the Session composer, so the same drag works
    /// there.
    #[test]
    fn a_drag_over_the_landing_draft_copies_what_it_covered() {
        let mut shell = Shell::new(Path::new("."), home_theme());
        let mut home = Home::new(home_theme());
        shell.composer.editor.set_text("draft text");
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(70, 16)).expect("terminal");
        terminal
            .draw(|frame| shell.render_landing(frame, &mut home))
            .expect("draw");
        let draft = shell.composer_text.expect("the prompt painted its draft");
        assert!(shell.begin_selection(Position::new(draft.input.x + 6, draft.input.y)));
        shell.update_selection(Position::new(draft.input.x + 10, draft.input.y));
        assert_eq!(shell.take_selection().as_deref(), Some("text"));
    }

    fn home_theme() -> Theme {
        Theme {
            name: crate::theme::DEFAULT_THEME.to_string(),
            palette: crate::theme::builtin(
                crate::theme::DEFAULT_THEME,
                crate::theme::ThemeMode::Dark,
            )
            .expect("theme"),
        }
    }

    fn pane_with_text() -> TranscriptPane {
        let mut pane = TranscriptPane::new(home_theme());
        pane.rendered = vec![vec!["a".to_string(), "b".to_string(), "c".to_string()]];
        pane.area = Rect::new(0, 0, 3, 1);
        pane
    }

    /// Press and release on one cell is a click, not a selection. It used to
    /// copy a single character and announce "Copied 1 characters", which reads
    /// as the app grabbing whatever the pointer covered.
    #[test]
    fn a_click_that_never_moved_selects_nothing() {
        let mut pane = pane_with_text();
        pane.begin_selection(Position { x: 1, y: 0 });
        assert_eq!(pane.take_selection(), None);
    }

    /// A real drag still copies exactly the cells it covered.
    #[test]
    fn a_drag_still_returns_the_cells_it_covered() {
        let mut pane = pane_with_text();
        pane.begin_selection(Position { x: 0, y: 0 });
        pane.update_selection(Position { x: 2, y: 0 });
        assert_eq!(pane.take_selection().as_deref(), Some("abc"));
    }

    /// A double click selects the run `joins_word` keeps whole: the letters,
    /// and the punctuation inside paths and flags.
    #[test]
    fn a_double_click_selects_the_word_under_the_cell() {
        let mut pane = TranscriptPane::new(home_theme());
        let row = "run crates/tui next"
            .chars()
            .map(|character| character.to_string())
            .collect::<Vec<_>>();
        pane.rendered = vec![row];
        pane.area = Rect::new(0, 0, 19, 1);
        assert!(pane.select_word_at(Position { x: 5, y: 0 }));
        assert_eq!(pane.take_selection().as_deref(), Some("crates/tui"));
    }

    /// A cell that starts no word stays a click: a double click on a gap must
    /// not copy whatever happens to sit next to it.
    #[test]
    fn a_double_click_on_a_gap_selects_nothing() {
        let mut pane = TranscriptPane::new(home_theme());
        let row = "a b"
            .chars()
            .map(|character| character.to_string())
            .collect::<Vec<_>>();
        pane.rendered = vec![row];
        pane.area = Rect::new(0, 0, 3, 1);
        assert!(!pane.select_word_at(Position { x: 1, y: 0 }));
        assert_eq!(pane.take_selection(), None);
    }

    /// A double click outside the painted pane is no gesture at all.
    #[test]
    fn a_double_click_outside_the_pane_selects_nothing() {
        let mut pane = pane_with_text();
        assert!(!pane.select_word_at(Position { x: 0, y: 5 }));
    }

    /// The selection is consumed either way, so a click followed by a drag
    /// starts clean rather than extending a stale anchor.
    /// The transcript shares the sidebar's rows, so a pointer at the same
    /// height in the main column must not open the sidebar's tooltip. The
    /// tooltip used to key on the row alone and appeared across the whole line.
    #[test]
    fn a_hover_tip_answers_only_inside_the_sidebar_column() {
        let mut sidebar = SidebarPane {
            hover_rows: Vec::new(),
            subagents: Vec::new(),
            changes: None,
            mode: None,
            theme: home_theme(),
            session: Some(home_row("ses_t", "todos", None)),
            usage: None,
            usage_hourly: None,
            quota: None,
            provider: None,
            goal: None,
            plan: None,
            todos: vec![crate::session::TodoView {
                content: "a todo long enough that the column has to clip it".to_string(),
                status: "in_progress".to_string(),
            }],
            chord: None,
            lang: Lang::En,
            hint_offset: 0,
        };
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(60, 20)).expect("terminal");
        terminal
            .draw(|frame| sidebar.render(frame, frame.area()))
            .expect("draw");

        let tip = sidebar
            .hover_rows
            .first()
            .expect("the todo row is hoverable");
        let (row, span) = (tip.row, tip.span);
        assert_eq!(
            sidebar.hover_tip(span.0, row),
            Some("a todo long enough that the column has to clip it"),
            "the sidebar's own column answers"
        );
        assert_eq!(
            sidebar.hover_tip(0, row),
            None,
            "the same row in the transcript's column answers nothing"
        );
        assert_eq!(sidebar.hover_tip(span.0, row + 100), None);
    }

    #[test]
    fn a_click_clears_its_anchor() {
        let mut pane = pane_with_text();
        pane.begin_selection(Position { x: 1, y: 0 });
        assert_eq!(pane.take_selection(), None);
        pane.begin_selection(Position { x: 0, y: 0 });
        pane.update_selection(Position { x: 2, y: 0 });
        assert_eq!(pane.take_selection().as_deref(), Some("abc"));
    }

    /// The strip keeps one cell per hour and marks the hour that is still
    /// filling: a reader counting glyphs must see the window it was promised,
    /// and a monochrome terminal must still see where "now" is.
    #[test]
    fn the_hourly_strip_keeps_one_cell_per_hour() {
        let buckets = (0..24)
            .map(|index| crate::status::HourlyBucket {
                start_ms: 1_760_000_000_000 + index * 3_600_000,
                tokens: match index % 3 {
                    0 => 0,
                    1 => 1_000 * (index + 1),
                    _ => 40_000,
                },
                turns: 1,
                cost_usd: 0.001,
            })
            .collect::<Vec<_>>();
        let usage = crate::status::HourlyUsage {
            buckets,
            models: Vec::new(),
            providers: Vec::new(),
            input: 300_000,
            output: 9_000,
            cache_read: 120_000,
            turns: 24,
            tokens: 309_000,
            cost_usd: 0.024,
            cost_turns: 24,
            peak: Some((1_760_000_000_000 + 12 * 3_600_000, 40_000)),
            truncated: false,
            cache_hit_ratio: Some(0.4),
        };
        let mut sidebar = SidebarPane {
            hover_rows: Vec::new(),
            subagents: Vec::new(),
            changes: None,
            mode: None,
            theme: home_theme(),
            session: Some(home_row("ses_u", "usage", None)),
            usage: None,
            usage_hourly: Some(usage.clone()),
            quota: None,
            provider: None,
            goal: None,
            plan: None,
            todos: Vec::new(),
            chord: None,
            lang: Lang::En,
            hint_offset: 0,
        };
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(60, 30)).expect("terminal");
        terminal
            .draw(|frame| sidebar.render(frame, frame.area()))
            .expect("draw");
        let rows = terminal
            .backend()
            .buffer()
            .content
            .chunks(60)
            .map(|cells| cells.iter().map(|cell| cell.symbol()).collect::<String>())
            .collect::<Vec<_>>();
        let header = rows
            .iter()
            .position(|row| row.contains("24H · WORKSPACE"))
            .expect("hourly header");
        assert!(
            rows[header].contains("WORKSPACE"),
            "the strip says what it totals: {:?}",
            rows[header]
        );
        let strip = &rows[header + 1];
        let cells = strip
            .chars()
            .filter(|glyph| "▁▂▃▄▅▆▇█·".contains(*glyph))
            .count();
        assert_eq!(cells, 24, "one cell per hour: {strip:?}");
        assert!(
            rows[header + 2].contains('▸'),
            "the filling hour is marked: {:?}",
            rows[header + 2]
        );
        let money = rows[header + 3..]
            .iter()
            .find(|row| row.contains('$'))
            .expect("reported cost row");
        assert!(money.contains("0.02"), "reported cost is shown: {money:?}");

        // A column too narrow for 24 glyphs pairs the hours instead of
        // dropping them: the shape of the day is the point, not the count.
        let palette = home_theme().palette;
        let (narrow, narrow_hover) =
            hourly_lines(sidebar.usage_hourly.as_ref(), 20, Lang::En, &palette);
        assert_eq!(narrow[1].spans.len(), 12, "narrow columns pair hours");
        assert!(
            narrow_hover.is_empty(),
            "no model rows, no hover candidates"
        );

        sidebar.usage_hourly = Some(crate::status::HourlyUsage {
            cost_turns: 3,
            truncated: true,
            ..usage
        });
        terminal
            .draw(|frame| sidebar.render(frame, frame.area()))
            .expect("draw");
        let rows = terminal
            .backend()
            .buffer()
            .content
            .chunks(60)
            .map(|cells| cells.iter().map(|cell| cell.symbol()).collect::<String>())
            .collect::<Vec<_>>();
        let rendered = rows.join("\n");
        assert!(
            rendered.contains("partial"),
            "retention is stated: {rendered}"
        );
        assert!(rendered.contains('~'), "partial cost coverage is marked");

        // Zero-USD totals (e.g. CNY-billed providers or older engines that
        // counted non-USD turns in `cost_turns`) must not paint `$0.000`.
        let zero_usd = crate::status::HourlyUsage {
            cost_usd: 0.0,
            cost_turns: 11,
            turns: 11,
            ..sidebar.usage_hourly.clone().expect("usage_hourly")
        };
        let (lines, _) = hourly_lines(Some(&zero_usd), 40, Lang::Zh, &palette);
        let text: String = lines
            .iter()
            .map(|line| {
                line.spans
                    .iter()
                    .map(|span| span.content.as_ref())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            !text.contains("$0.000"),
            "zero-USD hourly total must not show $0.000: {text}"
        );
        assert!(text.contains("11 轮"), "turn count still renders: {text}");
    }

    /// A day spread across providers reads as groups: the provider heads its
    /// own block and its models indent under it, while a single-provider day
    /// keeps the flat rows it always had and an unattributed model stays flat.
    /// Each model row is hoverable with its full text, because the column
    /// clips what it cannot fit.
    #[test]
    fn provider_groups_head_the_hourly_model_rows_and_rows_are_hoverable() {
        let buckets = (0..24)
            .map(|index| crate::status::HourlyBucket {
                start_ms: 1_760_000_000_000 + index * 3_600_000,
                tokens: if index == 5 { 50_000 } else { 0 },
                turns: 1,
                cost_usd: 0.001,
            })
            .collect::<Vec<_>>();
        let model = |provider: Option<&str>, name: &str, input: u64| crate::status::HourlyModel {
            provider: provider.map(str::to_string),
            model: name.to_string(),
            input,
            output: input / 10,
            cache_read: 0,
            turns: 1,
            cost_usd: 0.001,
        };
        let usage = crate::status::HourlyUsage {
            buckets,
            models: vec![
                model(Some("zhipuai-coding-plan"), "glm-5.3-flash", 900_000),
                model(Some("opencode-go"), "deepseek-v4.1-flash", 400_000),
                model(None, "claude-opus", 100_000),
            ],
            providers: Vec::new(),
            input: 1_400_000,
            output: 140_000,
            cache_read: 0,
            turns: 3,
            tokens: 1_540_000,
            cost_usd: 0.003,
            cost_turns: 3,
            peak: None,
            truncated: false,
            cache_hit_ratio: None,
        };
        let mut sidebar = SidebarPane {
            hover_rows: Vec::new(),
            subagents: Vec::new(),
            changes: None,
            mode: None,
            theme: home_theme(),
            session: Some(home_row("ses_p", "providers", None)),
            usage: None,
            usage_hourly: Some(usage),
            quota: None,
            provider: None,
            goal: None,
            plan: None,
            todos: Vec::new(),
            chord: None,
            lang: Lang::En,
            hint_offset: 0,
        };
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(60, 30)).expect("terminal");
        terminal
            .draw(|frame| sidebar.render(frame, frame.area()))
            .expect("draw");
        let rows = terminal
            .backend()
            .buffer()
            .content
            .chunks(60)
            .map(|cells| cells.iter().map(|cell| cell.symbol()).collect::<String>())
            .collect::<Vec<_>>();
        let joined = rows.join("\n");
        assert!(
            joined.contains("zhipuai-coding-plan"),
            "the provider heads its group: {joined:?}"
        );
        assert!(
            joined.contains("  glm-5.3-flash"),
            "models keep the row indent under the provider: {joined:?}"
        );
        assert!(
            !joined.contains("- glm-5.3-flash"),
            "no dash distinguishes a model row: {joined:?}"
        );
        // The unattributed model stays a flat row: no route, no group to head.
        assert!(
            joined.contains("  claude-opus"),
            "no route keeps the flat row: {joined:?}"
        );
        assert_eq!(
            joined.matches("zhipuai-coding-plan").count(),
            1,
            "one header per contiguous group, never one per model: {joined:?}"
        );
        let tip = sidebar
            .hover_rows
            .iter()
            .find(|tip| tip.text.contains("glm-5.3-flash"))
            .expect("clipped model rows are hoverable");
        assert!(
            tip.text.contains("· in "),
            "the hover carries the full row: {tip:?}"
        );
    }

    /// The column names the chord that hides it on its own last row. A
    /// checklist long enough to fill the column must not push the one key that
    /// makes the column disappear off the screen, and an unbound action must
    /// not promise a key that does nothing.
    #[test]
    fn the_sidebar_pins_the_chord_that_hides_it_to_its_last_row() {
        fn rows(terminal: &mut ratatui::Terminal<ratatui::backend::TestBackend>) -> Vec<String> {
            terminal
                .backend()
                .buffer()
                .content
                .chunks(60)
                .map(|cells| cells.iter().map(|cell| cell.symbol()).collect::<String>())
                .collect()
        }

        let mut sidebar = SidebarPane {
            hover_rows: Vec::new(),
            subagents: Vec::new(),
            changes: None,
            mode: None,
            theme: home_theme(),
            session: Some(home_row("ses_k", "keys", None)),
            usage: None,
            usage_hourly: None,
            quota: None,
            provider: None,
            goal: None,
            plan: None,
            todos: (0..40)
                .map(|index| crate::session::TodoView {
                    content: format!("todo {index}"),
                    status: "pending".to_string(),
                })
                .collect(),
            chord: Some("ctrl+x b".to_string()),
            lang: Lang::En,
            hint_offset: 0,
        };
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(60, 12)).expect("terminal");
        terminal
            .draw(|frame| sidebar.render(frame, frame.area()))
            .expect("draw");
        let painted = rows(&mut terminal);
        let last = painted.last().expect("a last row");
        assert!(
            last.contains("ctrl+x b") && last.contains("hide sidebar"),
            "the chord that hides the column is its last row: {last:?}"
        );
        assert!(
            !painted.iter().any(|row| row.contains("todo 39")),
            "the hint takes its room from the list rather than covering it: {painted:?}"
        );

        sidebar.chord = None;
        terminal
            .draw(|frame| sidebar.render(frame, frame.area()))
            .expect("draw");
        assert!(
            !rows(&mut terminal)
                .iter()
                .any(|row| row.contains("hide sidebar")),
            "an unbound action promises no chord"
        );
    }

    /// An embedded host hands the terminal the facts row, so the composer's box
    /// ends on this column's last row. The chord hint has to step up one row or
    /// the box's bottom edge is drawn through the middle of its glyphs.
    #[test]
    fn an_embedded_host_lifts_the_chord_hint_off_the_box_edge() {
        let mut sidebar = SidebarPane {
            hover_rows: Vec::new(),
            subagents: Vec::new(),
            changes: None,
            mode: None,
            theme: home_theme(),
            session: Some(home_row("ses_k", "keys", None)),
            usage: None,
            usage_hourly: None,
            quota: None,
            provider: None,
            goal: None,
            plan: None,
            todos: (0..40)
                .map(|index| crate::session::TodoView {
                    content: format!("todo {index}"),
                    status: "pending".to_string(),
                })
                .collect(),
            chord: Some("ctrl+x b".to_string()),
            lang: Lang::En,
            hint_offset: 1,
        };
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(60, 12)).expect("terminal");
        terminal
            .draw(|frame| sidebar.render(frame, frame.area()))
            .expect("draw");
        let painted: Vec<String> = terminal
            .backend()
            .buffer()
            .content
            .chunks(60)
            .map(|cells| cells.iter().map(|cell| cell.symbol()).collect::<String>())
            .collect();
        let last = painted.last().expect("a last row");
        assert!(
            !last.contains("hide sidebar"),
            "the lifted hint leaves the row the box edge occupies: {last:?}"
        );
        let lifted = painted
            .iter()
            .position(|row| row.contains("hide sidebar"))
            .expect("the chord is still painted");
        assert_eq!(
            lifted,
            painted.len() - 2,
            "the hint sits one row above the column's last row: {painted:?}"
        );
    }

    /// A day with one expensive hour must still show the shape of the other
    /// twenty-three. Scaling bar height to the busiest hour flattened them all
    /// onto the baseline, so the strip said "one spike" and nothing else.
    #[test]
    fn one_outlier_hour_does_not_flatten_the_rest_of_the_strip() {
        let buckets = (0..24)
            .map(|index| crate::status::HourlyBucket {
                start_ms: 1_760_000_000_000 + index * 3_600_000,
                tokens: match index {
                    15 => 100_000,
                    _ => 1_000,
                },
                turns: 1,
                cost_usd: 0.001,
            })
            .collect::<Vec<_>>();
        let usage = crate::status::HourlyUsage {
            buckets,
            models: Vec::new(),
            providers: Vec::new(),
            input: 123_000,
            output: 1_000,
            cache_read: 0,
            turns: 24,
            tokens: 123_000,
            cost_usd: 0.024,
            cost_turns: 24,
            peak: Some((1_760_000_000_000 + 15 * 3_600_000, 100_000)),
            truncated: false,
            cache_hit_ratio: Some(0.0),
        };
        let theme = home_theme();
        let (strip, _) = hourly_lines(Some(&usage), 40, Lang::En, &theme.palette);
        let glyphs = strip[1]
            .spans
            .iter()
            .map(|span| span.content.to_string())
            .collect::<Vec<_>>();
        assert_eq!(glyphs.len(), 24);
        assert_eq!(
            glyphs[0], "▇",
            "a typical hour keeps nearly the whole height: {glyphs:?}"
        );
        assert_eq!(
            glyphs[15], "█",
            "the outlier fills the top level: {glyphs:?}"
        );
        assert_eq!(
            strip[1].spans[15].style.fg,
            Some(theme.palette.warning),
            "the outlier keeps its warning colour"
        );
    }

    #[test]
    fn an_unhealthy_cache_hit_carries_its_recommendation_and_a_healthy_one_does_not() {
        let theme = home_theme();
        // `input` is the whole prompt, cache reads included: the engine reports
        // the ratio, and a cached turn can never read more than it sent.
        let build = |input: u64, cache_read: u64| {
            let bucket = |index: u64| crate::status::HourlyBucket {
                start_ms: 1_760_000_000_000 + index * 3_600_000,
                tokens: (input + 1_000) / 6,
                turns: 1,
                cost_usd: 0.001,
            };
            crate::status::HourlyUsage {
                buckets: (0..6).map(bucket).collect(),
                models: Vec::new(),
                providers: Vec::new(),
                input,
                output: 1_000,
                cache_read,
                turns: 6,
                tokens: input + 1_000,
                cost_usd: 0.01,
                cost_turns: 6,
                peak: None,
                truncated: false,
                cache_hit_ratio: Some(cache_read as f64 / input as f64),
            }
        };
        let (unhealthy, _) =
            hourly_lines(Some(&build(120_000, 10_000)), 40, Lang::En, &theme.palette);
        let joined = unhealthy
            .iter()
            .flat_map(|line| line.spans.iter())
            .map(|span| span.content.to_string())
            .collect::<String>();
        assert!(
            joined.contains("/compact"),
            "a low hit with heavy billed input names the fix: {joined:?}"
        );
        let (healthy, _) =
            hourly_lines(Some(&build(120_000, 110_000)), 40, Lang::En, &theme.palette);
        let joined = healthy
            .iter()
            .flat_map(|line| line.spans.iter())
            .map(|span| span.content.to_string())
            .collect::<String>();
        assert!(
            !joined.contains("/compact"),
            "a healthy hit stays quiet: {joined:?}"
        );
        let (small, _) = hourly_lines(Some(&build(3_000, 1_000)), 40, Lang::En, &theme.palette);
        let joined = small
            .iter()
            .flat_map(|line| line.spans.iter())
            .map(|span| span.content.to_string())
            .collect::<String>();
        assert!(
            !joined.contains("/compact"),
            "a small session is not worth a recommendation: {joined:?}"
        );
    }

    /// The totals never name the model that earned them, so the strip repeats
    /// them per served model, busiest first; a report without the array (an
    /// older engine) renders no rows rather than an empty shell.
    #[test]
    fn the_strip_names_the_models_that_earned_the_totals() {
        let theme = home_theme();
        let model =
            |name: &str, input: u64, output: u64, cache_read: u64| crate::status::HourlyModel {
                provider: None,
                model: name.to_string(),
                input,
                output,
                cache_read,
                turns: 1,
                cost_usd: 0.0,
            };
        let usage = crate::status::HourlyUsage {
            buckets: (0..24)
                .map(|index| crate::status::HourlyBucket {
                    start_ms: 1_760_000_000_000 + index * 3_600_000,
                    tokens: if index == 23 { 2_100 } else { 0 },
                    turns: 0,
                    cost_usd: 0.0,
                })
                .collect::<Vec<_>>(),
            models: vec![
                model("glm-5", 1_200, 300, 900),
                model("claude-opus", 500, 100, 0),
            ],
            providers: Vec::new(),
            input: 1_700,
            output: 400,
            cache_read: 900,
            turns: 2,
            tokens: 2_100,
            cost_usd: 0.0,
            cost_turns: 0,
            peak: None,
            truncated: false,
            cache_hit_ratio: None,
        };
        let (strip, _) = hourly_lines(Some(&usage), 40, Lang::En, &theme.palette);
        let lines = strip
            .iter()
            .map(|line| {
                line.spans
                    .iter()
                    .map(|span| span.content.to_string())
                    .collect::<String>()
            })
            .collect::<Vec<_>>();
        let joined = lines.join("\n");
        // A table: one header naming the columns, then one row per model with
        // the name in its own column and the figures right-aligned beneath it.
        let header = lines
            .iter()
            .position(|line| line.contains("model") && line.contains("cache"))
            .unwrap_or_else(|| panic!("the table names its columns: {joined:?}"));
        let busiest = lines
            .iter()
            .position(|line| line.contains("glm-5"))
            .unwrap_or_else(|| panic!("the busiest model leads: {joined:?}"));
        let second = lines
            .iter()
            .position(|line| line.contains("claude-opus"))
            .unwrap_or_else(|| panic!("the second model keeps its row: {joined:?}"));
        assert!(
            header < busiest && busiest < second,
            "rows follow the header: {joined:?}"
        );
        assert!(
            lines[busiest].contains("1.2k")
                && lines[busiest].contains("300")
                && lines[busiest].contains("75%"),
            "the busiest model carries its own share: {:?}",
            lines[busiest]
        );
        assert!(
            lines[second].contains("500")
                && lines[second].contains("100")
                && lines[second].contains("0%"),
            "the second model keeps its cold-cache row: {:?}",
            lines[second]
        );
        let (bare, _) = hourly_lines(
            Some(&crate::status::HourlyUsage {
                models: Vec::new(),
                providers: Vec::new(),
                ..usage
            }),
            40,
            Lang::En,
            &theme.palette,
        );
        let joined = bare
            .iter()
            .flat_map(|line| line.spans.iter())
            .map(|span| span.content.to_string())
            .collect::<String>();
        assert!(
            !joined.contains("glm-5"),
            "no served names, no invented rows: {joined:?}"
        );
    }

    /// A long tail of models must not crowd the histogram's meaning: six rows
    /// render and the rest fold into one line that says how many.
    #[test]
    fn a_long_model_tail_folds_into_one_line() {
        let theme = home_theme();
        let models = (0..8)
            .map(|index| crate::status::HourlyModel {
                provider: None,
                model: format!("model-{index}"),
                input: 1_000 - index,
                output: 0,
                cache_read: 0,
                turns: 1,
                cost_usd: 0.0,
            })
            .collect::<Vec<_>>();
        let usage = crate::status::HourlyUsage {
            buckets: (0..24)
                .map(|index| crate::status::HourlyBucket {
                    start_ms: 1_760_000_000_000 + index * 3_600_000,
                    tokens: if index == 23 { 8_000 } else { 0 },
                    turns: 0,
                    cost_usd: 0.0,
                })
                .collect::<Vec<_>>(),
            models,
            providers: Vec::new(),
            input: 8_000,
            output: 0,
            cache_read: 0,
            turns: 8,
            tokens: 8_000,
            cost_usd: 0.0,
            cost_turns: 0,
            peak: None,
            truncated: false,
            cache_hit_ratio: None,
        };
        let (strip, _) = hourly_lines(Some(&usage), 40, Lang::En, &theme.palette);
        let joined = strip
            .iter()
            .flat_map(|line| line.spans.iter())
            .map(|span| span.content.to_string())
            .collect::<String>();
        assert!(joined.contains("model-5"), "{joined:?}");
        assert!(
            !joined.contains("model-6"),
            "rows past six fold away: {joined:?}"
        );
        assert!(joined.contains("… 2 more"), "{joined:?}");
    }

    /// The bar answers "how close is compaction" at a glance, so its filled
    /// share has to track the figure beside it and it must not invent a bar
    /// when the ceiling is unknown.
    #[test]
    fn the_context_bar_fills_by_the_share_of_the_window() {
        let (filled, cells) = context_bar(500, 1000, 10);
        assert_eq!(cells, CONTEXT_BAR_MIN.clamp(10, CONTEXT_BAR_MAX));
        assert_eq!(filled, 5, "half the window fills half the bar");

        assert_eq!(context_bar(1_000, 1_000, 10), (10, 10));
        assert_eq!(
            context_bar(2_000, 1_000, 10),
            (10, 10),
            "an overflowed ceiling is full, never a bar past its width"
        );
        assert_eq!(context_bar(0, 1_000, 10), (0, 10));
        assert_eq!(
            context_bar(10, 0, 10),
            (0, 0),
            "an unknown ceiling is not a full bar"
        );
        // The width is bounded so the bar can never push the figures off the row.
        assert_eq!(context_bar(1, 2, 100).1, CONTEXT_BAR_MAX);
        assert_eq!(context_bar(1, 2, 1).1, CONTEXT_BAR_MIN);
    }

    /// A small occupancy must still show. Truncating the share left a bar that
    /// painted nothing while the figures beside it said a tenth of the window
    /// was in use — the same empty bar for 1% and for 16%, on the shortest bar
    /// a narrow column leaves. The reading has to move with the percentage.
    #[test]
    fn a_small_occupancy_keeps_a_visible_cell() {
        for percent in [1_u64, 5, 10, 16] {
            let (filled, cells) = context_bar(percent, 100, CONTEXT_BAR_MIN);
            assert_eq!(filled, 1, "{percent}% paints at least one cell");
            assert_eq!(cells, CONTEXT_BAR_MIN);
        }
        // The share still grows as the figure does, so the bar moves.
        let (low, _) = context_bar(10, 100, CONTEXT_BAR_MAX);
        let (mid, _) = context_bar(50, 100, CONTEXT_BAR_MAX);
        let (high, _) = context_bar(90, 100, CONTEXT_BAR_MAX);
        assert!(
            low < mid && mid < high,
            "the filled run has to track the window: {low} < {mid} < {high}"
        );
    }

    /// The row carries the bar beside its figures, and the bar turns to the
    /// warning tone on the same rung the figures do.
    #[test]
    fn the_context_row_carries_the_bar_beside_its_figures() {
        fn rows(terminal: &mut ratatui::Terminal<ratatui::backend::TestBackend>) -> Vec<String> {
            terminal
                .backend()
                .buffer()
                .content
                .chunks(60)
                .map(|cells| cells.iter().map(|cell| cell.symbol()).collect::<String>())
                .collect()
        }
        fn sidebar(usage: crate::status::UsageSummary) -> SidebarPane {
            SidebarPane {
                hover_rows: Vec::new(),
                subagents: Vec::new(),
                changes: None,
                mode: None,
                theme: home_theme(),
                session: Some(home_row("ses_c", "occupancy", None)),
                usage: Some(usage),
                usage_hourly: None,
                quota: None,
                provider: None,
                goal: None,
                plan: None,
                todos: Vec::new(),
                chord: None,
                lang: Lang::En,
                hint_offset: 0,
            }
        }
        let summary = |window: u64, tokens: u64| {
            crate::status::UsageSummary::from_value(&serde_json::json!({
                "turns": 1,
                "context": { "window": window, "tokens": tokens },
            }))
        };
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(60, 40)).expect("terminal");

        let mut pane = sidebar(summary(1_000_000, 900_000));
        terminal
            .draw(|frame| pane.render(frame, frame.area()))
            .expect("draw");
        let painted = rows(&mut terminal);
        let line = painted
            .iter()
            .find(|row| row.contains("context "))
            .expect("the occupancy row");
        assert!(
            line.contains(CONTEXT_BAR_GLYPH) && line.contains(CONTEXT_BAR_EMPTY),
            "the row carries a bar beside its figures: {line:?}"
        );
        let row = painted
            .iter()
            .position(|row| row.contains("context "))
            .expect("row")
            * 60;
        // The filled share and the empty rest must not share one colour: with
        // one ink for both the whole bar reads as full and the gauge says
        // nothing.
        let painted_ink = |glyph: char| {
            terminal.backend().buffer().content[row..row + 60]
                .iter()
                .filter(|cell| cell.symbol() == glyph.to_string())
                .map(|cell| cell.style().fg)
                .collect::<Vec<_>>()
        };
        let filled_ink = painted_ink(CONTEXT_BAR_GLYPH);
        let empty_ink = painted_ink(CONTEXT_BAR_EMPTY);
        assert!(!filled_ink.is_empty() && !empty_ink.is_empty(), "{line:?}");
        assert!(
            filled_ink
                .iter()
                .all(|ink| *ink == Some(home_theme().palette.warning)),
            "the bar warns on the compaction rung: {line:?}"
        );
        assert!(
            empty_ink
                .iter()
                .all(|ink| *ink == Some(home_theme().palette.element)),
            "the empty rest is a quieter ink than the share: {line:?}"
        );
        assert_ne!(
            filled_ink[0], empty_ink[0],
            "the gauge cannot be one solid block: {line:?}"
        );

        // A tenth of the window is a reading, not an empty bar.
        let mut pane = sidebar(summary(967_200, 105_000));
        terminal
            .draw(|frame| pane.render(frame, frame.area()))
            .expect("draw");
        let painted = rows(&mut terminal);
        let line = painted
            .iter()
            .find(|row| row.contains("context "))
            .expect("the occupancy row");
        assert!(
            line.contains("10%"),
            "the row keeps the figure it was drawn for: {line:?}"
        );
        assert!(
            line.matches(CONTEXT_BAR_GLYPH).count() >= 1,
            "ten percent fills at least one cell: {line:?}"
        );

        let mut pane = sidebar(summary(1_000_000, 200_000));
        terminal
            .draw(|frame| pane.render(frame, frame.area()))
            .expect("draw");
        let row = rows(&mut terminal)
            .iter()
            .position(|row| row.contains("context "))
            .expect("row")
            * 60;
        let calm = terminal.backend().buffer().content[row..row + 60]
            .iter()
            .filter(|cell| cell.symbol() == CONTEXT_BAR_GLYPH.to_string())
            .all(|cell| cell.style().fg == Some(home_theme().palette.accent));
        assert!(calm, "twenty percent is not the compaction rung");
    }

    /// How full the live context is reads differently from what was billed, so
    /// the usage section carries it beside the billed rows: window and
    /// occupancy at the last turn's granularity, warning-coloured once
    /// automatic compaction arms, and absent when the engine never reported a
    /// window.
    #[test]
    fn the_context_section_shows_window_occupancy_and_warns_when_it_is_high() {
        fn rows(terminal: &mut ratatui::Terminal<ratatui::backend::TestBackend>) -> Vec<String> {
            terminal
                .backend()
                .buffer()
                .content
                .chunks(60)
                .map(|cells| cells.iter().map(|cell| cell.symbol()).collect::<String>())
                .collect()
        }
        fn sidebar(usage: crate::status::UsageSummary) -> SidebarPane {
            SidebarPane {
                hover_rows: Vec::new(),
                subagents: Vec::new(),
                changes: None,
                mode: None,
                theme: home_theme(),
                session: Some(home_row("ses_c", "occupancy", None)),
                usage: Some(usage),
                usage_hourly: None,
                quota: None,
                provider: None,
                goal: None,
                plan: None,
                todos: Vec::new(),
                chord: None,
                lang: Lang::En,
                hint_offset: 0,
            }
        }
        let summary = |window: Option<u64>, tokens: Option<u64>| {
            let context = window
                .map(|window| serde_json::json!({"window": window, "tokens": tokens.unwrap_or(0)}));
            crate::status::UsageSummary::from_value(&serde_json::json!({
                "turns": 1,
                "context": context,
            }))
        };
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(60, 40)).expect("terminal");
        let mut pane = sidebar(summary(Some(1_048_576), Some(630_000)));
        terminal
            .draw(|frame| pane.render(frame, frame.area()))
            .expect("draw");
        let painted = rows(&mut terminal);
        let line = painted
            .iter()
            .find(|row| row.contains("context "))
            .expect("the occupancy line leads the Context section");
        assert!(
            line.contains("context 630.0k of 1.0m · 60%"),
            "window and occupancy at the last turn: {line:?}"
        );
        let row = painted
            .iter()
            .position(|row| row.contains("context "))
            .expect("row")
            * 60;
        let warned = terminal.backend().buffer().content[row..row + 60]
            .iter()
            .any(|cell| cell.style().fg == Some(home_theme().palette.warning));
        assert!(
            !warned,
            "sixty percent is not the compaction rung: {line:?}"
        );

        let mut pane = sidebar(summary(Some(1_000_000), Some(900_000)));
        terminal
            .draw(|frame| pane.render(frame, frame.area()))
            .expect("draw");
        let painted = rows(&mut terminal);
        let line = painted
            .iter()
            .find(|row| row.contains("context "))
            .expect("line");
        assert!(line.contains("context 900.0k of 1.0m · 90%"), "{line:?}");
        let row = painted
            .iter()
            .position(|row| row.contains("context "))
            .expect("row")
            * 60;
        let warned = terminal.backend().buffer().content[row..row + 60]
            .iter()
            .any(|cell| cell.style().fg == Some(home_theme().palette.warning));
        assert!(
            warned,
            "the rung where compaction arms paints the warning: {line:?}"
        );

        let mut pane = sidebar(summary(None, None));
        terminal
            .draw(|frame| pane.render(frame, frame.area()))
            .expect("draw");
        assert!(
            !rows(&mut terminal)
                .iter()
                .any(|row| row.contains("context ")),
            "no reported window is not an empty one"
        );
    }

    /// The engine reports `attempts` beside `replayedTurns` and
    /// `failedAttempts`, and it can be zero while either fires: the row then
    /// read `retried 7 · 0 attempts`, a zero that describes nothing. Only a
    /// count of its own earns the part.
    #[test]
    fn a_zero_attempt_count_is_not_painted_beside_a_replay() {
        fn rows(terminal: &mut ratatui::Terminal<ratatui::backend::TestBackend>) -> Vec<String> {
            terminal
                .backend()
                .buffer()
                .content
                .chunks(60)
                .map(|cells| cells.iter().map(|cell| cell.symbol()).collect::<String>())
                .collect()
        }
        let usage = crate::status::UsageSummary::from_value(&serde_json::json!({
            "turns": 7,
            "retries": {"attempts": 0, "failedAttempts": 0, "replayedTurns": 7},
        }));
        let mut pane = SidebarPane {
            hover_rows: Vec::new(),
            subagents: Vec::new(),
            changes: None,
            mode: None,
            theme: home_theme(),
            session: Some(home_row("ses_z", "zero", None)),
            usage: Some(usage),
            usage_hourly: None,
            quota: None,
            provider: None,
            goal: None,
            plan: None,
            todos: Vec::new(),
            chord: None,
            lang: Lang::En,
            hint_offset: 0,
        };
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(60, 40)).expect("terminal");
        terminal
            .draw(|frame| pane.render(frame, frame.area()))
            .expect("draw");
        let painted = rows(&mut terminal);
        let rework = painted
            .iter()
            .find(|row| row.contains("retried"))
            .expect("the replay keeps its row");
        assert!(rework.contains("retried 7"), "{rework:?}");
        assert!(!rework.contains("0 attempt"), "{rework:?}");
    }

    /// A delegated child works on a Session of its own, so the usage totals say
    /// only that a delegation exists. This block is what names each child, how
    /// long it has been running, and what it has produced.
    #[test]
    fn a_delegated_child_is_listed_with_its_state_and_activity() {
        let mut pane = SidebarPane {
            hover_rows: Vec::new(),
            subagents: vec![
                crate::event::SubagentRow {
                    id: "ses_18e8dcf8b719".into(),
                    title: "handbook 11 个操作".into(),
                    busy: true,
                    started_at_ms: Some(crate::pane::now_ms().saturating_sub(252_000)),
                    idle_ms: None,
                    stalled: false,
                    messages: 12,
                    explore: false,
                    tokens: 0,
                    tools: Vec::new(),
                },
                crate::event::SubagentRow {
                    id: "ses_f4e7c475".into(),
                    title: "blackbox 4 个操作".into(),
                    busy: false,
                    started_at_ms: None,
                    idle_ms: None,
                    stalled: false,
                    messages: 3,
                    explore: false,
                    tokens: 0,
                    tools: Vec::new(),
                },
            ],
            changes: None,
            mode: None,
            theme: home_theme(),
            session: Some(home_row("ses_a", "delegation", None)),
            usage: None,
            usage_hourly: None,
            quota: None,
            provider: None,
            goal: None,
            plan: None,
            todos: Vec::new(),
            chord: None,
            lang: Lang::En,
            hint_offset: 0,
        };
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(60, 40)).expect("terminal");
        terminal
            .draw(|frame| pane.render(frame, frame.area()))
            .expect("draw");
        let painted: Vec<String> = terminal
            .backend()
            .buffer()
            .content
            .chunks(60)
            .map(|cells| cells.iter().map(|cell| cell.symbol()).collect::<String>())
            .collect();
        let header = painted
            .iter()
            .find(|row| row.contains("SUBAGENTS"))
            .expect("the delegated children have their own block");
        assert!(header.contains("1 running"), "{header:?}");
        let running = painted
            .iter()
            .find(|row| row.contains("ses_18e8dcf8"))
            .expect("the running child is named");
        assert!(running.contains("4m"), "{running:?}");
        assert!(running.contains("12 msgs"), "{running:?}");
        assert!(
            painted.iter().any(|row| row.contains("handbook")),
            "{painted:#?}"
        );
        let idle = painted
            .iter()
            .find(|row| row.contains("ses_f4e7c475"))
            .expect("the finished child stays listed");
        assert!(idle.contains("idle"), "{idle:?}");
    }

    /// #2737: the billed-usage column is two scopes, and the rows inside the
    /// session scope read abnormal-first. Both facts have to survive at the
    /// sidebar's own width without colour, so the test reads the painted rows
    /// rather than the model behind them.
    #[test]
    fn the_usage_scopes_are_ordered_and_abnormal_rows_come_first() {
        fn rows(terminal: &mut ratatui::Terminal<ratatui::backend::TestBackend>) -> Vec<String> {
            terminal
                .backend()
                .buffer()
                .content
                .chunks(60)
                .map(|cells| cells.iter().map(|cell| cell.symbol()).collect::<String>())
                .collect()
        }
        let usage = crate::status::UsageSummary::from_value(&serde_json::json!({
            "turns": 4,
            "retries": {"attempts": 5, "failedAttempts": 1, "replayedTurns": 2},
            "interventions": {"approvals": 1},
            "rework": {"toolInputErrors": 3},
            "subagents": {"sessions": 2, "turns": 3, "attempts": 3, "tokens": {"input": 1200}},
        }));
        let mut pane = SidebarPane {
            hover_rows: Vec::new(),
            subagents: Vec::new(),
            changes: None,
            mode: None,
            theme: home_theme(),
            session: Some(home_row("ses_u", "usage", None)),
            usage: Some(usage),
            usage_hourly: None,
            quota: None,
            provider: None,
            goal: None,
            plan: None,
            todos: Vec::new(),
            chord: None,
            lang: Lang::En,
            hint_offset: 0,
        };
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(60, 40)).expect("terminal");
        terminal
            .draw(|frame| pane.render(frame, frame.area()))
            .expect("draw");
        let painted = rows(&mut terminal);
        let at = |needle: &str| {
            painted
                .iter()
                .position(|row| row.contains(needle))
                .unwrap_or_else(|| panic!("{needle} missing: {painted:#?}"))
        };
        // The workspace strip answers a different question from the rows below
        // it, so it opens first and the session block gets its own header.
        assert!(
            at("24H · WORKSPACE") < at("SESSION · USAGE"),
            "{painted:#?}"
        );
        // What went wrong leads; supervision and delegation follow, because a
        // monochrome terminal can only carry priority through order.
        assert!(at("retried") < at("decisions"), "{painted:#?}");
        assert!(at("decisions") < at("subagents"), "{painted:#?}");
        // Only the parts that happened: an approval and no answers must not
        // paint "0 answers".
        let decisions = &painted[at("decisions")];
        assert!(decisions.contains("decisions 1"), "{decisions:?}");
        assert!(!decisions.contains("0 answer"), "{decisions:?}");
        assert!(!decisions.contains("0 reject"), "{decisions:?}");
        // Two retries and one failed attempt inside five attempts stay on the
        // one rework row that already says how many attempts were billed.
        let rework = &painted[at("retried")];
        assert!(rework.contains("retried 2"), "{rework:?}");
        assert!(rework.contains("1 failed attempt"), "{rework:?}");
        assert!(rework.contains("5 attempts"), "{rework:?}");
        // A child whose attempts match its settled turns needs no suffix.
        let subagents = &painted[at("subagents")];
        assert!(subagents.contains("2 · 3 turns"), "{subagents:?}");
        assert!(!subagents.contains("attempt"), "{subagents:?}");
    }

    /// #2737: lineage stays one row per served model under the session
    /// scope's header — switching models must not fold the rows into the Last
    /// 24h group above or into one another, whatever order the engine reports.
    #[test]
    fn a_multi_model_lineage_reads_as_one_group_under_the_usage_header() {
        let usage = crate::status::UsageSummary::from_value(&serde_json::json!({
            "turns": 4,
            "lineage": [
                {"protocol": "chat", "model": "glm-5", "turns": 3},
                {"protocol": "responses", "model": "claude-x", "turns": 1},
            ],
        }));
        let mut sidebar = SidebarPane {
            hover_rows: Vec::new(),
            subagents: Vec::new(),
            changes: None,
            mode: None,
            theme: home_theme(),
            session: Some(home_row("ses_l", "lineage", None)),
            usage: Some(usage),
            usage_hourly: None,
            quota: None,
            provider: None,
            goal: None,
            plan: None,
            todos: Vec::new(),
            chord: None,
            lang: Lang::En,
            hint_offset: 0,
        };
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(60, 40)).expect("terminal");
        terminal
            .draw(|frame| sidebar.render(frame, frame.area()))
            .expect("draw");
        let rows = terminal
            .backend()
            .buffer()
            .content
            .chunks(60)
            .map(|cells| cells.iter().map(|cell| cell.symbol()).collect::<String>())
            .collect::<Vec<_>>();
        let at = |needle: &str| {
            rows.iter()
                .position(|row| row.contains(needle))
                .unwrap_or_else(|| panic!("{needle} missing: {rows:?}"))
        };
        // The rows open the section: the header, then one row per model.
        let header = at("SESSION · USAGE");
        assert_eq!(at("glm-5 · chat ×3"), header + 1, "{rows:?}");
        assert_eq!(at("claude-x · responses ×1"), header + 2, "{rows:?}");
    }

    /// A long CJK title and a long CJK todo each stay on one row. Counting
    /// characters instead of cells let both through at twice the column's
    /// width, and the wrapping widget then broke them one character per line.
    #[test]
    fn a_long_cjk_sidebar_stays_on_one_row_per_line() {
        let mut sidebar = SidebarPane {
            hover_rows: Vec::new(),
            subagents: Vec::new(),
            changes: None,
            mode: None,
            theme: home_theme(),
            session: None,
            usage: None,
            usage_hourly: None,
            quota: None,
            provider: None,
            goal: None,
            plan: None,
            todos: Vec::new(),
            chord: None,
            lang: Lang::En,
            hint_offset: 0,
        };
        let mut summary = home_row("ses_s", &"很长的会话标题".repeat(8), None);
        summary.directory = Some("/very/long/path\n".repeat(4));
        sidebar.session = Some(summary);
        sidebar.todos = vec![crate::session::TodoView {
            content: "很长的待办事项".repeat(8),
            status: "in_progress".into(),
        }];
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(30, 24)).expect("terminal");
        terminal
            .draw(|frame| sidebar.render(frame, frame.area()))
            .expect("draw");
        let rows = terminal
            .backend()
            .buffer()
            .content
            .chunks(30)
            .map(|cells| cells.iter().map(|cell| cell.symbol()).collect::<String>())
            .collect::<Vec<_>>();
        let header = rows
            .iter()
            .position(|row| row.contains("TODO"))
            .expect("todo header");
        // The checklist is bounded by the column itself now that the 24-hour
        // strip opens the usage section above it: everything between its
        // header and the first blank row is the todo's own rows. The column's
        // left border survives trimming, so a padding row still reads as
        // "│    "; only a row with content counts.
        let below = rows[header + 1..]
            .iter()
            .take_while(|row| {
                !row.trim_matches(|c: char| c == '│' || c == '|' || c.is_whitespace())
                    .is_empty()
            })
            .collect::<Vec<_>>();
        assert_eq!(below.len(), 1, "one row per todo: {rows:#?}");
        assert!(
            below[0].contains('…'),
            "the todo is truncated: {:?}",
            below[0]
        );
        // The Session title and path belong to the window chrome now; the
        // column must not paint them (or wrap a long CJK title here).
        assert!(
            !rows.iter().any(|row| row.contains("很长的会话标题")),
            "the title belongs to the chrome, not the column: {rows:#?}"
        );
    }
    /// Every section opens after one blank row, wherever it sits in the
    /// column: a section header glued to the rows above reads as part of them.
    #[test]
    fn every_section_header_opens_after_a_blank_row() {
        let mut sidebar = SidebarPane {
            hover_rows: Vec::new(),
            subagents: Vec::new(),
            changes: Some((2, 10, 4)),
            mode: Some("build".into()),
            theme: home_theme(),
            session: Some(home_row("ses_u", "usage", None)),
            usage: Some(crate::status::UsageSummary::from_value(
                &serde_json::json!({
                    "turns": 2,
                    "interventions": {"approvals": 1},
                }),
            )),
            usage_hourly: None,
            quota: None,
            provider: None,
            goal: Some(crate::session::GoalView {
                status: "active".into(),
                objective: "ship the release".into(),
                budget: None,
                evidence: None,
            }),
            plan: Some(crate::session::PlanView {
                summary: "draft, then transcribe".into(),
                status: "pending".into(),
                steps: 2,
            }),
            todos: vec![crate::session::TodoView {
                content: "write tests".into(),
                status: "in_progress".into(),
            }],
            chord: None,
            lang: Lang::En,
            hint_offset: 0,
        };
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(60, 40)).expect("terminal");
        terminal
            .draw(|frame| sidebar.render(frame, frame.area()))
            .expect("draw");
        let rows = terminal
            .backend()
            .buffer()
            .content
            .chunks(60)
            .map(|cells| cells.iter().map(|cell| cell.symbol()).collect::<String>())
            .collect::<Vec<_>>();
        let blank = |row: &String| {
            row.trim_matches(|c: char| c == '│' || c == '|' || c.is_whitespace())
                .is_empty()
        };
        for header in [
            "24H · WORKSPACE",
            "SESSION · USAGE",
            "ACTIVITY",
            "WORKING TREE",
            "GOAL",
            "PLAN",
            "TODO",
        ] {
            let at = rows
                .iter()
                .position(|row| row.contains(header))
                .unwrap_or_else(|| panic!("{header} header missing: {rows:?}"));
            assert!(
                at == 0 || blank(&rows[at - 1]),
                "{header} must open after a blank row: {rows:?}"
            );
        }
    }

    fn home_row(id: &str, title: &str, preview: Option<&str>) -> SessionSummary {
        SessionSummary {
            id: id.to_string(),
            title: Some(title.to_string()),
            parent_id: None,
            // Eight hours back keeps every row inside "Today" however long the
            // test machine has been up.
            updated_at_ms: Some(now_ms().saturating_sub(8 * 3_600_000)),
            archived_at_ms: None,
            pinned_at_ms: None,
            directory: None,
            model: None,
            credential_id: None,
            preview: preview.map(str::to_string),
            active_run: None,
            todos_open: None,
            task: None,
            goal_armed: None,
        }
    }

    #[test]
    fn a_multi_select_question_collects_every_toggled_label() {
        let mut panel = Panel::question(question(true));
        assert!(panel.submit().is_none(), "nothing chosen yet");
        panel.toggle();
        panel.move_cursor(1);
        panel.toggle();
        let answer = panel.submit().expect("answer");
        assert_eq!(answer["answers"], serde_json::json!([["src", "docs"]]));
    }

    #[test]
    fn a_submitted_answer_is_not_sent_twice_while_the_panel_waits() {
        let mut panel = Panel::question(question(false));
        assert!(panel.submit().is_some(), "first Enter answers");
        assert!(
            panel.submit().is_none(),
            "a second Enter must not answer the same question again"
        );
    }

    #[test]
    fn a_single_choice_question_accepts_a_typed_answer() {
        let mut panel = Panel::question(question(false));
        // The custom row sits directly after the two options.
        panel.move_cursor(2);
        assert!(panel.begin_typing(), "the custom row starts typing");
        for character in "src/new.rs".chars() {
            panel.type_char(character);
        }
        assert!(panel.accept_typing());
        let answer = panel.submit().expect("answer");
        assert_eq!(answer["answers"], serde_json::json!([["src/new.rs"]]));
    }

    #[test]
    fn a_typed_answer_must_not_be_blank() {
        let mut panel = Panel::question(question(false));
        panel.move_cursor(2);
        assert!(panel.begin_typing());
        assert!(!panel.accept_typing(), "an empty answer is refused");
        assert!(panel.submit().is_none(), "nothing chosen yet");
    }

    #[test]
    fn a_question_panel_rejects_with_its_bound_hash() {
        let panel = Panel::question(question(false));
        let rejection = panel.rejection().expect("rejection");
        assert_eq!(rejection["question_id"], "run-1/call_2");
        assert_eq!(rejection["input_hash"], "b".repeat(64));
    }

    #[test]
    fn an_approval_response_echoes_the_binding_identities() {
        let view = ApprovalView {
            request_id: "run-1/call_1".into(),
            tool: "bash".into(),
            resource: "ls".into(),
            input: serde_json::json!({}),
            input_hash: "c".repeat(64),
            policy_revision: "rev-2".into(),
            matcher: Some(serde_json::json!({"kind": "builtin"})),
            expires_at_ms: None,
            review: None,
        };
        let response = view.response("allow");
        assert_eq!(response["request_id"], "run-1/call_1");
        assert_eq!(response["decision"], "allow");
        assert_eq!(response["policy_revision"], "rev-2");
        assert_eq!(response["matcher"]["kind"], "builtin");
    }

    /// A wide glyph leaves its next cell as a continuation. Copying that cell
    /// put a space after every Chinese character, so a copied sentence read
    /// "无 失 败" instead of "无失败".
    #[test]
    fn a_drag_over_wide_glyphs_copies_them_without_gaps() {
        let inner = Rect::new(0, 0, 6, 1);
        // What the buffer holds for "无失败": each glyph, then its continuation.
        let row = ["无", " ", "失", " ", "败", " "]
            .iter()
            .map(|cell| cell.to_string())
            .collect::<Vec<_>>();
        assert_eq!(
            selection_text(&[row], inner, Position::new(0, 0), Position::new(5, 0)),
            "无失败"
        );
    }

    #[test]
    fn a_mouse_drag_copies_the_cells_it_covered() {
        let inner = Rect::new(1, 2, 6, 3);
        let cells = |text: &str| text.chars().map(|c| c.to_string()).collect::<Vec<_>>();
        let rendered = vec![cells("abc   "), cells("def   "), cells("ghi   ")];
        // One row, trailing blanks trimmed.
        assert_eq!(
            selection_text(&rendered, inner, Position::new(2, 2), Position::new(4, 2)),
            "bc"
        );
        // A drag that crosses rows reads left-to-right, top-to-bottom.
        assert_eq!(
            selection_text(&rendered, inner, Position::new(2, 2), Position::new(3, 3)),
            "bc\ndef"
        );
        // A drag that leaves the pane clamps instead of panicking.
        assert_eq!(
            selection_text(&rendered, inner, Position::new(1, 2), Position::new(9, 9)),
            "abc\ndef\nghi"
        );
        // Blank cells copy nothing.
        assert_eq!(
            selection_text(&rendered, inner, Position::new(5, 2), Position::new(6, 2)),
            ""
        );
    }
}

#[cfg(test)]
mod draft_gap_tests {
    use super::*;

    /// The header naming what is being thought and the answer that follows are
    /// two different things, so a blank row has to separate them. Without it a
    /// reasoning model's stream read as one wall of prose: the summary line and
    /// the first line of the answer sat on adjacent rows.
    #[test]
    fn the_thinking_header_is_separated_from_the_answer() {
        let palette =
            crate::theme::builtin(crate::theme::DEFAULT_THEME, crate::theme::ThemeMode::Dark)
                .expect("theme");
        let theme = Theme {
            name: "t".into(),
            palette,
        };
        let rows = draft_lines(
            &[
                DraftPart::Reasoning("a thought".into()),
                DraftPart::Text("the answer".into()),
            ],
            &theme,
            Lang::En,
            0,
        );
        let text: Vec<String> = rows
            .iter()
            .map(|row| row.line.spans.iter().map(|s| s.content.as_ref()).collect())
            .collect();
        assert!(text[0].contains("Thinking"), "{text:?}");
        assert_eq!(
            text[1], "",
            "a blank row separates header from answer: {text:?}"
        );
        assert!(text[2].starts_with("● the answer"), "{text:?}");
    }

    /// An answer with no reasoning keeps its first row: the separator belongs
    /// between two things, not above the only one.
    #[test]
    fn an_answer_without_thinking_starts_on_the_first_row() {
        let palette =
            crate::theme::builtin(crate::theme::DEFAULT_THEME, crate::theme::ThemeMode::Dark)
                .expect("theme");
        let theme = Theme {
            name: "t".into(),
            palette,
        };
        let rows = draft_lines(&[DraftPart::Text("the answer".into())], &theme, Lang::En, 0);
        let text: Vec<String> = rows
            .iter()
            .map(|row| row.line.spans.iter().map(|s| s.content.as_ref()).collect())
            .collect();
        assert!(text[0].starts_with("● the answer"), "{text:?}");
    }

    fn strip_theme() -> Theme {
        Theme {
            name: crate::theme::DEFAULT_THEME.to_string(),
            palette: crate::theme::builtin(
                crate::theme::DEFAULT_THEME,
                crate::theme::ThemeMode::Dark,
            )
            .expect("theme"),
        }
    }

    /// The embedded host takes the facts row over: the strip paints nothing,
    /// but the wire still names every segment with the cells a synthesized
    /// press from the host lands on.
    #[test]
    fn embedded_session_strip_paints_nothing_and_reports_the_wire() {
        let mut shell = Shell::new(Path::new("/tmp/pane-test"), strip_theme());
        shell.set_embedded_footer(true);
        shell.status.model = Some("deepseek-v4".into());
        shell.status.hints.push(StatusHint {
            text: "auto".into(),
            warning: true,
            success: false,
            segment: Some(FooterSegment::ApprovalMode),
        });
        let width = 80u16;
        let height = 24u16;
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(width, height))
                .expect("terminal");
        terminal.draw(|frame| shell.render(frame)).expect("draw");
        let painted: String = terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|cell| cell.symbol())
            .collect();
        assert!(
            !painted.contains("deepseek-v4"),
            "the model fact leaked into the painted row: {painted}"
        );
        assert!(
            !painted.contains(concat!("miao ", env!("CARGO_PKG_VERSION"))),
            "the version leaked into the painted row: {painted}"
        );
        let wire = shell.footer_wire().expect("the wire survives the takeover");
        let ids: Vec<&str> = wire.iter().map(|seg| seg.id).collect();
        assert_eq!(ids, vec!["approval", "model"], "{wire:?}");
        assert_eq!(wire[0].text, "! auto", "{wire:?}");
        assert_eq!(wire[1].text, "deepseek-v4", "{wire:?}");
        // Labels only: the host's row is its own surface, so the cells stay
        // zero — an older host that still synthesizes by cell refuses the
        // press instead of landing it on the transcript.
        assert_eq!(wire[0].row, 0, "{wire:?}");
        assert_eq!(wire[0].start, 0, "{wire:?}");
        assert_eq!(wire[0].end, 0, "{wire:?}");
    }

    /// The armed leader keeps the host facts. An embedded host has no menu to
    /// paint, so clearing the wire took the whole row and the version chip away
    /// until the next change; a plain terminal still paints the menu over its
    /// own facts row.
    #[test]
    fn an_armed_leader_keeps_the_host_facts() {
        let mut shell = Shell::new(Path::new("/tmp/pane-test"), strip_theme());
        shell.set_embedded_footer(true);
        shell.status.model = Some("deepseek-v4".into());
        shell.set_leader_hint(Some("ctrl+x".into()));
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(80, 24)).expect("terminal");
        terminal.draw(|frame| shell.render(frame)).expect("draw");
        let painted: String = terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|cell| cell.symbol())
            .collect();
        assert!(
            !painted.contains("deepseek-v4"),
            "the facts leaked behind the leader menu: {painted}"
        );
        let wire = shell.footer_wire().expect("the facts survive the leader");
        let ids: Vec<&str> = wire.iter().map(|seg| seg.id).collect();
        assert_eq!(ids, vec!["model"], "{wire:?}");
        assert_eq!(wire[0].text, "deepseek-v4", "{wire:?}");
    }

    /// The landing merges the same way under an embedded host: the box pins
    /// to the last row with no painted facts row, and the wire names the
    /// model and the provider tail serving it.
    #[test]
    fn embedded_landing_paints_no_facts_and_reports_the_wire() {
        let mut shell = Shell::new(Path::new("."), strip_theme());
        shell.set_embedded_footer(true);
        shell.status.model = Some("deepseek-v4".into());
        shell.status.provider = Some("volcengine · mtp".into());
        let mut home = Home::new(strip_theme());
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(80, 24)).expect("terminal");
        terminal
            .draw(|frame| shell.render_landing(frame, &mut home))
            .expect("draw");
        // The host footer owns the strip's facts in embedded mode, so the
        // composer box pins to the window's last row with no facts row under
        // it. The landing header still names the model — that line is the
        // header's own job, not the strip's.
        let row = |y: u16| {
            (0..80u16)
                .map(|x| terminal.backend().buffer()[(x, y)].symbol())
                .collect::<String>()
        };
        assert!(
            row(23).contains('┘'),
            "the box pins to the window's last row: {:?}",
            row(23)
        );
        assert!(
            !row(23).contains("volcengine"),
            "the landing facts leaked under the box: {:?}",
            row(23)
        );
        let wire = shell.footer_wire().expect("the landing wire survives");
        let ids: Vec<&str> = wire.iter().map(|seg| seg.id).collect();
        assert_eq!(ids, vec!["model", "provider"], "{wire:?}");
        assert_eq!(wire[1].text, "volcengine · mtp", "{wire:?}");
    }

    /// The wire keeps the row's reading order: the state first, then the
    /// approval hint, the model, and the provider tail that serves it. The
    /// cost summary is not a fact about what answers, so it never takes the
    /// provider slot.
    #[test]
    fn the_wire_reads_state_approval_model_then_provider() {
        let mut shell = Shell::new(Path::new("/tmp/pane-test"), strip_theme());
        shell.status = StatusStrip {
            state: Some("Idle".into()),
            model: Some("deepseek-v4-1-flash-261017".into()),
            provider: Some("volcengine · openai-chat".into()),
            usage: Some("4 turns · 12k in · 900 out".into()),
            hints: vec![StatusHint {
                text: "auto-approve".into(),
                warning: true,
                success: false,
                segment: Some(FooterSegment::ApprovalMode),
            }],
        };
        let wire = shell.footer_wire().expect("there are facts");
        let pairs: Vec<(&str, &str)> = wire.iter().map(|seg| (seg.id, seg.text.as_str())).collect();
        assert_eq!(
            pairs,
            vec![
                ("state", "Idle"),
                ("approval", "! auto-approve"),
                ("model", "deepseek-v4-1-flash-261017"),
                ("provider", "volcengine · openai-chat"),
            ],
            "{wire:?}"
        );
        assert!(
            !wire.iter().any(|seg| seg.text.contains("turns")),
            "the cost summary took a fact slot: {wire:?}"
        );
    }

    /// Two paints must leave two segments, not four: the strip's hits belong
    /// to the frame that laid them out, and the merged-footer wire reports
    /// exactly what is on screen now. The ranges were never cleared between
    /// paints, so every frame appended its spans and a session's wire grew
    /// without bound.
    #[test]
    fn repeated_session_paints_do_not_stack_the_wire() {
        let mut shell = Shell::new(Path::new("/tmp/pane-test"), strip_theme());
        shell.set_embedded_footer(true);
        shell.status.model = Some("deepseek-v4".into());
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(80, 24)).expect("terminal");
        for _ in 0..2 {
            terminal.draw(|frame| shell.render(frame)).expect("draw");
        }
        let wire = shell.footer_wire().expect("the wire survives");
        assert_eq!(wire.len(), 1, "model segs stacked across paints: {wire:?}");
    }

    #[test]
    fn repeated_landing_paints_do_not_stack_the_wire() {
        let mut shell = Shell::new(Path::new("."), strip_theme());
        shell.set_embedded_footer(true);
        shell.status.model = Some("deepseek-v4".into());
        shell.status.provider = Some("volcengine · mtp".into());
        let mut home = Home::new(strip_theme());
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(80, 24)).expect("terminal");
        for _ in 0..2 {
            terminal
                .draw(|frame| shell.render_landing(frame, &mut home))
                .expect("draw");
        }
        let wire = shell.footer_wire().expect("the landing wire survives");
        assert_eq!(
            wire.len(),
            2,
            "landing segs stacked across paints: {wire:?}"
        );
    }
}

#[cfg(test)]
mod layout_alignment_tests {
    use super::*;

    /// The three columns have to agree on their edges: the transcript's text,
    /// the composer's box, and the sidebar's rule. An inset on the transcript
    /// alone left its text floating a cell inside the box below it, which is
    /// what the operator sees as "the left column does not line up".
    #[test]
    fn the_transcript_the_composer_and_the_sidebar_share_their_edges() {
        let palette =
            crate::theme::builtin(crate::theme::DEFAULT_THEME, crate::theme::ThemeMode::Dark)
                .expect("theme");
        let mut shell = Shell::new(
            std::path::Path::new("."),
            Theme {
                name: crate::theme::DEFAULT_THEME.to_string(),
                palette,
            },
        );
        shell.set_transcript(&Transcript {
            entries: vec![Entry::User {
                text: "hello".into(),
                seq: 1,
            }],
            ..Transcript::default()
        });
        let width = 200u16;
        let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(width, 24))
            .expect("terminal");
        terminal.draw(|frame| shell.render(frame)).expect("draw");
        let buffer = terminal.backend().buffer();
        let rows: Vec<String> = (0..24)
            .map(|y| {
                (0..width)
                    .map(|x| {
                        buffer
                            .cell(ratatui::prelude::Position::new(x, y))
                            .map(|cell| cell.symbol().to_string())
                            .unwrap_or_default()
                    })
                    .collect()
            })
            .collect();
        let first_painted = |needle: &str| {
            rows.iter()
                .find(|row| row.contains(needle))
                .and_then(|row| row.find(needle))
                .unwrap_or_else(|| panic!("{needle} is painted: {rows:?}"))
        };
        let marker = first_painted("❯");
        let input = first_painted("┌");
        assert_eq!(
            marker, input,
            "the transcript starts on the composer's column"
        );
        assert_eq!(marker, 0, "and that column is the window's first");

        // The sidebar's rule divides the body. The transcript's text must not
        // run past it, and the sidebar's content must start after it.
        let rule_cell = body_columns(Rect::new(0, 0, width, 1))
            .1
            .expect("the sidebar is shown")
            .x;
        let rule = rule_cell as usize;
        assert!(rule > 0, "the rule sits between the two columns: {rule}");
        assert!(
            (0..24).any(|y| buffer[(rule_cell, y)].symbol() == DIVIDER_RULE),
            "the sidebar rule is painted: {rows:?}"
        );
        // The transcript's column ends where the rule begins, so no transcript
        // glyph is painted on or past it.
        for row in &rows {
            if let Some(index) = row.find("hello") {
                let end = row[..index].len() + "hello".len();
                assert!(
                    end <= rule,
                    "transcript text ends before the rule: {row:?} rule={rule}"
                );
            }
        }
    }
}

#[cfg(test)]
mod draft_tool_tests {
    use super::*;

    /// A tool call that runs mid-stream is work the turn did, so the draft
    /// paints it as a `✓ bash …` row instead of waiting for the commit. Without
    /// this the operator saw the answer's paragraphs with no sign of the calls
    /// between them.
    #[test]
    fn a_streamed_tool_call_paints_a_tool_row() {
        let palette =
            crate::theme::builtin(crate::theme::DEFAULT_THEME, crate::theme::ThemeMode::Dark)
                .expect("theme");
        let theme = Theme {
            name: crate::theme::DEFAULT_THEME.to_string(),
            palette,
        };
        let tools = [(
            "run_command".to_string(),
            r#"{"argv":["echo","hi"]}"#.to_string(),
        )];
        let rows = draft_lines(
            &[
                DraftPart::Text("done".into()),
                DraftPart::Call {
                    name: tools[0].0.clone(),
                    arguments: tools[0].1.clone(),
                },
            ],
            &theme,
            Lang::En,
            0,
        );
        let text: Vec<String> = rows
            .iter()
            .map(|row| row.line.spans.iter().map(|s| s.content.as_ref()).collect())
            .collect();
        let joined = text.join("\n");
        assert!(
            joined.contains("bash"),
            "the tool row names the tool: {joined}"
        );
        assert!(
            joined.contains("echo hi"),
            "and the command it ran: {joined}"
        );
    }
}

#[cfg(test)]
mod interleave_tests {
    use super::*;

    /// A provider turn is prose, a call, more prose, another call. The draft
    /// must paint that arrival order: grouping the text and then the calls put
    /// every `bash` row after the whole answer, which is neither what happened
    /// nor what the committed message shows — the transcript rearranged itself
    /// when the turn committed.
    #[test]
    fn a_streamed_turn_keeps_its_arrival_order() {
        let palette =
            crate::theme::builtin(crate::theme::DEFAULT_THEME, crate::theme::ThemeMode::Dark)
                .expect("theme");
        let theme = Theme {
            name: crate::theme::DEFAULT_THEME.to_string(),
            palette,
        };
        let parts = vec![
            DraftPart::Text("first paragraph".into()),
            DraftPart::Call {
                name: "run_command".into(),
                arguments: r#"{"argv":["echo","one"]}"#.into(),
            },
            DraftPart::Text("second paragraph".into()),
            DraftPart::Call {
                name: "run_command".into(),
                arguments: r#"{"argv":["echo","two"]}"#.into(),
            },
        ];
        let rows = draft_lines(&parts, &theme, Lang::En, 0);
        let text: Vec<String> = rows
            .iter()
            .map(|row| row.line.spans.iter().map(|s| s.content.as_ref()).collect())
            .collect();
        let joined = text.join("\n");
        let first = joined.find("first paragraph").expect("first paragraph");
        let one = joined.find("echo one").expect("first call");
        let second = joined.find("second paragraph").expect("second paragraph");
        let two = joined.find("echo two").expect("second call");
        assert!(
            first < one && one < second && second < two,
            "the turn keeps its arrival order:\n{joined}"
        );
    }
}

#[cfg(test)]
mod final_layout_check {
    use super::*;
    /// Assert every cell in the window carries a page background. A cell left
    /// at the terminal default is a band of the terminal's own colour showing
    /// through the layout.
    #[test]
    fn no_cell_falls_back_to_the_terminal_default() {
        let palette =
            crate::theme::builtin(crate::theme::DEFAULT_THEME, crate::theme::ThemeMode::Dark)
                .expect("theme");
        let theme = Theme {
            name: "t".into(),
            palette,
        };
        for (w, h) in [(120u16, 20u16), (200, 40), (100, 12), (80, 10)] {
            let mut shell = Shell::new(std::path::Path::new("."), theme.clone());
            let mut terminal =
                ratatui::Terminal::new(ratatui::backend::TestBackend::new(w, h)).expect("terminal");
            terminal.draw(|f| shell.render(f)).expect("draw");
            let buf = terminal.backend().buffer();
            let holes: Vec<(u16, u16)> = (0..h)
                .flat_map(|y| (0..w).map(move |x| (x, y)))
                .filter(|(x, y)| {
                    // A wide symbol owns the cell after it: the rule's `│ `
                    // is two columns, and the glyph (or its trailing space on
                    // a narrower terminal) carries that cell's background.
                    if *x > 0
                        && buf
                            .cell(ratatui::prelude::Position::new(*x - 1, *y))
                            .is_some_and(|c| UnicodeWidthStr::width(c.symbol()) > 1)
                    {
                        return false;
                    }
                    buf.cell(ratatui::prelude::Position::new(*x, *y))
                        .is_some_and(|c| c.bg == ratatui::style::Color::Reset)
                })
                .collect();
            assert!(
                holes.is_empty(),
                "{w}x{h}: {} cell(s) kept the terminal's default background: {:?}",
                holes.len(),
                &holes[..holes.len().min(10)]
            );
        }
    }

    #[test]
    fn a_configured_status_line_paints_one_row_above_the_facts() {
        let palette =
            crate::theme::builtin(crate::theme::DEFAULT_THEME, crate::theme::ThemeMode::Dark)
                .expect("theme");
        let theme = Theme {
            name: "t".into(),
            palette,
        };
        let mut shell = Shell::new(std::path::Path::new("."), theme);
        shell.set_status_line(Some("42% ctx · cache 97%".into()));
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(100, 24)).expect("terminal");
        terminal.draw(|f| shell.render(f)).expect("draw");
        let buffer = terminal.backend().buffer();
        let text: String = (0..24)
            .flat_map(|y| (0..100).map(move |x| (x, y)))
            .filter_map(|(x, y)| {
                buffer
                    .cell(ratatui::prelude::Position::new(x, y))
                    .map(|cell| cell.symbol().to_string())
            })
            .collect();
        assert!(
            text.contains("42% ctx · cache 97%"),
            "the operator's row is painted"
        );
    }

    /// The rule separates the columns, so the last paint of a frame owns it. A
    /// band that padded to its own edge, or a wide glyph clipped at the last
    /// column, used to overwrite that cell on Windows: the divider came back
    /// broken and tinted with the row's colour.
    #[test]
    fn the_sidebar_rule_survives_every_row_of_a_frame() {
        let palette =
            crate::theme::builtin(crate::theme::DEFAULT_THEME, crate::theme::ThemeMode::Dark)
                .expect("theme");
        let theme = Theme {
            name: crate::theme::DEFAULT_THEME.to_string(),
            palette,
        };
        let mut shell = Shell::new(std::path::Path::new("."), theme);
        let width = 160u16;
        let rule = body_columns(Rect::new(0, 0, width, 1))
            .1
            .expect("the sidebar is shown")
            .x;
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(width, 24)).unwrap();
        terminal.draw(|frame| shell.render(frame)).unwrap();
        let buffer = terminal.backend().buffer();
        for y in 0..24 {
            let cell = &buffer[(rule, y)];
            assert_eq!(cell.symbol(), DIVIDER_RULE, "row {y} lost the rule");
            assert_eq!(cell.bg, palette.background, "row {y} tinted the rule");
            assert_eq!(
                cell.diff_option,
                CellDiffOption::AlwaysUpdate,
                "row {y} let the terminal keep a dropped rule"
            );
            let gutter = &buffer[(rule - 1, y)];
            assert_eq!(gutter.symbol(), " ", "row {y} prints beside the rule");
            assert_eq!(gutter.bg, palette.background, "row {y} tinted the gutter");
        }
    }

    /// A frame whose rule cell did not change still has to send it: the
    /// terminal may have dropped that row, and ratatui otherwise skips equal
    /// cells. `AlwaysUpdate` keeps the divider in every diff.
    #[test]
    fn the_sidebar_rule_is_emitted_even_when_unchanged() {
        let palette =
            crate::theme::builtin(crate::theme::DEFAULT_THEME, crate::theme::ThemeMode::Dark)
                .expect("theme");
        let theme = Theme {
            name: crate::theme::DEFAULT_THEME.to_string(),
            palette,
        };
        let width = 160u16;
        let height = 24u16;
        let rule = body_columns(Rect::new(0, 0, width, 1))
            .1
            .expect("the sidebar is shown")
            .x;
        let mut shell = Shell::new(std::path::Path::new("."), theme);
        let mut first =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(width, height)).unwrap();
        first.draw(|frame| shell.render(frame)).unwrap();
        let previous = first.backend().buffer().clone();
        let mut second =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(width, height)).unwrap();
        second.draw(|frame| shell.render(frame)).unwrap();
        let updates = previous.diff(second.backend().buffer());
        for y in 0..height {
            assert!(
                updates.iter().any(|(x, row, cell)| {
                    *x == rule && *row == y && cell.symbol() == DIVIDER_RULE
                }),
                "row {y} kept the stale terminal instead of the rule"
            );
        }
    }

    /// No pane is laid out beside the rule, so that column is empty whoever
    /// paints the frame, and a wide glyph that ends in it stays: erasing it, as
    /// the divider once did, dropped the last character of a Chinese line.
    #[test]
    fn the_column_beside_the_rule_stays_empty() {
        let mut buffer = ratatui::buffer::Buffer::empty(Rect::new(0, 0, 20, 2));
        buffer[(6, 0)].set_symbol("中");
        buffer[(7, 1)].set_symbol("文");
        paint_divider(&mut buffer, Rect::new(8, 0, 12, 2), Style::new());
        assert_eq!(
            buffer[(6, 0)].symbol(),
            "中",
            "a glyph ending beside the rule was erased"
        );
        for y in 0..2 {
            assert_eq!(
                buffer[(7, y)].symbol(),
                " ",
                "row {y} kept a glyph beside the rule"
            );
            assert_eq!(
                buffer[(8, y)].symbol(),
                DIVIDER_RULE,
                "row {y} lost the rule"
            );
        }
    }

    /// A wide glyph occupies the column beside the rule in the terminal. That
    /// column goes out only when it changes, so a frame that leaves the glyph
    /// alone does not print a space over its second half and erase it.
    #[test]
    fn an_unchanged_gutter_is_not_sent_over_a_wide_glyph() {
        let paint = |text: &str| {
            let style = Style::new().bg(Color::Rgb(1, 2, 3));
            let mut buffer = ratatui::buffer::Buffer::empty(Rect::new(0, 0, 20, 2));
            buffer[(6, 0)].set_symbol(text).set_style(style);
            paint_divider(&mut buffer, Rect::new(8, 0, 12, 2), style);
            buffer
        };
        let first = paint("中");
        let second = paint("中");
        let again = first.diff(&second);
        assert!(
            again.iter().all(|(x, _, _)| *x == 8),
            "an unchanged frame sent the column beside the rule: {again:?}"
        );
        let narrow = paint("x");
        let replaced = first.diff(&narrow);
        assert!(
            replaced
                .iter()
                .any(|(x, y, cell)| *x == 7 && *y == 0 && cell.symbol() == " "),
            "the column the glyph covered was not sent back: {replaced:?}"
        );
    }

    /// A frame that moved the body still carries every rule cell: the rule is
    /// ASCII and one column, so a dirty rule re-encoded with its row lands
    /// where the buffer put it, and `AlwaysUpdate` is what heals a row the
    /// terminal dropped. Withholding the rule from a scrolling frame, as the
    /// ambiguous `│` once required, is what left the gap in place.
    #[test]
    fn a_moved_body_still_carries_the_rule() {
        let palette =
            crate::theme::builtin(crate::theme::DEFAULT_THEME, crate::theme::ThemeMode::Dark)
                .expect("theme");
        let theme = Theme {
            name: crate::theme::DEFAULT_THEME.to_string(),
            palette,
        };
        let width = 160u16;
        let height = 24u16;
        let rule = body_columns(Rect::new(0, 0, width, 1))
            .1
            .expect("the sidebar is shown")
            .x;
        let mut shell = Shell::new(std::path::Path::new("."), theme);
        let mut transcript = Transcript {
            entries: vec![Entry::User {
                text: "hello".into(),
                seq: 1,
            }],
            ..Transcript::default()
        };
        shell.set_transcript(&transcript);
        let mut first =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(width, height)).unwrap();
        first.draw(|frame| shell.render(frame)).unwrap();
        let previous = first.backend().buffer().clone();
        transcript.entries.push(Entry::User {
            text: "again".into(),
            seq: 2,
        });
        shell.set_transcript(&transcript);
        let mut second =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(width, height)).unwrap();
        second.draw(|frame| shell.render(frame)).unwrap();
        let moved = previous.diff(second.backend().buffer());
        for y in 0..height {
            assert!(
                moved
                    .iter()
                    .any(|(x, row, cell)| *x == rule && *row == y && cell.symbol() == DIVIDER_RULE),
                "row {y} was not carried while the body moved"
            );
        }
    }

    /// The rule declares the two cells a CJK console may use, and the glyph
    /// itself is the box-drawing line, not the dashed ASCII one.
    #[test]
    fn the_rule_declares_the_two_cells_a_cjk_console_uses() {
        assert_eq!(DIVIDER_RULE, "│ ");
        assert_eq!(DIVIDER_RULE.width(), 2, "the buffer's declared width");
        assert!(
            !DIVIDER_RULE.contains('|'),
            "the ASCII bar is dashed between cells"
        );
    }

    /// A CJK console lays `│` out over two cells. The rule declares both, so
    /// the diff never carries a write for the second one: that write would
    /// cover the glyph's second half and bring back the broken rule.
    #[test]
    fn the_diff_never_writes_over_the_rules_second_cell() {
        let mut buffer = ratatui::buffer::Buffer::empty(Rect::new(0, 0, 20, 1));
        paint_divider(&mut buffer, Rect::new(8, 0, 12, 1), Style::new());
        // Force a change on the cell a wide `│` would occupy.
        buffer[(9, 0)].set_symbol("x");
        let previous = ratatui::buffer::Buffer::empty(Rect::new(0, 0, 20, 1));
        let updates = previous.diff(&buffer);
        assert!(
            updates
                .iter()
                .any(|(x, _, cell)| *x == 8 && cell.symbol() == DIVIDER_RULE),
            "the rule itself is carried"
        );
        assert!(
            !updates.iter().any(|(x, _, _)| *x == 9),
            "a write on the rule's second cell covers half the glyph"
        );
    }
}

#[cfg(test)]
mod table_layout_tests {
    use super::*;
    use unicode_width::UnicodeWidthChar;

    fn theme() -> Theme {
        Theme {
            name: crate::theme::DEFAULT_THEME.to_string(),
            palette: crate::theme::builtin(
                crate::theme::DEFAULT_THEME,
                crate::theme::ThemeMode::Dark,
            )
            .expect("theme"),
        }
    }

    fn painted(line: &Line<'static>) -> String {
        line.spans
            .iter()
            .map(|span| span.content.as_ref())
            .collect()
    }

    /// Display-cell positions of `needle`, so a row's grid columns can be
    /// compared independently of the bytes or chars its cells hold.
    fn separators(line: &str, needle: char) -> Vec<usize> {
        let mut column = 0;
        let mut found = Vec::new();
        for character in line.chars() {
            if character == needle {
                found.push(column);
            }
            column += character.width().unwrap_or(0);
        }
        found
    }

    const TABLE: &str = "| model | notes |\n| --- | --- |\n| deepseek-v4 | a long note that has to be clipped so the grid stays readable |";

    /// Columns keep their real widths when they fit, and shrink together when
    /// they do not, so the table always lands inside the pane.
    #[test]
    fn columns_shrink_to_the_width_they_have() {
        assert_eq!(fit_columns(&[3, 4], 40), vec![3, 4]);
        let narrow = fit_columns(&[10, 40, 8], 40);
        let total = narrow.iter().sum::<usize>() + 3 * (narrow.len() - 1);
        assert!(total <= 40, "{narrow:?} is {total} cells");
        assert!(
            narrow.iter().all(|width| *width >= 3),
            "a column kept room for a clipped cell: {narrow:?}"
        );
        let floor = fit_columns(&[5, 5], 9);
        assert_eq!(floor, vec![3, 3], "both columns share the shrink");
    }

    /// A table row is laid out to the pane width once; it is never folded by
    /// the prose wrapper. Every line keeps the same separator columns, and a
    /// cell that does not fit ends in `…`.
    #[test]
    fn a_wide_table_keeps_its_grid_without_folding_cells() {
        let rows = prose_lines(TABLE, &theme());
        let wrapped = wrap_rows(&rows, 50);
        assert_eq!(wrapped.len(), rows.len(), "a table row folded");
        for line in &wrapped {
            assert!(
                line.width() <= 50,
                "{:?} is {} cells",
                painted(line),
                line.width()
            );
        }
        let rule = painted(&wrapped[1]);
        let columns = separators(&rule, '┼');
        assert_eq!(columns.len(), 1, "the rule names the column break");
        for line in &wrapped[2..] {
            assert_eq!(
                separators(&painted(line), '│'),
                columns,
                "{:?} does not line up with the rule {rule:?}",
                painted(line)
            );
        }
        assert!(
            painted(&wrapped[2]).contains('…'),
            "the clipped cell is marked: {:?}",
            painted(&wrapped[2])
        );
    }

    /// Hovering a laid-out table row exposes the whole row, and only inside
    /// the columns the table occupies.
    #[test]
    fn hovering_a_table_row_reaches_the_whole_row() {
        let mut shell = Shell::new(Path::new("."), theme());
        shell.set_transcript(&Transcript {
            entries: vec![Entry::Assistant {
                agent: None,
                model: None,
                parts: vec![Part::Text(TABLE.into())],
            }],
            ..Transcript::default()
        });
        let width = 100u16;
        let height = 40u16;
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(width, height)).unwrap();
        terminal.draw(|frame| shell.render(frame)).unwrap();

        let hover = shell
            .transcript
            .table_hover
            .iter()
            .find(|hover| !hover.header.is_empty())
            .expect("the table body row is reachable")
            .clone();
        assert_eq!(hover.cells[0], "deepseek-v4");
        assert!(hover.cells[1].contains("grid stays readable"));
        assert!(hover.span.1 > hover.span.0, "the table has a width");
        assert!(
            shell
                .transcript
                .hover_table(hover.span.0, hover.row)
                .is_some(),
            "the pointer is on the table"
        );
        assert!(
            shell
                .transcript
                .hover_table(hover.span.0.saturating_sub(1), hover.row)
                .is_none(),
            "the bullet column is not the table"
        );
        assert!(
            shell
                .transcript
                .hover_table(hover.span.0, hover.row + 100)
                .is_none(),
            "another row is not the table"
        );
    }

    /// The floating tip shows the full cells the grid clipped, with their
    /// column names, wrapped inside the panel.
    #[test]
    fn the_table_tip_shows_what_the_grid_clipped() {
        let header = vec!["notes".to_string()];
        let cells = vec![format!(
            "{} grid stays readable",
            "a long note that has to be clipped so the ".repeat(3)
        )];
        let width = 90u16;
        let height = 24u16;
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(width, height)).unwrap();
        terminal
            .draw(|frame| render_table_tip(frame, (4, 4), &header, &cells, &theme()))
            .unwrap();
        let screen: String = terminal
            .backend()
            .buffer()
            .content
            .chunks(width as usize)
            .map(|row| row.iter().map(|cell| cell.symbol()).collect::<String>())
            .collect();
        assert!(screen.contains("notes: a long note"), "{screen}");
        assert!(
            screen.contains("readable"),
            "the tip keeps the tail the grid clipped: {screen}"
        );
    }
}

#[cfg(test)]
mod title_branch_tests {
    use super::git_branch;
    use std::path::PathBuf;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("miao-title-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("scratch dir");
        dir
    }

    /// The title is painted before anything else is read, so its branch comes
    /// from the one file that names it: a checkout, a linked worktree that
    /// keeps `.git` as a pointer, a detached HEAD, and a directory that is not
    /// a repository at all.
    #[test]
    fn the_title_reads_the_branch_from_head_without_running_git() {
        let checkout = scratch("checkout");
        std::fs::create_dir_all(checkout.join(".git")).expect("git dir");
        std::fs::write(checkout.join(".git/HEAD"), "ref: refs/heads/feature\n").expect("head");
        assert_eq!(git_branch(&checkout), "feature");

        let workspace = scratch("worktree");
        let git_dir = scratch("gitdir");
        std::fs::write(git_dir.join("HEAD"), "ref: refs/heads/wt-branch\n").expect("head");
        std::fs::write(
            workspace.join(".git"),
            format!("gitdir: {}\n", git_dir.display()),
        )
        .expect("pointer");
        assert_eq!(git_branch(&workspace), "wt-branch");

        std::fs::write(
            git_dir.join("HEAD"),
            "0123456789abcdef0123456789abcdef01234567\n",
        )
        .expect("detached head");
        assert_eq!(
            git_branch(&workspace),
            "HEAD",
            "git's own word for a detached HEAD"
        );

        let plain = scratch("plain");
        assert_eq!(git_branch(&plain), "no git");

        for dir in [&checkout, &workspace, &git_dir, &plain] {
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}

#[cfg(test)]
mod active_tasks_tests {
    use super::{
        active_tasks_rows, render_active_tasks, ActiveTaskRow, Lang, Theme, ACTIVE_TASKS_MAX_ROWS,
    };
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;

    #[test]
    fn active_tasks_tray_renders_rows_and_caps_overflow() {
        assert_eq!(active_tasks_rows(&[]), 0);
        let tasks = (0..6)
            .map(|i| ActiveTaskRow {
                timestamp: Some(format!("14:15:0{i}")),
                label: format!("gh pr checks 170{i} --watch"),
                status: "running · 1m 20s".into(),
                warning: false,
            })
            .collect::<Vec<_>>();
        assert_eq!(active_tasks_rows(&tasks[..2]), 2);
        assert_eq!(active_tasks_rows(&tasks), ACTIVE_TASKS_MAX_ROWS + 1);

        let backend = TestBackend::new(80, 6);
        let mut terminal = Terminal::new(backend).unwrap();
        let theme = Theme {
            name: crate::theme::DEFAULT_THEME.to_string(),
            palette: crate::theme::builtin(
                crate::theme::DEFAULT_THEME,
                crate::theme::ThemeMode::Dark,
            )
            .unwrap(),
        };
        terminal
            .draw(|frame| {
                render_active_tasks(frame, frame.area(), &tasks, Lang::En, &theme);
            })
            .unwrap();
        let rendered = (0..6)
            .map(|y| {
                (0..80)
                    .map(|x| terminal.backend().buffer()[(x, y)].symbol())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n");
        assert!(rendered.contains("[14:15:00]"), "{rendered}");
        assert!(rendered.contains("gh pr checks 1700 --watch"), "{rendered}");
        assert!(rendered.contains("running · 1m 20s"), "{rendered}");
        assert!(rendered.contains("+2 more tasks"), "{rendered}");
    }

    #[test]
    fn shimmer_spans_preserves_text_moves_highlight_and_falls_back_for_indexed_colors() {
        use ratatui::style::Color;
        let base = Color::Rgb(80, 120, 200);
        let highlight = Color::Rgb(240, 245, 255);
        let text = "思考中 · Thinking";
        let early = super::shimmer_spans(text, base, highlight, 3);
        let later = super::shimmer_spans(text, base, highlight, 8);
        assert_eq!(
            early.iter().map(|s| s.content.as_ref()).collect::<String>(),
            text
        );
        assert_eq!(
            later.iter().map(|s| s.content.as_ref()).collect::<String>(),
            text
        );
        assert!(
            early.iter().any(|s| s.style.fg != Some(base)),
            "active sweep should brighten graphemes near the highlight center"
        );
        assert_ne!(
            early.iter().map(|s| s.style.fg).collect::<Vec<_>>(),
            later.iter().map(|s| s.style.fg).collect::<Vec<_>>(),
            "highlight band should advance across ticks"
        );

        let fallback = super::shimmer_spans(text, Color::Cyan, Color::White, 3);
        assert_eq!(fallback.len(), 1);
        assert_eq!(fallback[0].style.fg, Some(Color::Cyan));
        assert_eq!(fallback[0].content.as_ref(), text);
    }
}
