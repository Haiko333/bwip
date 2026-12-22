//! Dessin de l'écran Console : mêmes panneaux que la page web.

use bwip_core::{Direction, Grade, Level, Phase};
use ratatui::Frame;
use ratatui::layout::{Alignment, Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Clear, Paragraph, Wrap};

use super::app::{App, View, scramble};
use super::braille;
use super::theme::{Theme, theme};
use crate::format::{HIDDEN, date, fr, hops, ms, rate};

const MIN_W: u16 = 80;
const MIN_H: u16 = 24;

pub fn draw(f: &mut Frame, app: &App) {
    let t = theme(app.palette);
    let area = f.area();
    f.render_widget(Block::default().style(base(&t)), area);
    if area.width < MIN_W || area.height < MIN_H {
        let msg = format!("Agrandis le terminal : {MIN_W} × {MIN_H} minimum (actuellement {} × {}).", area.width, area.height);
        f.render_widget(Paragraph::new(msg).style(base(&t)).wrap(Wrap { trim: true }), area);
        return;
    }
    // La place libre va aux graphes ; chemin et historique s'ajoutent à partir de 36 lignes.
    let extra = if area.height >= 36 { 10 } else { 0 };
    let say_h = say_height(app, area.width);
    let [head_a, rates_a, lat_a, say_a, extra_a, keys_a] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Fill(3),
        Constraint::Fill(2),
        Constraint::Length(say_h),
        Constraint::Length(extra),
        Constraint::Length(1),
    ])
    .areas(area);

    head(f, app, &t, head_a);
    let [down_a, up_a] = Layout::horizontal([Constraint::Percentage(50), Constraint::Percentage(50)]).areas(rates_a);
    rate_box(f, app, &t, down_a, Direction::Down);
    rate_box(f, app, &t, up_a, Direction::Up);
    let [lat_box, diag_box] = Layout::horizontal([Constraint::Percentage(64), Constraint::Percentage(36)]).areas(lat_a);
    latency(f, app, &t, lat_box);
    diagnostic(f, app, &t, diag_box);
    say(f, app, &t, say_a);
    if extra > 0 {
        let [route_a, hist_a] = Layout::horizontal([Constraint::Percentage(50), Constraint::Percentage(50)]).areas(extra_a);
        route(f, app, &t, route_a);
        history_chart(f, app, &t, hist_a);
    }
    keys(f, app, &t, keys_a);

    match app.view {
        View::Main => {}
        View::History => history_overlay(f, app, &t, area),
        View::Trace => trace_overlay(f, app, &t, area),
    }
}

fn base(t: &Theme) -> Style {
    Style::default().fg(t.ink).bg(t.bg)
}

fn muted(t: &Theme) -> Style {
    Style::default().fg(t.muted)
}

fn panel<'a>(t: &Theme, title: Vec<Span<'a>>, tag: impl Into<String>) -> Block<'a> {
    let mut spans = vec![Span::raw(" ")];
    spans.extend(title);
    spans.push(Span::raw(" "));
    let tag = tag.into();
    let block = Block::bordered()
        .border_style(Style::default().fg(t.line))
        .title(Line::from(spans).style(Style::default().fg(t.ink).add_modifier(Modifier::BOLD)))
        .style(base(t));
    // Sans étiquette, pas de titre de droite : il laisserait un trou dans la bordure.
    if tag.is_empty() { block } else { block.title(Line::from(format!(" {tag} ")).right_aligned().style(muted(t))) }
}

/// Valeur affichée, décryptée à la fin du test.
fn shown(app: &App, text: String, seed: u64) -> String {
    match app.decoding() {
        Some(p) => scramble(&text, p, seed.wrapping_add((p * 40.0) as u64)),
        None => text,
    }
}

fn head(f: &mut Frame, app: &App, t: &Theme, a: Rect) {
    let c = app.connection.as_ref();
    let server = c.and_then(|c| c.colo.clone()).map(|colo| format!("Cloudflare {colo}")).unwrap_or_else(|| "Cloudflare".into());
    let isp = if app.privacy {
        HIDDEN.to_string()
    } else {
        c.and_then(|c| {
            c.isp.clone().map(|isp| match c.asn {
                Some(asn) => format!("{isp} AS{asn}"),
                None => isp,
            })
        })
        .unwrap_or_else(|| "—".into())
    };
    let state = if let Some(e) = &app.error {
        Span::styled(format!("échec : {e}"), Style::default().fg(t.bad))
    } else if let Some(p) = app.phase {
        Span::styled(format!("{}…", p.label()), Style::default().fg(t.ink))
    } else if let Some(r) = &app.report {
        Span::styled(format!("terminé en {} s · {}", fr(r.seconds, 1), crate::format::clock(r.started_at)), muted(t))
    } else {
        Span::styled("prêt", muted(t))
    };
    let line = Line::from(vec![
        Span::styled("▍", Style::default().fg(t.down)),
        Span::styled("bwip ", Style::default().add_modifier(Modifier::BOLD)),
        Span::styled(format!(" {server} · {isp} · "), muted(t)),
        state,
    ]);
    f.render_widget(Paragraph::new(line).style(base(t)), a);
}

fn rate_box(f: &mut Frame, app: &App, t: &Theme, a: Rect, dir: Direction) {
    let (arrow, label, color, samples, phase) = match dir {
        Direction::Down => ("↓", "téléchargement", t.down, &app.down, Phase::Download),
        Direction::Up => ("↑", "envoi", t.up, &app.up, Phase::Upload),
    };
    let block = panel(t, vec![Span::styled(arrow, Style::default().fg(color)), Span::raw(format!(" {label}"))], "Mbit/s");
    let inner = block.inner(a);
    f.render_widget(block, a);
    if inner.height < 2 {
        return;
    }
    let [top, graph] = Layout::vertical([Constraint::Length(1), Constraint::Min(1)]).areas(inner);

    if let Some(reason) = app.skipped(phase) {
        f.render_widget(Paragraph::new(format!("non mesuré : {reason}")).style(muted(t)).wrap(Wrap { trim: true }), inner);
        return;
    }
    let value = app.rate(dir).map(rate).unwrap_or_else(|| "—".into());
    let value = shown(app, value, dir as u64 * 97);
    f.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled(value, Style::default().fg(color).add_modifier(Modifier::BOLD)),
            Span::styled(" Mbit/s", muted(t)),
        ])),
        top,
    );
    if let Some((peak, streams)) = app.peak(dir) {
        f.render_widget(Paragraph::new(format!("pic {} · {streams} flux", rate(peak))).style(muted(t)).alignment(Alignment::Right), top);
    }
    let max = braille::scale(samples.iter().copied(), 10.0);
    // Fini : le tracé occupe toute la largeur, même si le plafond d'octets a coupé tôt.
    let total = if app.report.is_some() { samples.len() } else { app.expected };
    let rows = braille::area(samples, graph.width as usize, graph.height as usize, max, total);
    f.render_widget(Paragraph::new(rows.into_iter().map(Line::from).collect::<Vec<_>>()).style(Style::default().fg(color)), graph);
}

fn latency(f: &mut Frame, app: &App, t: &Theme, a: Rect) {
    let block = panel(t, vec![Span::raw("latence pendant tout le test")], "ms");
    let inner = block.inner(a);
    f.render_widget(block, a);
    if inner.height < 2 {
        return;
    }
    let [top, graph] = Layout::vertical([Constraint::Length(1), Constraint::Min(1)]).areas(inner);
    let bloated = matches!(app.grade(), Some(Grade::C | Grade::D | Grade::F));
    let val = |v: Option<f64>, seed: u64| shown(app, v.map(ms).unwrap_or_else(|| "—".into()), seed);
    let mut spans = vec![
        Span::styled("repos ", muted(t)),
        Span::styled(val(app.idle_ms(), 3), Style::default().add_modifier(Modifier::BOLD)),
        Span::styled(" ms   sous charge ", muted(t)),
        Span::styled(val(app.loaded_ms(), 5), Style::default().fg(if bloated { t.bad } else { t.ink }).add_modifier(Modifier::BOLD)),
        Span::styled(" ms", muted(t)),
    ];
    if let Some(j) = app.jitter_ms() {
        spans.push(Span::styled("   gigue ", muted(t)));
        spans.push(Span::styled(shown(app, fr(j, 1), 11), Style::default().add_modifier(Modifier::BOLD)));
        spans.push(Span::styled(" ms", muted(t)));
    }
    f.render_widget(Paragraph::new(Line::from(spans)), top);
    let values: Vec<f64> = app.latency.iter().map(|(_, ms, _)| *ms).collect();
    let max = braille::scale(values.iter().copied(), 40.0);
    let total = if app.report.is_some() { values.len() } else { 20 + app.expected };
    let rows = braille::line(&values, graph.width as usize, graph.height as usize, max, total);
    f.render_widget(Paragraph::new(rows.into_iter().map(Line::from).collect::<Vec<_>>()).style(Style::default().fg(t.lat)), graph);
}

fn pending(app: &App, phase: Phase) -> String {
    if let Some(r) = app.skipped(phase) {
        let short: String = r.chars().take(24).collect();
        return format!("n/d ({short}…)");
    }
    if app.phase == Some(phase) { "en cours…".into() } else { "—".into() }
}

fn diagnostic(f: &mut Frame, app: &App, t: &Theme, a: Rect) {
    let block = panel(t, vec![Span::raw("diagnostic")], "");
    let inner = block.inner(a);
    f.render_widget(block, a);
    let key = |k: &'static str| Span::styled(format!("{k:<12}"), muted(t));
    let grade = match (app.grade(), app.report.as_ref().and_then(|r| r.latency.increase)) {
        (Some(g), Some(inc)) => {
            let color = match g {
                Grade::APlus | Grade::A => t.ok,
                Grade::B => t.lat,
                _ => t.bad,
            };
            let badge_fg = if t.bg == Color::Reset { Color::Black } else { t.bg };
            vec![
                Span::styled(format!(" {} ", g.as_str()), Style::default().fg(badge_fg).bg(color).add_modifier(Modifier::BOLD)),
                Span::styled(format!(" +{} ms", ms(inc)), Style::default().fg(color)),
            ]
        }
        _ => match app.report.as_ref().and_then(|r| r.latency.note.clone()) {
            Some(note) => vec![Span::styled(note, muted(t))],
            None => vec![Span::raw(if app.running { "en cours…" } else { "—" })],
        },
    };
    let loss = app.loss.as_ref().map(|l| format!("{} % sur {}", fr(l.percent, 1), l.sent)).unwrap_or_else(|| pending(app, Phase::Loss));
    let dns = app.dns.as_ref().map(|d| format!("{} ms", ms(d.cold_ms))).unwrap_or_else(|| pending(app, Phase::Dns));
    let mtu = app.mtu.as_ref().map(|m| format!("{} octets", m.bytes)).unwrap_or_else(|| pending(app, Phase::Mtu));
    let hops = if app.hops.is_empty() { pending(app, Phase::Trace) } else { hops(app.hops.len()) };
    let mut lines = vec![Line::from([vec![key("bufferbloat")], grade].concat())];
    for (k, v) in [("perte", loss), ("dns", dns), ("mtu", mtu), ("chemin", hops)] {
        lines.push(Line::from(vec![key(k), Span::raw(v)]));
    }
    f.render_widget(Paragraph::new(lines), inner);
}

/// Hauteur du panneau « lecture » : titre + texte replié + cadre, entre 4 et 8 lignes.
fn say_height(app: &App, width: u16) -> u16 {
    let detail = app.report.as_ref().map(|r| r.verdict.detail.chars().count()).unwrap_or(80);
    let inner = usize::from(width.saturating_sub(2)).max(1);
    // +10 % : le repli se fait aux mots, pas au caractère près.
    let lines = (detail * 11 / 10).div_ceil(inner);
    (lines as u16 + 3).clamp(4, 8)
}

fn say(f: &mut Frame, app: &App, t: &Theme, a: Rect) {
    let block = panel(t, vec![Span::raw("lecture")], "");
    let inner = block.inner(a);
    f.render_widget(block, a);
    let lines = if let Some(e) = &app.error {
        vec![
            Line::styled("Le test n'a pas pu aller au bout", Style::default().fg(t.bad).add_modifier(Modifier::BOLD)),
            Line::raw(e.clone()),
            Line::styled("R pour relancer.", muted(t)),
        ]
    } else if let Some(r) = &app.report {
        let color = match r.verdict.level {
            Level::Good => t.ok,
            Level::Warn => t.lat,
            Level::Bad => t.bad,
        };
        vec![
            Line::styled(r.verdict.title.clone(), Style::default().fg(color).add_modifier(Modifier::BOLD)),
            Line::raw(r.verdict.detail.clone()),
        ]
    } else {
        vec![
            Line::styled("Mesure en cours", Style::default().add_modifier(Modifier::BOLD)),
            Line::styled("La lecture du test s'affiche à la fin : débit, réactivité sous charge, pertes.", muted(t)),
        ]
    };
    f.render_widget(Paragraph::new(lines).wrap(Wrap { trim: true }), inner);
}

fn hop_lines<'a>(app: &App, t: &Theme, width: usize) -> Vec<Line<'a>> {
    let server = app.connection.as_ref().and_then(|c| c.server_ip.clone());
    app.hops
        .iter()
        .map(|h| {
            let addr = match (&h.addr, h.reached, app.privacy) {
                (_, true, _) => server.clone().map(|s| format!("{s} (serveur)")).unwrap_or_else(|| "serveur".into()),
                (Some(_), _, true) if h.ttl == 1 => format!("{HIDDEN} (box)"),
                (Some(_), _, true) => HIDDEN.into(),
                (Some(a), _, _) if h.ttl == 1 => format!("{a} (box)"),
                (Some(a), _, _) => a.clone(),
                (None, _, _) => "* pas de réponse".into(),
            };
            let rtt = h.rtt_ms.map(|v| format!("{} ms", fr(v, 1))).unwrap_or_default();
            let bar_len = h.rtt_ms.map(|v| (v * 0.6).round().clamp(1.0, 12.0) as usize).unwrap_or(0);
            let name_w = width.saturating_sub(4 + 10 + 13);
            Line::from(vec![
                Span::styled(format!("{:>2}  ", h.ttl), muted(t)),
                Span::raw(format!("{:<name_w$}", addr.chars().take(name_w).collect::<String>())),
                Span::raw(format!("{rtt:>10} ")),
                Span::styled("▮".repeat(bar_len), Style::default().fg(t.lat)),
            ])
        })
        .collect()
}

fn route(f: &mut Frame, app: &App, t: &Theme, a: Rect) {
    let block = panel(t, vec![Span::raw("chemin")], hops(app.hops.len()));
    let inner = block.inner(a);
    f.render_widget(block, a);
    f.render_widget(Paragraph::new(hop_lines(app, t, inner.width as usize)), inner);
}

fn history_chart(f: &mut Frame, app: &App, t: &Theme, a: Rect) {
    let title = match app.history.len() {
        0 => "historique".to_string(),
        1 => "dernier test".to_string(),
        n => format!("{n} derniers tests"),
    };
    let block = panel(t, vec![Span::raw(title)], "↓ Mbit/s");
    let inner = block.inner(a);
    f.render_widget(block, a);
    if app.history.is_empty() || inner.height < 2 {
        f.render_widget(Paragraph::new("Pas encore d'historique.").style(muted(t)), inner);
        return;
    }
    let [graph, legend] = Layout::vertical([Constraint::Min(1), Constraint::Length(1)]).areas(inner);
    let values: Vec<f64> = app.history.iter().map(|e| e.down.unwrap_or(0.0)).collect();
    let max = braille::scale(values.iter().copied(), 10.0);
    let rows = braille::area(&values, graph.width as usize, graph.height as usize, max, values.len());
    f.render_widget(Paragraph::new(rows.into_iter().map(Line::from).collect::<Vec<_>>()).style(Style::default().fg(t.down)), graph);
    let first = app.history.first().map(|e| date(e.started_at)).unwrap_or_default();
    let last = app.history.last().map(|e| date(e.started_at)).unwrap_or_default();
    f.render_widget(Paragraph::new(first).style(muted(t)), legend);
    f.render_widget(Paragraph::new(last).style(muted(t)).alignment(Alignment::Right), legend);
}

fn keys(f: &mut Frame, app: &App, t: &Theme, a: Rect) {
    let k = |key: &'static str, label: String| {
        vec![Span::styled(format!(" {key}"), Style::default().fg(t.down).add_modifier(Modifier::BOLD)), Span::raw(format!(" {label} "))]
    };
    let mut spans = Vec::new();
    spans.extend(k("R", "relancer".into()));
    spans.extend(k("C", format!("palette : {}", app.palette.name())));
    spans.extend(k("P", format!("privé : {}", if app.privacy { "oui" } else { "non" })));
    spans.extend(k("H", "historique".into()));
    spans.extend(k("T", "chemin".into()));
    spans.extend(k("Q", "quitter".into()));
    if let Some(n) = &app.notice {
        spans.push(Span::styled(format!("  {n}"), muted(t)));
    }
    f.render_widget(Paragraph::new(Line::from(spans)).style(base(t)), a);
}

fn centered(area: Rect, w: u16, h: u16) -> Rect {
    let w = w.min(area.width.saturating_sub(4));
    let h = h.min(area.height.saturating_sub(2));
    Rect { x: area.x + (area.width - w) / 2, y: area.y + (area.height - h) / 2, width: w, height: h }
}

fn history_overlay(f: &mut Frame, app: &App, t: &Theme, area: Rect) {
    let a = centered(area, 76, 20);
    f.render_widget(Clear, a);
    let block = panel(t, vec![Span::raw("historique")], "↑↓ choisir · D supprimer · Échap fermer");
    let inner = block.inner(a);
    f.render_widget(block, a);
    if app.history.is_empty() {
        f.render_widget(Paragraph::new("Aucun test enregistré pour l'instant.").style(muted(t)), inner);
        return;
    }
    let opt = |v: Option<f64>, fmt: fn(f64) -> String| v.map(fmt).unwrap_or_else(|| "—".into());
    let mut lines = vec![Line::styled(
        format!("{:<12} {:>9} {:>9} {:>7} {:>7} {:>5} {:>7}", "date", "↓ Mbit/s", "↑ Mbit/s", "repos", "charge", "note", "perte"),
        muted(t),
    )];
    let visible = inner.height.saturating_sub(1) as usize;
    let start = app.selected.saturating_sub(visible.saturating_sub(1));
    for (i, e) in app.history.iter().enumerate().rev().skip(start).take(visible) {
        let row = format!(
            "{:<12} {:>9} {:>9} {:>7} {:>7} {:>5} {:>7}",
            date(e.started_at),
            opt(e.down, rate),
            opt(e.up, rate),
            opt(e.idle_ms, |v| format!("{} ms", ms(v))),
            opt(e.loaded_ms, |v| format!("{} ms", ms(v))),
            e.grade.clone().unwrap_or_else(|| "—".into()),
            opt(e.loss, |v| format!("{} %", fr(v, 1))),
        );
        let selected = app.history.len() - 1 - i == app.selected;
        let style = if selected { Style::default().fg(t.bg).bg(t.ink) } else { Style::default() };
        let style = if selected && t.bg == Color::Reset { Style::default().add_modifier(Modifier::REVERSED) } else { style };
        lines.push(Line::styled(row, style));
    }
    f.render_widget(Paragraph::new(lines), inner);
}

fn trace_overlay(f: &mut Frame, app: &App, t: &Theme, area: Rect) {
    let h = (app.hops.len() as u16 + 4).max(6);
    let a = centered(area, 72, h);
    f.render_widget(Clear, a);
    let block = panel(t, vec![Span::raw("chemin jusqu'au serveur")], "Échap fermer");
    let inner = block.inner(a);
    f.render_widget(block, a);
    if app.hops.is_empty() {
        let msg = app
            .skipped(Phase::Trace)
            .map(|r| format!("Chemin non mesuré : {r}"))
            .unwrap_or_else(|| "Le chemin est mesuré en fin de test.".into());
        f.render_widget(Paragraph::new(msg).style(muted(t)).wrap(Wrap { trim: true }), inner);
        return;
    }
    f.render_widget(Paragraph::new(hop_lines(app, t, inner.width as usize)), inner);
}
