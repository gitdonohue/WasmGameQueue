use ratatui::Frame;
use ratatui::layout::{Alignment, Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style, Stylize};
use ratatui::text::{Line, Span, Text};
use ratatui::widgets::{Block, BorderType, Borders, Gauge, Paragraph, Wrap};
use termfarm_client::{format_duration, FarmView, PlotView};

use crate::app::{short_hex, App, Notice, NoticeSeverity, Tab};

fn panel<'a>(title: impl Into<Line<'a>>, border: Color) -> Block<'a> {
    Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(border))
        .title(title)
}

fn signed_percent(p: i32) -> String {
    if p >= 0 { format!("+{p}%") } else { format!("{p}%") }
}

pub fn draw(frame: &mut Frame, app: &App) {
    let [header, notice, main, footer] = Layout::vertical([
        Constraint::Length(5),
        Constraint::Length(3),
        Constraint::Fill(1),
        Constraint::Length(2),
    ])
    .areas(frame.area());

    draw_header(frame, header, app);
    draw_notice(frame, notice, &app.notice);

    match app.active_tab {
        Tab::Farm => draw_farm_tab(frame, main, app),
        Tab::Inventory => draw_inventory_tab(frame, main, app),
        Tab::Market => draw_market_tab(frame, main, app),
        Tab::Queue => draw_queue_tab(frame, main, app),
    }

    draw_footer(frame, footer);
}

fn draw_header(frame: &mut Frame, area: Rect, app: &App) {
    let farm = &app.session.current_farm;
    let now = app.session.display_tick;
    let ready_now = farm.plots.iter().filter(|p| p.is_ready_at(now)).count();
    let growing_now = farm
        .plots
        .iter()
        .filter(|p| !p.is_empty && !p.is_ready_at(now))
        .count();

    let horizon = match app.session.next_event_tick() {
        Some(next) => format_duration(next.saturating_sub(now)),
        None => "Quiescent".to_string(),
    };
    let clock_badge = if app.live_clock_running { "▶ 1x" } else { "⏸" };

    let hud = format!(
        "🪙 {}c  ·  Plots: {} (next {}c)  ·  {} ready, {} growing  ·  ⏱ {} [{}]  ·  Next WASM: {}",
        farm.coins,
        farm.total_plots,
        farm.next_plot_price,
        ready_now,
        growing_now,
        format_duration(now),
        clock_badge,
        horizon
    );

    let labels = [
        (Tab::Farm, "F1 🌱 Farm".to_string()),
        (
            Tab::Inventory,
            format!("F2 🎒 Inventory ({}s/{}c)", farm.total_seeds, farm.total_crops),
        ),
        (Tab::Market, "F3 🏪 Market".to_string()),
        (
            Tab::Queue,
            format!("F4 ⛓ Queue ({})", app.session.recorded_commands().len()),
        ),
    ];
    let mut spans: Vec<Span> = Vec::new();
    for (tab, label) in labels {
        if tab == app.active_tab {
            spans.push(
                Span::raw(format!("[{label}]")).style(
                    Style::default()
                        .fg(Color::Black)
                        .bg(Color::LightGreen)
                        .add_modifier(Modifier::BOLD),
                ),
            );
        } else {
            spans.push(Span::raw(format!(" {label} ")).fg(Color::Gray));
        }
        spans.push(Span::raw("  "));
    }

    let text = Text::from(vec![
        Line::from(hud).style(
            Style::default()
                .fg(Color::LightYellow)
                .add_modifier(Modifier::BOLD),
        ),
        Line::from(""),
        Line::from(spans),
    ]);

    let block = panel(
        "🌾 termfarm — WasmGameQueue TUI (Rust WASM Component + Rust ratatui)"
            .light_green()
            .bold(),
        Color::Green,
    );
    frame.render_widget(Paragraph::new(text).block(block), area);
}

fn severity_colors(severity: NoticeSeverity) -> (Color, Color) {
    match severity {
        NoticeSeverity::Success => (Color::Green, Color::LightGreen),
        NoticeSeverity::Warning => (Color::Yellow, Color::LightYellow),
        NoticeSeverity::Error => (Color::Red, Color::LightRed),
        NoticeSeverity::Info => (Color::Cyan, Color::LightCyan),
    }
}

fn draw_notice(frame: &mut Frame, area: Rect, notice: &Notice) {
    let (border, fg) = severity_colors(notice.severity);
    let block = panel(notice.title.clone().fg(fg), border);
    frame.render_widget(
        Paragraph::new(notice.message.clone()).style(Style::default().fg(fg)).block(block),
        area,
    );
}

fn draw_farm_tab(frame: &mut Frame, area: Rect, app: &App) {
    let farm = &app.session.current_farm;
    let now = app.session.display_tick;

    let seed_summary = if farm.seeds.is_empty() {
        "Seed Pouch: empty - press [1/2/3] or switch to Market [F3] to buy seeds.".to_string()
    } else {
        let stacks: Vec<String> = farm
            .seeds
            .iter()
            .map(|s| {
                if Some(&s.id) == app.selected_seed_id.as_ref() {
                    format!("▶ {} {} ({}x)", s.icon, s.id, s.amount)
                } else {
                    format!("{} {} ({}x)", s.icon, s.id, s.amount)
                }
            })
            .collect();
        format!(
            "Selected Seed ([ / ] to cycle, [P] to plant): {}",
            stacks.join("   ")
        )
    };

    let card_count = farm.plots.len() + 1;
    const COLUMNS: usize = 3;
    let row_count = card_count.div_ceil(COLUMNS);

    let mut constraints = vec![Constraint::Length(3)];
    constraints.extend(std::iter::repeat_n(Constraint::Length(5), row_count));
    constraints.push(Constraint::Fill(1));
    let rows = Layout::vertical(constraints).split(area);

    frame.render_widget(
        Paragraph::new(seed_summary)
            .block(panel("Farm Actions".light_cyan(), Color::Cyan)),
        rows[0],
    );

    for row in 0..row_count {
        let cols = Layout::horizontal(vec![Constraint::Fill(1); COLUMNS]).split(rows[1 + row]);
        for (c, col_area) in cols.iter().enumerate() {
            let idx = row * COLUMNS + c;
            if idx < farm.plots.len() {
                draw_plot_card(frame, *col_area, &farm.plots[idx], now, app.selected_seed_id.as_deref());
            } else if idx == farm.plots.len() {
                draw_expand_card(frame, *col_area, farm);
            }
        }
    }
}

fn draw_plot_card(frame: &mut Frame, area: Rect, plot: &PlotView, now: u64, selected: Option<&str>) {
    let title = format!("Plot #{}", plot.index + 1);

    if plot.is_empty {
        let hint = match selected {
            Some(id) => format!("[P] Plant {id}"),
            None => "Buy seeds [1/2/3]".to_string(),
        };
        let text = Text::from(vec![
            Line::from("Empty Soil").fg(Color::Gray),
            Line::from(hint).fg(Color::DarkGray),
        ]);
        frame.render_widget(
            Paragraph::new(text).block(panel(title.fg(Color::Gray), Color::DarkGray)),
            area,
        );
        return;
    }

    let ready = plot.is_ready_at(now);
    let (border, accent) = if ready {
        (Color::LightGreen, Color::LightGreen)
    } else {
        (Color::Cyan, Color::LightCyan)
    };

    let block = panel(title.fg(accent), border);
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let [name_row, bar_row, status_row] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(1),
    ])
    .areas(inner);

    frame.render_widget(
        Paragraph::new(format!(
            "{} {}",
            plot.icon.as_deref().unwrap_or_default(),
            plot.crop_id.as_deref().unwrap_or("?")
        ))
        .style(Style::default().fg(Color::White).add_modifier(Modifier::BOLD)),
        name_row,
    );

    let progress = if ready { 1.0 } else { plot.progress_at(now) };
    frame.render_widget(
        Gauge::default()
            .gauge_style(Style::default().fg(accent).bg(Color::DarkGray))
            .ratio(progress.clamp(0.0, 1.0))
            .label(format!("{:.0}%", progress * 100.0)),
        bar_row,
    );

    let status = if ready {
        "✔ READY - Press [H] to harvest".to_string()
    } else {
        format!("⏳ {} remaining", format_duration(plot.remaining_at(now)))
    };
    frame.render_widget(Paragraph::new(status).style(Style::default().fg(accent)), status_row);
}

fn draw_expand_card(frame: &mut Frame, area: Rect, farm: &FarmView) {
    let (border, accent) = if farm.can_buy_plot {
        (Color::Yellow, Color::LightYellow)
    } else {
        (Color::DarkGray, Color::Gray)
    };
    let affordability = if farm.can_buy_plot {
        "Affordable now!".to_string()
    } else {
        format!("Need {} more coins", farm.next_plot_price.saturating_sub(farm.coins))
    };
    let text = Text::from(vec![
        Line::from(format!(
            "Price: {} coins ({}x)",
            farm.next_plot_price,
            trim_float(farm.plot_price_growth)
        ))
        .style(Style::default().fg(accent).add_modifier(Modifier::BOLD)),
        Line::from(affordability).fg(Color::Gray),
        Line::from("Press [N] to expand farm").fg(accent),
    ]);
    frame.render_widget(
        Paragraph::new(text).block(panel(
            format!("+ Buy Plot #{}", farm.total_plots + 1).fg(accent),
            border,
        )),
        area,
    );
}

fn trim_float(v: f64) -> String {
    let s = format!("{v:.2}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

fn draw_inventory_tab(frame: &mut Frame, area: Rect, app: &App) {
    let farm = &app.session.current_farm;

    let seeds_body = if farm.seeds.is_empty() {
        "No seeds in pouch.\nSwitch to Market [F3] or press [1/2/3] to buy seeds.".to_string()
    } else {
        farm.seeds
            .iter()
            .map(|s| {
                let marker = if Some(&s.id) == app.selected_seed_id.as_ref() { "▶ " } else { "  " };
                format!("{marker}{} {:>3}x  {:<14}  ([P] to plant)", s.icon, s.amount, s.id)
            })
            .collect::<Vec<_>>()
            .join("\n")
    };

    let crops_body = if farm.crops.is_empty() {
        "No harvested crops in barn.\nHarvest mature crops with [H].".to_string()
    } else {
        let lines = farm
            .crops
            .iter()
            .map(|c| {
                format!(
                    "  {} {:>3}x  {:<14}  {}c ea  =  {}c",
                    c.icon, c.amount, c.id, c.unit_sell_price, c.total_sell_value
                )
            })
            .collect::<Vec<_>>()
            .join("\n");
        format!(
            "{lines}\n\n  Total Barn Value: {} coins  (Press [S] to sell all)",
            farm.total_barn_value
        )
    };

    let [left, right] =
        Layout::horizontal([Constraint::Fill(1), Constraint::Fill(1)]).areas(area);

    frame.render_widget(
        Paragraph::new(seeds_body).block(
            panel(format!("🌰 Seed Pouch ({} total)", farm.total_seeds).light_cyan(), Color::Cyan)
                .padding(ratatui::widgets::Padding::uniform(1)),
        ),
        left,
    );
    frame.render_widget(
        Paragraph::new(crops_body).block(
            panel(
                format!(
                    "🧺 Harvested Crops Barn ({} total · {}c)",
                    farm.total_crops, farm.total_barn_value
                )
                .light_yellow(),
                Color::Yellow,
            )
            .padding(ratatui::widgets::Padding::uniform(1)),
        ),
        right,
    );
}

fn draw_market_tab(frame: &mut Frame, area: Rect, app: &App) {
    let farm = &app.session.current_farm;
    let now = app.session.display_tick;

    let summary = format!(
        "Rotates in: {} (every {} via step-next-event)  |  Trend: {}  |  Catalog: {} crops  |  [R] Manual Rotate ({}c)",
        format_duration(farm.market_rotation_remaining_at(now)),
        format_duration(farm.market_rotation_ticks),
        signed_percent(farm.market_trend_percent),
        farm.crop_catalog_size,
        farm.manual_rotate_cost
    );

    let [summary_area, cards_area, _rest] = Layout::vertical([
        Constraint::Length(3),
        Constraint::Length(11),
        Constraint::Fill(1),
    ])
    .areas(area);

    frame.render_widget(
        Paragraph::new(summary).block(panel("🏪 Rotating Seed Market".light_magenta(), Color::Magenta)),
        summary_area,
    );

    if farm.market_listings.is_empty() {
        return;
    }
    let cols = Layout::horizontal(vec![Constraint::Fill(1); farm.market_listings.len().max(1)])
        .split(cards_area);
    for (i, item) in farm.market_listings.iter().enumerate() {
        let buy_line = if item.is_modified {
            format!("Buy:  {}c (base {}c)", item.buy_price, item.base_buy_price)
        } else {
            format!("Buy:  {}c", item.buy_price)
        };
        let profit = if item.profit_per_seed >= 0 {
            format!("+{}c", item.profit_per_seed)
        } else {
            format!("{}c", item.profit_per_seed)
        };
        let can_buy_1 = farm.coins >= item.buy_price;
        let can_buy_5 = farm.coins >= item.buy_price.saturating_mul(5);
        let body = format!(
            "{buy_line}\nSell: {}c ({profit}/seed)\nGrow: {}\nMod:  {}\n\n[{}] Buy 1 ({}c){}\n[Shift+{}] Buy 5 ({}c){}",
            item.sell_price,
            format_duration(item.grow_time),
            signed_percent(item.trend_percent),
            i + 1,
            item.buy_price,
            if can_buy_1 { "" } else { " - low coins" },
            i + 1,
            item.buy_price.saturating_mul(5),
            if can_buy_5 { "" } else { " - low coins" },
        );
        let border = if can_buy_1 { Color::LightCyan } else { Color::DarkGray };
        frame.render_widget(
            Paragraph::new(body).block(
                panel(format!("({}) {} {}", i + 1, item.icon, item.id).white().bold(), border)
                    .padding(ratatui::widgets::Padding::uniform(1)),
            ),
            cols[i],
        );
    }
}

fn draw_queue_tab(frame: &mut Frame, area: Rect, app: &App) {
    let overlays = app.overlays();
    let overlays_summary = if overlays.is_empty() {
        "None".to_string()
    } else {
        overlays
            .iter()
            .map(|o| {
                format!(
                    "{} {} [{}]",
                    o.icon,
                    o.title,
                    if o.is_active { "ACTIVE" } else { "available - press O" }
                )
            })
            .collect::<Vec<_>>()
            .join(", ")
    };

    let snapshot = match app.session.last_snapshot_digest {
        Some(d) => short_hex(d, 16),
        None => "(none yet - press [C])".to_string(),
    };

    let validation = match &app.last_validation {
        Some(r) => format!(
            "Last Server Replay: {} - {}",
            if r.is_valid { "✔ PASS" } else { "✘ FAIL" },
            r.summary
        ),
        None => "Last Server Replay: not run yet - press [V] to run clean-room server replay validation"
            .to_string(),
    };

    let component = app
        .session
        .component_info()
        .map(|c| format!("{} v{}", c.game_id, c.logic_version))
        .unwrap_or_else(|| "(unbound)".to_string());

    let telemetry = format!(
        "Queue Length: {} commands   |   Elapsed Ticks: {}   |   Autonomous Event Jumps: {}   |   Component: {}\n\
         Logic SHA-256: {}   |   Transcript SHA-256: {}   |   Snapshot: {}\n\
         Live-Ops Overlays: {}\n\
         {}",
        app.session.recorded_commands().len(),
        app.session.display_tick,
        app.session.total_autonomous_event_steps,
        component,
        short_hex(app.session.logic_digest(), 16),
        short_hex(app.session.rolling_transcript_digest(), 16),
        snapshot,
        overlays_summary,
        validation,
    );

    let recent = app.recent_activity();
    let log = if recent.is_empty() {
        "(no queue envelopes recorded yet)".to_string()
    } else {
        recent
            .iter()
            .map(|e| {
                let step_badge = if e.stepped_events > 0 {
                    format!(" [+{} step]", e.stepped_events)
                } else {
                    String::new()
                };
                let next = match e.next_event_tick {
                    Some(n) => format!("next@{n}"),
                    None => "quiescent".to_string(),
                };
                format!(
                    "#{:03} @t={:>6}s {:<32}  {:?}{} ({}; {})",
                    e.sequence, e.tick, e.command_summary, e.status, step_badge, e.detail, next
                )
            })
            .collect::<Vec<_>>()
            .join("\n")
    };

    let [telemetry_area, log_area] =
        Layout::vertical([Constraint::Length(6), Constraint::Fill(1)]).areas(area);

    frame.render_widget(
        Paragraph::new(telemetry).wrap(Wrap { trim: true }).block(panel(
            "⛓ WasmGameQueue Telemetry ([V] Verify · [O] Overlay · [C] Snap · [X] New)".light_cyan(),
            Color::Blue,
        )),
        telemetry_area,
    );
    frame.render_widget(
        Paragraph::new(log).style(Style::default().fg(Color::Gray)).block(panel(
            format!(
                "Recent WGQI / WGQO Queue Envelopes (latest {} of {})",
                recent.len(),
                app.session.recorded_commands().len()
            )
            .gray(),
            Color::DarkGray,
        )),
        log_area,
    );
}

fn draw_footer(frame: &mut Frame, area: Rect) {
    let text = Text::from(vec![
        Line::from("[F1-F4/Tab] Tabs  [1/2/3] Buy (+Shift:x5)  [P] Plant  [H] Harvest  [S] Sell  [N] Plot  [R] Rotate"),
        Line::from("[Space] Pause  [M] +1m  [W] +5m  [T] +Rot  [V] Verify  [O] Overlay  [C] Snap  [X] New  [Q] Quit"),
    ]);
    frame.render_widget(
        Paragraph::new(text)
            .style(Style::default().fg(Color::DarkGray))
            .alignment(Alignment::Left),
        area,
    );
}
