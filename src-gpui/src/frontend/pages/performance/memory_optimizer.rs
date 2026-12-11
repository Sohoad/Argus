//! The memory optimizer's row on the memory page, and the clock that lets a
//! pass run by itself: on a threshold, on an interval, or while the machine
//! sits idle.
//!
//! The row is folded to one line: the name, what the last pass did, a chevron
//! that opens the settings, and the button. It wears no frame of its own — the
//! memory page's other rows do not — so it reads as another row of the page
//! until it is opened. Every setting carries a note on hover saying what it
//! does and what it costs.
//!
//! A pass walks every process and talks to the memory manager, so it runs on a
//! thread of its own and the line says what it found when it answers. The
//! clock is a timer of the window's background executor: it only reads the
//! latest snapshot and asks the policy module, so it costs a comparison per
//! tick rather than a sample.

use super::super::super::widgets::{ButtonExt as _, ToastKind, Tone};
use super::super::super::*;
use argus_core::memory_optimizer::{self as native, OptimizeOptions, OptimizeOutcome, TrimError};
use argus_view_logic::memory_optimizer::{
    AUTO, DEEP_STANDBY, IDLE, IDLE_CHOICES, INTERVAL, INTERVAL_CHOICES, PURGE_STANDBY, Reading,
    SKIP_ACTIVE, THRESHOLD, THRESHOLD_CHOICES, TRIM_FILE_CACHE, TRIM_WORKING_SETS, Trigger,
    trigger,
};

/// How often the triggers are checked. A threshold crossing is the reason for
/// most passes, and half a minute is quick enough to answer one without
/// keeping the processor busy.
const TICK: Duration = Duration::from_secs(30);

/// How wide a trigger's name is, so the three segmented controls line up.
const CHOICE_LABEL: f32 = 84.;

impl Desktop {
    /// The memory optimizer as one row of the memory page: its name, the last
    /// pass, the chevron that opens the settings and the button. No frame: the
    /// page's other rows have none.
    pub(super) fn memory_optimizer_section(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = self.nav.palette;
        let expanded = self.memory_opt.expanded;
        let head = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .pt(px(14.))
            .border_t_1()
            .border_color(p.stroke)
            .child(icon("MemoryIcon", p.memory).size(px(16.)))
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(theme::font(14.))
                    .font_weight(theme::LABEL_WEIGHT)
                    .child(label("performance.memory.optimizer.title")),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(theme::font(12.))
                            .text_color(p.muted)
                            .child(self.optimizer_status()),
                    )
                    .child(
                        self.btn_small_glyph(
                            "memory-expand",
                            "",
                            if expanded { "ChevronUp" } else { "ChevronDown" },
                            16.,
                            Tone::Ghost,
                        )
                        .role(Role::Button)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.memory_opt.expanded = !this.memory_opt.expanded;
                            cx.notify();
                        })),
                    ),
            )
            .child(self.optimizer_run_button(window, cx));
        let mut row = div().flex().flex_col().gap(px(8.)).child(head);
        if expanded {
            row = row.child(self.optimizer_settings(window, cx));
        }
        row.into_any_element()
    }

    /// The settings under the folded row: what a pass cleans, then the three
    /// automatic triggers, each with a note on what it does on hover.
    fn optimizer_settings(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let p = self.nav.palette;
        let settings = self.memory_opt.settings;
        let clean = vec![
            self.optimizer_row(
                "memory-trim-working-sets",
                "performance.memory.optimizer.trimWorkingSets",
                "performance.memory.optimizer.hint.trimWorkingSets",
                settings.trim_working_sets,
                TRIM_WORKING_SETS,
                window,
                cx,
            ),
            self.optimizer_row(
                "memory-purge-standby",
                "performance.memory.optimizer.purgeStandby",
                "performance.memory.optimizer.hint.purgeStandby",
                settings.purge_standby,
                PURGE_STANDBY,
                window,
                cx,
            ),
            self.optimizer_row(
                "memory-deep-standby",
                "performance.memory.optimizer.deepStandby",
                "performance.memory.optimizer.hint.deepStandby",
                settings.deep_standby,
                DEEP_STANDBY,
                window,
                cx,
            ),
            self.optimizer_row(
                "memory-trim-file-cache",
                "performance.memory.optimizer.trimFileCache",
                "performance.memory.optimizer.hint.trimFileCache",
                settings.trim_file_cache,
                TRIM_FILE_CACHE,
                window,
                cx,
            ),
            self.optimizer_row(
                "memory-skip-active",
                "performance.memory.optimizer.skipActive",
                "performance.memory.optimizer.hint.skipActive",
                settings.skip_active,
                SKIP_ACTIVE,
                window,
                cx,
            ),
        ];
        let auto = div()
            .id("memory-auto-row")
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.))
            .h(px(28.))
            .tooltip(|window, cx| {
                widgets::tooltip(label("performance.memory.optimizer.hint.auto"), window, cx)
            })
            .child(
                div()
                    .text_size(theme::font(13.))
                    .font_weight(theme::LABEL_WEIGHT)
                    .child(label("performance.memory.optimizer.auto")),
            )
            .child(self.toggle(
                "memory-auto",
                label("performance.memory.optimizer.auto"),
                settings.auto_enabled,
                false,
                |this, on, window, cx| {
                    this.preference(AUTO, json!(on), window, cx);
                },
                window,
                cx,
            ));
        let triggers = div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .when(!settings.auto_enabled, |d| d.opacity(0.45))
            .child(
                self.optimizer_choice(
                    "memory-threshold",
                    "performance.memory.optimizer.threshold",
                    "performance.memory.optimizer.hint.threshold",
                    THRESHOLD,
                    settings.threshold_percent.into(),
                    &THRESHOLD_CHOICES
                        .iter()
                        .map(|value| (*value as u16, self.optimizer_percent(*value)))
                        .collect::<Vec<_>>(),
                    cx,
                ),
            )
            .child(
                self.optimizer_choice(
                    "memory-interval",
                    "performance.memory.optimizer.interval",
                    "performance.memory.optimizer.hint.interval",
                    INTERVAL,
                    settings.interval_minutes,
                    &INTERVAL_CHOICES
                        .iter()
                        .map(|value| (*value, self.optimizer_minutes(*value)))
                        .collect::<Vec<_>>(),
                    cx,
                ),
            )
            .child(
                self.optimizer_choice(
                    "memory-idle",
                    "performance.memory.optimizer.idle",
                    "performance.memory.optimizer.hint.idle",
                    IDLE,
                    settings.idle_minutes,
                    &IDLE_CHOICES
                        .iter()
                        .map(|value| (*value, self.optimizer_minutes(*value)))
                        .collect::<Vec<_>>(),
                    cx,
                ),
            );
        let group = |key: &str| {
            div()
                .text_size(theme::font(12.))
                .font_weight(theme::LABEL_WEIGHT)
                .text_color(p.muted)
                .child(label(key))
        };
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .pt(px(4.))
            .child(group("performance.memory.optimizer.cleanup"))
            .children(clean)
            .child(div().h(px(1.)).w_full().bg(p.stroke).my(px(2.)))
            .child(auto)
            .child(triggers)
            .child(
                div()
                    .mt(px(2.))
                    .text_size(theme::font(12.))
                    .text_color(p.muted)
                    .child(label("performance.memory.optimizer.note")),
            )
            .into_any_element()
    }

    /// The button that runs a pass now, or says one is running.
    fn optimizer_run_button(&self, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let running = self.memory_opt.running;
        let button = self.btn(
            "memory-optimize-run",
            if running {
                tr!("performance.memory.optimizer.running")
            } else {
                tr!("performance.memory.optimizer.run")
            },
            Some("BoltIcon"),
            Tone::Accent,
        );
        if running {
            button.inert(true).into_any_element()
        } else {
            button
                .on_click(cx.listener(|this, _, window, cx| {
                    this.run_memory_pass(None, window, cx);
                }))
                .into_any_element()
        }
    }

    /// What the last pass did, in one line beside the title: what started it,
    /// and how much memory came back.
    fn optimizer_status(&self) -> String {
        let Some(outcome) = self.memory_opt.last else {
            return label("performance.memory.optimizer.never");
        };
        let freed = theme::memory(outcome.released() as f64);
        let reason = match self.memory_opt.trigger {
            Some(trigger) => format!(
                "{} · ",
                label(&format!(
                    "performance.memory.optimizer.trigger.{}",
                    trigger.as_str()
                ))
            ),
            None => String::new(),
        };
        format!(
            "{reason}{}",
            tr!(
                "performance.memory.optimizer.lastFreed",
                value = freed,
                processes = outcome.processes_trimmed
            )
        )
    }

    /// One switch of the card: its name on the left, the switch on the right,
    /// both on the same row height as the others, with `hint` on hover.
    #[allow(clippy::too_many_arguments)]
    fn optimizer_row(
        &self,
        id: &'static str,
        title: &'static str,
        hint: &'static str,
        value: bool,
        key: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        div()
            .id(id)
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.))
            .h(px(28.))
            .tooltip(move |window, cx| widgets::tooltip(label(hint), window, cx))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(theme::font(13.))
                    .child(label(title)),
            )
            .child(self.toggle(
                id,
                label(title),
                value,
                false,
                move |this, on, window, cx| {
                    this.preference(key, json!(on), window, cx);
                },
                window,
                cx,
            ))
            .into_any_element()
    }

    /// One trigger: its name, then a segmented control of values, `0` reading
    /// as off, with `hint` on hover over the name.
    #[allow(clippy::too_many_arguments)]
    fn optimizer_choice(
        &self,
        id: &str,
        title: &'static str,
        hint: &'static str,
        key: &'static str,
        selected: u16,
        options: &[(u16, String)],
        cx: &Context<Self>,
    ) -> AnyElement {
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(10.))
            .child(
                div()
                    .id(ElementId::Name(format!("memory-hint-{id}").into()))
                    .w(px(CHOICE_LABEL))
                    .flex_shrink_0()
                    .truncate()
                    .text_size(theme::font(13.))
                    .text_color(self.nav.palette.muted)
                    .tooltip(move |window, cx| widgets::tooltip(label(hint), window, cx))
                    .child(label(title)),
            )
            .child(
                self.segments(
                    format!("memory-choice-{id}"),
                    options
                        .iter()
                        .map(|(value, name)| {
                            (
                                name.clone(),
                                None,
                                FrontendAction::Preference(key.into(), json!(value)),
                                *value == selected,
                            )
                        })
                        .collect(),
                    cx,
                ),
            )
            .into_any_element()
    }

    fn optimizer_percent(&self, value: u8) -> String {
        if value == 0 {
            label("performance.memory.optimizer.off")
        } else {
            format!("{value}%")
        }
    }

    /// A minute count, `0` reading as off. The trigger's name already says
    /// what the minutes are for, so the option is the number alone.
    fn optimizer_minutes(&self, value: u16) -> String {
        if value == 0 {
            label("performance.memory.optimizer.off")
        } else {
            tr!("performance.span.minutes", count = value)
        }
    }

    /// What the triggers see: the latest snapshot's memory and processor
    /// readings, the last input, and when the last pass ran.
    fn optimizer_reading(&self) -> Option<Reading> {
        let snapshot = self.snapshot.as_deref()?;
        let sys = &snapshot.system;
        Some(Reading {
            used_percent: native::memory_percent(sys.mem_total, sys.mem_available),
            cpu_percent: sys.cpu,
            cpu_quiet_for: self
                .memory_opt
                .cpu_quiet_since
                .map_or(Duration::ZERO, |at| at.elapsed()),
            since_last: self
                .memory_opt
                .last_at
                .map_or(Duration::MAX, |at| at.elapsed()),
            running: self.memory_opt.running,
        })
    }

    /// Runs a pass on a thread of its own. `trigger` is the reason, or `None`
    /// for the button; the line says so when the pass answers.
    pub(in crate::frontend) fn run_memory_pass(
        &mut self,
        reason: Option<Trigger>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.memory_opt.running {
            return;
        }
        let settings = self.memory_opt.settings;
        let options = OptimizeOptions {
            trim_working_sets: settings.trim_working_sets,
            purge_standby: settings.purge_standby,
            deep_standby: settings.deep_standby,
            trim_file_cache: settings.trim_file_cache,
            skip_active: settings.skip_active,
            min_working_set: settings.min_working_set(),
        };
        self.memory_opt.running = true;
        self.memory_opt.trigger = reason;
        cx.notify();
        // A test instance must not hand the machine's programs their pages
        // back: the pass is answered as if it had, so the card's states can be
        // captured.
        if self.options.fixture.is_some() {
            let (total, available) = native::physical_memory().unwrap_or((0, 0));
            let outcome = OptimizeOutcome {
                available_before: available,
                available_after: available + (512 << 20).min(total / 8),
                working_set_freed: (512 << 20).min(total / 8),
                processes_trimmed: 24,
                processes_skipped: 3,
                processes_skipped_active: 6,
                standby_purged: settings.purge_standby,
                standby_deep: settings.deep_standby,
                file_cache_trimmed: settings.trim_file_cache,
                elapsed: Duration::from_millis(180),
            };
            self.finish_memory_pass(outcome, cx);
            return;
        }
        let pids: Vec<u32> = self
            .snapshot
            .as_deref()
            .map(|snapshot| snapshot.processes.iter().map(|row| row.pid).collect())
            .unwrap_or_default();
        let (sender, receiver) = smol::channel::bounded(1);
        // A thread per pass rather than a pool: a pass takes seconds and
        // running two at once would only trim the same pages twice.
        let spawned = std::thread::Builder::new()
            .name("memory-optimize".into())
            .spawn(move || {
                let outcome = native::optimize(options, &pids);
                let _ = sender.send_blocking(outcome);
            });
        if let Err(error) = spawned {
            self.memory_opt.running = false;
            argus_core::diagnostics::warn("memory optimizer thread", error);
            cx.notify();
            return;
        }
        cx.spawn_in(window, async move |this, cx| {
            let Ok(outcome) = receiver.recv().await else {
                return;
            };
            let _ = this.update_in(cx, |this, _, cx| this.finish_memory_pass(outcome, cx));
        })
        .detach();
    }

    /// Hands the pages of the process the user picked back, and says what came
    /// back. Unlike a pass it does not skip a program on screen: the user asked
    /// for that one. The pages return as the program runs, so it may be slower
    /// for a moment.
    pub(in crate::frontend) fn release_process_memory(
        &mut self,
        pid: u32,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let named = name.to_owned();
        if self.options.fixture.is_some() {
            self.notify_toast_for(
                ToastKind::Success,
                tr!(
                    "processes.releaseMemory.done",
                    name = named,
                    value = theme::memory(96. * 1024. * 1024.)
                ),
                2200,
            );
            cx.notify();
            return;
        }
        let (sender, receiver) = smol::channel::bounded(1);
        let spawned = std::thread::Builder::new()
            .name("memory-trim-one".into())
            .spawn(move || {
                let _ = sender.send_blocking(native::trim_process(pid));
            });
        if let Err(error) = spawned {
            argus_core::diagnostics::warn("memory trim thread", error);
            self.notify_toast_for(
                ToastKind::Error,
                tr!("processes.releaseMemory.failed", name = named),
                2400,
            );
            cx.notify();
            return;
        }
        cx.spawn_in(window, async move |this, cx| {
            let Ok(result) = receiver.recv().await else {
                return;
            };
            let _ = this.update_in(cx, |this, _, cx| {
                match result {
                    Ok(bytes) => this.notify_toast_for(
                        ToastKind::Success,
                        tr!(
                            "processes.releaseMemory.done",
                            name = named,
                            value = theme::memory(bytes as f64)
                        ),
                        2200,
                    ),
                    Err(TrimError::Kernel) => this.notify_toast_for(
                        ToastKind::Error,
                        tr!("processes.releaseMemory.kernel", name = named),
                        2400,
                    ),
                    Err(_) => this.notify_toast_for(
                        ToastKind::Error,
                        tr!("processes.releaseMemory.failed", name = named),
                        2400,
                    ),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn finish_memory_pass(&mut self, outcome: OptimizeOutcome, cx: &mut Context<Self>) {
        self.memory_opt.running = false;
        self.memory_opt.last = Some(outcome);
        self.memory_opt.last_at = Some(Instant::now());
        cx.notify();
    }

    /// Starts the clock that lets the triggers run passes, once. The timer
    /// lives on the window's background executor and stops when the window is
    /// gone (`update_in` fails).
    pub(in crate::frontend) fn ensure_memory_optimizer_tick(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.memory_opt.tick.is_some() {
            return;
        }
        self.memory_opt.tick = Some(cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(TICK).await;
                let alive = this.update_in(cx, |this, window, cx| {
                    this.memory_optimizer_check(window, cx);
                });
                if alive.is_err() {
                    return;
                }
            }
        }));
    }

    /// Asks the policy whether a pass may run now, and runs one if it may.
    fn memory_optimizer_check(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // The idle trigger counts how long the processor has stayed quiet, so
        // every tick keeps that clock, whether or not a pass may run.
        if let Some(cpu) = self.snapshot.as_deref().map(|snapshot| snapshot.system.cpu) {
            let ceiling = f32::from(self.memory_opt.settings.idle_cpu_percent);
            if cpu <= ceiling {
                self.memory_opt
                    .cpu_quiet_since
                    .get_or_insert_with(Instant::now);
            } else {
                self.memory_opt.cpu_quiet_since = None;
            }
        }
        if !self.memory_opt.settings.auto_enabled {
            return;
        }
        let Some(reading) = self.optimizer_reading() else {
            return;
        };
        if let Some(reason) = trigger(&self.memory_opt.settings, &reading) {
            self.run_memory_pass(Some(reason), window, cx);
        }
    }
}
