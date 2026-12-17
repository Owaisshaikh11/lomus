use super::state::Breakpoint;
use super::text::{
    display_width, sanitize_terminal_text, truncate_end_graphemes, truncate_middle_graphemes,
};
use super::theme::{Theme, glyphs};
use lomus_core::{SyncPhase, SyncProgressEvent};
use ratatui::text::{Line, Span};
use std::time::Instant;

const SPINNER_FRAMES: [&str; 4] = ["◐", "◓", "◑", "◒"];
const SPINNER_INTERVAL_MS: u128 = 120;
const ETA_WARMUP_SECS: f64 = 1.5;
const ETA_MIN_ITEMS: usize = 3;
const ETA_MIN_BYTES: u64 = 256 * 1024;
const EMA_ALPHA: f64 = 0.35;

/// Origin of the active sync run (onboarding Stage 4 or background View 1–4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncOrigin {
    Onboarding,
    Background,
}

/// Execution state of an individual phase row in the pipeline checklist.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SyncStepStatus {
    Pending,
    Active,
    Done(String),
    Failed(String),
}

/// One step row inside [`SyncLiveState`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncPhaseStep {
    pub phase: SyncPhase,
    pub label: &'static str,
    pub status: SyncStepStatus,
}

/// Live UI model tracking an in-flight sync or seed reconciliation run, including EMA ETA & animation.
#[derive(Debug, Clone)]
pub struct SyncLiveState {
    pub origin: SyncOrigin,
    pub reduced_motion: bool,
    pub started_at: Instant,
    pub phase_started_at: Instant,
    pub last_sample_at: Option<Instant>,
    pub last_sample_items: usize,
    pub last_sample_bytes: u64,
    pub ema_items_per_sec: Option<f64>,
    pub ema_bytes_per_sec: Option<f64>,
    pub spinner_idx: usize,
    pub pulse_idx: usize,
    pub last_anim_tick: Instant,
    pub active_phase: Option<SyncPhase>,
    pub current_item: Option<String>,
    pub items_done: usize,
    pub items_total: Option<usize>,
    pub bytes_done: u64,
    pub bytes_total: Option<u64>,
    pub cancelling: bool,
    pub finished_ok: Option<String>,
    pub failed_error: Option<String>,
    pub steps: Vec<SyncPhaseStep>,
}

impl SyncLiveState {
    /// Creates a new live tracker for an upcoming planning or sync run.
    pub fn new(origin: SyncOrigin, initial_phase: SyncPhase, reduced_motion: bool) -> Self {
        Self::new_at(origin, initial_phase, reduced_motion, Instant::now())
    }

    pub fn new_at(
        origin: SyncOrigin,
        initial_phase: SyncPhase,
        reduced_motion: bool,
        now: Instant,
    ) -> Self {
        let steps = default_pipeline_steps(initial_phase);
        Self {
            origin,
            reduced_motion,
            started_at: now,
            phase_started_at: now,
            last_sample_at: None,
            last_sample_items: 0,
            last_sample_bytes: 0,
            ema_items_per_sec: None,
            ema_bytes_per_sec: None,
            spinner_idx: 0,
            pulse_idx: 0,
            last_anim_tick: now,
            active_phase: Some(initial_phase),
            current_item: None,
            items_done: 0,
            items_total: None,
            bytes_done: 0,
            bytes_total: None,
            cancelling: false,
            finished_ok: None,
            failed_error: None,
            steps,
        }
    }

    /// Re-seeds a new sync run while optionally preserving an already-completed `PlanningSeed` step.
    pub fn reset_for_followup_sync(
        &mut self,
        initial_phase: SyncPhase,
        keep_planning_done: bool,
        now: Instant,
    ) {
        let prev_planning = if keep_planning_done {
            self.steps
                .iter()
                .find(|s| s.phase == SyncPhase::PlanningSeed)
                .cloned()
        } else {
            None
        };
        self.phase_started_at = now;
        self.last_sample_at = None;
        self.last_sample_items = 0;
        self.last_sample_bytes = 0;
        self.ema_items_per_sec = None;
        self.ema_bytes_per_sec = None;
        self.active_phase = Some(initial_phase);
        self.current_item = None;
        self.items_done = 0;
        self.items_total = None;
        self.bytes_done = 0;
        self.bytes_total = None;
        self.cancelling = false;
        self.finished_ok = None;
        self.failed_error = None;
        let mut steps = default_pipeline_steps(initial_phase);
        if let Some(plan_step) = prev_planning
            && !steps.iter().any(|s| s.phase == SyncPhase::PlanningSeed)
        {
            steps.insert(0, plan_step);
        }
        self.steps = steps;
    }

    pub fn is_active(&self) -> bool {
        self.finished_ok.is_none() && self.failed_error.is_none()
    }

    pub fn tick(&mut self, now: Instant) {
        if self.reduced_motion || !self.is_active() {
            return;
        }
        if now
            .saturating_duration_since(self.last_anim_tick)
            .as_millis()
            >= SPINNER_INTERVAL_MS
        {
            self.last_anim_tick = now;
            self.spinner_idx = (self.spinner_idx + 1) % SPINNER_FRAMES.len();
            self.pulse_idx = self.pulse_idx.wrapping_add(1);
        }
    }

    pub fn spinner_glyph(&self) -> &'static str {
        if self.cancelling {
            glyphs::WARN
        } else if self.failed_error.is_some() {
            glyphs::ERR
        } else if self.finished_ok.is_some() {
            glyphs::SYNCED
        } else if self.reduced_motion {
            SPINNER_FRAMES[0]
        } else {
            SPINNER_FRAMES[self.spinner_idx % SPINNER_FRAMES.len()]
        }
    }

    /// Applies an incoming [`SyncProgressEvent`] and updates smoothed throughput / EMA ETA state.
    pub fn apply_event(&mut self, event: SyncProgressEvent, now: Instant) {
        let phase_changed = self.active_phase != Some(event.phase);
        if phase_changed {
            if let Some(prev) = self.active_phase {
                for step in &mut self.steps {
                    if step.phase == prev && matches!(step.status, SyncStepStatus::Active) {
                        step.status = SyncStepStatus::Done("Done".to_string());
                    }
                }
            }
            self.active_phase = Some(event.phase);
            self.phase_started_at = now;
            self.last_sample_at = Some(now);
            self.last_sample_items = event.items_done;
            self.last_sample_bytes = event.bytes_done;
            self.ema_items_per_sec = None;
            self.ema_bytes_per_sec = None;
        }

        self.ensure_step(event.phase);
        self.items_done = event.items_done;
        self.items_total = event.items_total;
        self.bytes_done = event.bytes_done;
        self.bytes_total = event.bytes_total;
        self.current_item = event
            .current_item
            .as_deref()
            .map(sanitize_terminal_text)
            .filter(|s| !s.is_empty());

        if event.phase_completed {
            let note = format_completed_step_note(&event);
            if let Some(step) = self.steps.iter_mut().find(|s| s.phase == event.phase) {
                step.status = SyncStepStatus::Done(note);
            }
            return;
        }

        if let Some(step) = self.steps.iter_mut().find(|s| s.phase == event.phase) {
            step.status = SyncStepStatus::Active;
        }

        // Update EMA throughput every >= 250ms when work actually advanced (avoid resetting timestamp on zero-delta events).
        if let Some(prev_at) = self.last_sample_at {
            let dt = now.saturating_duration_since(prev_at).as_secs_f64();
            if dt >= 0.25 {
                let d_items = event.items_done.saturating_sub(self.last_sample_items);
                let d_bytes = event.bytes_done.saturating_sub(self.last_sample_bytes);
                if d_items > 0 {
                    let inst_rate = d_items as f64 / dt;
                    self.ema_items_per_sec = Some(match self.ema_items_per_sec {
                        Some(prev) => EMA_ALPHA * inst_rate + (1.0 - EMA_ALPHA) * prev,
                        None => inst_rate,
                    });
                    self.last_sample_items = event.items_done;
                }
                if d_bytes > 0 {
                    let inst_rate = d_bytes as f64 / dt;
                    self.ema_bytes_per_sec = Some(match self.ema_bytes_per_sec {
                        Some(prev) => EMA_ALPHA * inst_rate + (1.0 - EMA_ALPHA) * prev,
                        None => inst_rate,
                    });
                    self.last_sample_bytes = event.bytes_done;
                }
                if d_items > 0 || d_bytes > 0 {
                    self.last_sample_at = Some(now);
                }
            }
        } else {
            self.last_sample_at = Some(now);
            self.last_sample_items = event.items_done;
            self.last_sample_bytes = event.bytes_done;
        }
    }

    pub fn mark_finished(&mut self, summary: String) {
        for step in &mut self.steps {
            if matches!(step.status, SyncStepStatus::Active) {
                step.status = SyncStepStatus::Done("Done".to_string());
            }
        }
        self.current_item = None;
        self.cancelling = false;
        self.finished_ok = Some(sanitize_terminal_text(&summary));
    }

    pub fn mark_failed(&mut self, err: String) {
        let clean = sanitize_terminal_text(&err);
        if let Some(active) = self.active_phase {
            self.ensure_step(active);
            if let Some(step) = self.steps.iter_mut().find(|s| s.phase == active) {
                step.status = SyncStepStatus::Failed(clean.clone());
            }
        }
        self.cancelling = false;
        self.failed_error = Some(clean);
    }

    fn ensure_step(&mut self, phase: SyncPhase) {
        if self.steps.iter().any(|s| s.phase == phase) {
            return;
        }
        let step = SyncPhaseStep {
            phase,
            label: phase.label(),
            status: SyncStepStatus::Active,
        };
        if let Some(clean_pos) = self
            .steps
            .iter()
            .position(|s| s.phase == SyncPhase::CleaningUp)
        {
            self.steps.insert(clean_pos, step);
        } else {
            self.steps.push(step);
        }
    }

    /// Returns `(fraction_0_to_1, rate_label, eta_label)` using byte progress for transfers and item progress otherwise.
    pub fn telemetry(&self, now: Instant) -> (Option<f64>, Option<String>, Option<String>) {
        let phase_elapsed = now
            .saturating_duration_since(self.phase_started_at)
            .as_secs_f64();
        let prefer_bytes = matches!(
            self.active_phase,
            Some(SyncPhase::StagingBlobs | SyncPhase::DownloadingTracks)
        ) && self.bytes_total.is_some_and(|b| b > 0);

        if prefer_bytes && let Some(total_b) = self.bytes_total {
            let (frac, rate, eta) = compute_rate_and_eta(
                self.bytes_done,
                total_b,
                phase_elapsed,
                ETA_MIN_BYTES,
                1.0,
                self.ema_bytes_per_sec,
            );
            return (
                Some(frac),
                rate.map(|r| format!("{}/s", format_bytes(r as u64))),
                eta,
            );
        }

        if let Some(total) = self.items_total
            && total > 0
        {
            let (frac, rate, eta) = compute_rate_and_eta(
                self.items_done as u64,
                total as u64,
                phase_elapsed,
                ETA_MIN_ITEMS as u64,
                0.05,
                self.ema_items_per_sec,
            );
            return (Some(frac), rate.map(|r| format!("{r:.1}/s")), eta);
        }

        (None, None, None)
    }

    pub fn elapsed_secs(&self, now: Instant) -> u64 {
        now.saturating_duration_since(self.started_at).as_secs()
    }

    /// Compact badge text rendered inside the persistent Top Status Bar.
    pub fn top_bar_label(&self, bp: Breakpoint, now: Instant) -> String {
        if self.cancelling {
            return "Cancelling…".to_string();
        }
        let phase_short = self
            .active_phase
            .map(SyncPhase::short_label)
            .unwrap_or("Syncing");
        let (frac, _, eta) = self.telemetry(now);
        if bp == Breakpoint::Narrow {
            if let Some(total) = self.items_total
                && total > 0
            {
                return format!("{}/{}", self.items_done.min(total), total);
            }
            if let Some(f) = frac {
                return format!("{}%", (f * 100.0).round() as usize);
            }
            return format!("{phase_short}…");
        }

        let mut parts = vec![phase_short.to_string()];
        if let Some(total) = self.items_total
            && total > 0
        {
            parts.push(format!("{}/{}", self.items_done.min(total), total));
        }
        if let Some(eta_s) = eta {
            parts.push(eta_s);
        }
        parts.join(" · ")
    }

    /// Renders a sleek 1-line progress strip for the global shell notice row.
    pub fn render_progress_strip_line(
        &self,
        max_w: usize,
        now: Instant,
        theme: Theme,
    ) -> Line<'static> {
        let spinner = self.spinner_glyph();
        let (frac, rate, eta) = self.telemetry(now);
        let phase_name = if self.cancelling {
            "Cancelling cleanly…"
        } else {
            self.active_phase
                .map(SyncPhase::short_label)
                .unwrap_or("Syncing")
        };

        let mut spans = vec![
            Span::styled(format!(" {spinner} "), theme.info),
            Span::styled(format!("{phase_name} "), theme.accent_soft),
        ];

        let gauge_w = if max_w >= 96 { 14 } else { 10 };
        spans.extend(render_gauge_spans(
            frac,
            gauge_w,
            self.pulse_idx,
            self.reduced_motion,
            theme,
        ));

        let mut meta_parts = Vec::new();
        if let Some(f) = frac {
            meta_parts.push(format!("{}%", (f * 100.0).round() as usize));
        }
        if let Some(total) = self.items_total
            && total > 0
        {
            meta_parts.push(format!("{}/{}", self.items_done.min(total), total));
        }
        if let Some(total_b) = self.bytes_total
            && total_b > 0
        {
            meta_parts.push(format!(
                "{}/{}",
                format_bytes(self.bytes_done.min(total_b)),
                format_bytes(total_b)
            ));
        }
        if let Some(r) = rate {
            meta_parts.push(r);
        }
        if let Some(e) = eta {
            meta_parts.push(e);
        }
        if meta_parts.is_empty() {
            meta_parts.push(format_elapsed(self.elapsed_secs(now)));
        }

        let right_hint = if max_w >= 72 { " [2] Details " } else { "" };
        let used_prefix: usize = spans
            .iter()
            .map(|s| display_width(s.content.as_ref()))
            .sum();
        let right_w = display_width(right_hint);
        let middle_budget = max_w.saturating_sub(used_prefix + right_w + 1);

        let mut middle = format!(" {}", meta_parts.join(" · "));
        if let Some(item) = &self.current_item
            && middle_budget > display_width(&middle) + 12
        {
            let item_budget = middle_budget.saturating_sub(display_width(&middle) + 3);
            let clean_item = truncate_middle_graphemes(item, item_budget);
            if !clean_item.is_empty() {
                middle.push_str(" · ");
                middle.push_str(&clean_item);
            }
        }
        let clean_middle = truncate_end_graphemes(&middle, middle_budget);
        let pad = middle_budget.saturating_sub(display_width(&clean_middle));
        spans.push(Span::styled(clean_middle, theme.ink_secondary));
        if pad > 0 {
            spans.push(Span::raw(" ".repeat(pad)));
        }
        if !right_hint.is_empty() {
            spans.push(Span::styled(right_hint.to_string(), theme.keycap));
        }
        Line::from(spans)
    }

    /// Renders the detailed multi-line Sync Status Card shared by Onboarding Stage 4 and View 2.
    pub fn render_status_card_lines(
        &self,
        max_w: usize,
        compact: bool,
        now: Instant,
        theme: Theme,
    ) -> Vec<Line<'static>> {
        let mut lines = Vec::new();
        let (frac, rate, eta) = self.telemetry(now);
        let elapsed = format_elapsed(self.elapsed_secs(now));
        let spinner = self.spinner_glyph();

        let headline = if self.cancelling {
            "Cancelling sync cleanly (finishing current step)…".to_string()
        } else if let Some(err) = &self.failed_error {
            format!("Sync failed: {err}")
        } else if let Some(done) = &self.finished_ok {
            done.clone()
        } else {
            self.active_phase
                .map(SyncPhase::label)
                .unwrap_or("Synchronizing Catalog & Library Root")
                .to_string()
        };
        let headline_style = if self.failed_error.is_some() {
            theme.status_error
        } else if self.finished_ok.is_some() {
            theme.status_synced
        } else if self.cancelling {
            theme.status_warning
        } else {
            theme.info
        };

        lines.push(Line::from(vec![
            Span::styled(format!("{spinner} "), headline_style),
            Span::styled(
                truncate_end_graphemes(&headline, max_w.saturating_sub(14)),
                headline_style,
            ),
            Span::styled(format!("  {elapsed}"), theme.ink_muted),
        ]));
        lines.push(Line::default());

        // Gauge + quantitative telemetry row.
        if self.is_active() {
            let gauge_w = max_w.saturating_sub(34).clamp(10, 24);
            let mut gauge_spans =
                render_gauge_spans(frac, gauge_w, self.pulse_idx, self.reduced_motion, theme);

            let mut stats = Vec::new();
            if let Some(f) = frac {
                stats.push(format!("{}%", (f * 100.0).round() as usize));
            }
            if let Some(total) = self.items_total
                && total > 0
            {
                stats.push(format!("{}/{}", self.items_done.min(total), total));
            }
            if let Some(total_b) = self.bytes_total
                && total_b > 0
            {
                stats.push(format!(
                    "{} / {}",
                    format_bytes(self.bytes_done.min(total_b)),
                    format_bytes(total_b)
                ));
            }
            if let Some(r) = rate {
                stats.push(r);
            }
            if let Some(e) = eta {
                stats.push(e);
            } else if frac.is_none() {
                stats.push(indeterminate_hint(self.active_phase).to_string());
            }

            if !stats.is_empty() {
                gauge_spans.push(Span::styled(
                    truncate_end_graphemes(
                        &format!("  {}", stats.join(" · ")),
                        max_w.saturating_sub(gauge_w + 3),
                    ),
                    theme.ink_primary,
                ));
            }
            lines.push(Line::from(gauge_spans));

            // Live current item / action line.
            if let Some(item) = &self.current_item {
                let verb = action_verb(self.active_phase);
                let prefix = format!("  {} {verb}: ", glyphs::FOCUS);
                let item_budget = max_w.saturating_sub(display_width(&prefix));
                lines.push(Line::from(vec![
                    Span::styled(prefix, theme.ink_muted),
                    Span::styled(
                        truncate_middle_graphemes(item, item_budget),
                        theme.ink_primary,
                    ),
                ]));
            } else {
                lines.push(Line::from(Span::styled(
                    format!(
                        "  {} {}",
                        glyphs::FOCUS,
                        indeterminate_hint(self.active_phase)
                    ),
                    theme.ink_muted,
                )));
            }
        }

        if !compact && !self.steps.is_empty() {
            lines.push(Line::default());
            for step in &self.steps {
                let (glyph, g_style, label_style, note) = match &step.status {
                    SyncStepStatus::Pending => (
                        glyphs::LOCAL_ONLY,
                        theme.ink_muted,
                        theme.ink_muted,
                        String::new(),
                    ),
                    SyncStepStatus::Active => (
                        spinner,
                        theme.info,
                        theme.accent_soft,
                        "in progress".to_string(),
                    ),
                    SyncStepStatus::Done(summary) => (
                        glyphs::SYNCED,
                        theme.status_synced,
                        theme.ink_primary,
                        summary.clone(),
                    ),
                    SyncStepStatus::Failed(err) => (
                        glyphs::ERR,
                        theme.status_error,
                        theme.status_error,
                        err.clone(),
                    ),
                };
                let left = format!("  {glyph} {}", step.label);
                let note_clean = if note.is_empty() {
                    String::new()
                } else {
                    format!("  ({note})")
                };
                let left_clean = truncate_end_graphemes(
                    &left,
                    max_w.saturating_sub(display_width(&note_clean).min(28)),
                );
                let right_budget = max_w.saturating_sub(display_width(&left_clean));
                lines.push(Line::from(vec![
                    Span::styled(left_clean, label_style),
                    Span::styled(
                        truncate_end_graphemes(&note_clean, right_budget),
                        if matches!(step.status, SyncStepStatus::Failed(_)) {
                            g_style
                        } else {
                            theme.ink_muted
                        },
                    ),
                ]));
            }
        }

        lines
    }
}

fn default_pipeline_steps(initial_phase: SyncPhase) -> Vec<SyncPhaseStep> {
    match initial_phase {
        SyncPhase::PlanningSeed => vec![SyncPhaseStep {
            phase: SyncPhase::PlanningSeed,
            label: SyncPhase::PlanningSeed.label(),
            status: SyncStepStatus::Active,
        }],
        SyncPhase::ApplyingSeed => vec![
            SyncPhaseStep {
                phase: SyncPhase::ApplyingSeed,
                label: SyncPhase::ApplyingSeed.label(),
                status: SyncStepStatus::Active,
            },
            SyncPhaseStep {
                phase: SyncPhase::CleaningUp,
                label: SyncPhase::CleaningUp.label(),
                status: SyncStepStatus::Pending,
            },
        ],
        _ => vec![
            SyncPhaseStep {
                phase: SyncPhase::PullingCatalog,
                label: SyncPhase::PullingCatalog.label(),
                status: if initial_phase == SyncPhase::PullingCatalog {
                    SyncStepStatus::Active
                } else {
                    SyncStepStatus::Pending
                },
            },
            SyncPhaseStep {
                phase: SyncPhase::ScanningLibrary,
                label: SyncPhase::ScanningLibrary.label(),
                status: SyncStepStatus::Pending,
            },
            SyncPhaseStep {
                phase: SyncPhase::ReconcilingCatalog,
                label: SyncPhase::ReconcilingCatalog.label(),
                status: SyncStepStatus::Pending,
            },
            SyncPhaseStep {
                phase: SyncPhase::PushingCatalog,
                label: SyncPhase::PushingCatalog.label(),
                status: SyncStepStatus::Pending,
            },
            SyncPhaseStep {
                phase: SyncPhase::CleaningUp,
                label: SyncPhase::CleaningUp.label(),
                status: SyncStepStatus::Pending,
            },
        ],
    }
}

fn render_gauge_spans(
    frac: Option<f64>,
    width: usize,
    pulse_idx: usize,
    reduced_motion: bool,
    theme: Theme,
) -> Vec<Span<'static>> {
    let w = width.max(6);
    let mut spans = Vec::with_capacity(4);
    spans.push(Span::styled("[", theme.ink_muted));
    if let Some(f) = frac {
        let filled = ((f.clamp(0.0, 1.0) * w as f64).round() as usize).min(w);
        let empty = w.saturating_sub(filled);
        if filled > 0 {
            spans.push(Span::styled("█".repeat(filled), theme.accent));
        }
        if empty > 0 {
            spans.push(Span::styled("░".repeat(empty), theme.ink_muted));
        }
    } else {
        let seg = 3usize.min(w);
        let span_range = w.saturating_sub(seg);
        let pos = if reduced_motion || span_range == 0 {
            span_range / 2
        } else {
            let cycle = span_range * 2;
            let step = pulse_idx % cycle;
            if step <= span_range {
                step
            } else {
                cycle - step
            }
        };
        let left_pad = pos;
        let right_pad = w.saturating_sub(left_pad + seg);
        if left_pad > 0 {
            spans.push(Span::styled(" ".repeat(left_pad), theme.ink_muted));
        }
        if seg >= 2 {
            spans.push(Span::styled("━".repeat(seg - 1), theme.accent));
            spans.push(Span::styled("━", theme.info));
        } else {
            spans.push(Span::styled("━", theme.info));
        }
        if right_pad > 0 {
            spans.push(Span::styled(" ".repeat(right_pad), theme.ink_muted));
        }
    }
    spans.push(Span::styled("]", theme.ink_muted));
    spans
}

fn compute_rate_and_eta(
    done: u64,
    total: u64,
    phase_elapsed: f64,
    min_work: u64,
    min_rate: f64,
    ema_rate: Option<f64>,
) -> (f64, Option<f64>, Option<String>) {
    let clamped_done = done.min(total);
    let frac = (clamped_done as f64 / total as f64).clamp(0.0, 1.0);
    let warmed_up = phase_elapsed >= ETA_WARMUP_SECS && clamped_done >= min_work;
    let overall_rate = warmed_up.then(|| clamped_done as f64 / phase_elapsed);
    let rate = ema_rate
        .or(overall_rate)
        .filter(|r| *r > min_rate && phase_elapsed >= ETA_WARMUP_SECS);
    let eta = if warmed_up && total > clamped_done {
        rate.map(|r| format_eta(((total - clamped_done) as f64 / r).ceil() as u64))
    } else {
        None
    };
    (frac, rate, eta)
}

fn format_completed_step_note(ev: &SyncProgressEvent) -> String {
    if let Some(total_b) = ev.bytes_total
        && total_b > 0
    {
        return format!("{} · {}", ev.items_done, format_bytes(total_b));
    }
    if ev.phase == SyncPhase::CleaningUp {
        return "complete".to_string();
    }
    match ev.items_total {
        Some(0) => "none".to_string(),
        Some(t) if t == ev.items_done => format!("{t} done"),
        _ => format!("{}", ev.items_done),
    }
}

fn action_verb(phase: Option<SyncPhase>) -> &'static str {
    match phase {
        Some(SyncPhase::PlanningSeed) => "Inspecting",
        Some(SyncPhase::ApplyingSeed) => "Aligning",
        Some(SyncPhase::PullingCatalog) => "Pulling",
        Some(SyncPhase::ScanningLibrary) => "Hashing",
        Some(SyncPhase::ReconcilingCatalog) => "Reconciling",
        Some(SyncPhase::PushingCatalog) => "Pushing",
        Some(SyncPhase::DiscoveringDevices) => "Scanning",
        Some(SyncPhase::StagingBlobs) => "Uploading",
        Some(SyncPhase::DownloadingCoverArt | SyncPhase::DownloadingTracks) => "Downloading",
        Some(SyncPhase::CleaningUp) | None => "Working",
    }
}

fn indeterminate_hint(phase: Option<SyncPhase>) -> &'static str {
    match phase {
        Some(SyncPhase::PlanningSeed) => "Waiting on server snapshot…",
        Some(SyncPhase::PullingCatalog) => "Waiting on Catalog server…",
        Some(SyncPhase::DiscoveringDevices) => "Discovering LAN Devices…",
        Some(SyncPhase::CleaningUp) => "Finalizing local Catalog…",
        _ => "Working…",
    }
}

/// Formats remaining duration compactly (`~12s left`, `~2m 05s left`).
pub fn format_eta(secs: u64) -> String {
    if secs < 60 {
        format!("~{secs}s left")
    } else {
        let mins = secs / 60;
        let rem = secs % 60;
        format!("~{mins}m {rem:02}s left")
    }
}

/// Formats elapsed duration compactly (`00:14`).
pub fn format_elapsed(secs: u64) -> String {
    let mins = secs / 60;
    let rem = secs % 60;
    format!("{mins:02}:{rem:02}")
}

/// Formats byte sizes cleanly (`42.8 MB`, `480 KB`).
pub fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.2} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.0} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn eta_respects_warmup_and_computes_ema_after_threshold() {
        let t0 = Instant::now();
        let mut live = SyncLiveState::new_at(
            SyncOrigin::Onboarding,
            SyncPhase::ScanningLibrary,
            false,
            t0,
        );

        // Before warm-up (< 1.5s), ETA stays suppressed even if items advance.
        live.apply_event(
            SyncProgressEvent {
                phase: SyncPhase::ScanningLibrary,
                items_done: 5,
                items_total: Some(100),
                bytes_done: 0,
                bytes_total: None,
                current_item: Some("Mix/01.flac".to_string()),
                phase_completed: false,
            },
            t0 + Duration::from_millis(500),
        );
        let (frac, rate, eta) = live.telemetry(t0 + Duration::from_millis(500));
        assert_eq!(frac, Some(0.05));
        assert!(rate.is_none());
        assert!(eta.is_none());

        // After >= 1.5s and >= 3 items, EMA rate and ETA appear.
        live.apply_event(
            SyncProgressEvent {
                phase: SyncPhase::ScanningLibrary,
                items_done: 25,
                items_total: Some(100),
                bytes_done: 0,
                bytes_total: None,
                current_item: Some("Mix/25.flac".to_string()),
                phase_completed: false,
            },
            t0 + Duration::from_secs(2),
        );
        let (frac2, rate2, eta2) = live.telemetry(t0 + Duration::from_secs(2));
        assert_eq!(frac2, Some(0.25));
        assert!(rate2.is_some());
        assert!(eta2.is_some());
    }

    #[test]
    fn sanitizes_control_sequences_and_preserves_extensions_in_status_card() {
        let t0 = Instant::now();
        let mut live =
            SyncLiveState::new_at(SyncOrigin::Background, SyncPhase::ScanningLibrary, true, t0);
        live.apply_event(
            SyncProgressEvent {
                phase: SyncPhase::ScanningLibrary,
                items_done: 10,
                items_total: Some(20),
                bytes_done: 0,
                bytes_total: None,
                current_item: Some(
                    "\x1b[31m03 - Very Long Ambient Audio Track Name\x1b[0m.flac".to_string(),
                ),
                phase_completed: false,
            },
            t0 + Duration::from_secs(2),
        );
        let lines =
            live.render_status_card_lines(44, false, t0 + Duration::from_secs(2), Theme::new(true));
        let rendered: String = lines
            .iter()
            .map(|l| {
                l.spans
                    .iter()
                    .map(|s| s.content.as_ref())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n");
        assert!(!rendered.contains('\x1b'));
        assert!(rendered.contains(".flac"));
        assert!(rendered.contains("[█████░░░░░]"));
        assert!(rendered.contains("50%"));
    }
}
