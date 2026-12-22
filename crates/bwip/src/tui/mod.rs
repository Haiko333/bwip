//! Interface terminal (ratatui).

mod app;
mod braille;
mod theme;
mod ui;

use std::time::Duration;

use bwip_core::{Event, Options};
use crossterm::event::{Event as TermEvent, EventStream, KeyCode, KeyEventKind, KeyModifiers};
use futures_util::StreamExt;
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
use tokio::task::JoinHandle;

use crate::store::{Config, History};
use app::{App, View};

const FRAME: Duration = Duration::from_millis(50);
const HISTORY_LEN: usize = 30;

type Test = (UnboundedReceiver<Event>, JoinHandle<Result<bwip_core::Report, String>>);

fn start(opts: &Options) -> Test {
    let (tx, rx) = unbounded_channel();
    (rx, tokio::spawn(bwip_core::run(opts.clone(), tx)))
}

pub struct Settings {
    pub options: Options,
    pub config: Config,
    pub animate: bool,
    pub save: bool,
}

pub async fn run(s: Settings) -> std::io::Result<()> {
    let history = if s.save { History::open_default().ok() } else { None };
    let expected = (s.options.seconds * 10.0).round() as usize;
    let mut app = App::new(&s.config, s.animate, expected);
    let refresh = |app: &mut App, history: &Option<History>| {
        if let Some(h) = history {
            app.history = h.recent(HISTORY_LEN).unwrap_or_default();
        }
    };
    refresh(&mut app, &history);

    let mut terminal = ratatui::init();
    let mut keys = EventStream::new();
    let mut tick = tokio::time::interval(FRAME);
    app.running = true;
    let (mut rx, mut task) = start(&s.options);

    let result = loop {
        if let Err(e) = terminal.draw(|f| ui::draw(f, &app)) {
            break Err(e);
        }
        tokio::select! {
            _ = tick.tick() => {}
            Some(e) = rx.recv() => {
                let done = matches!(e, Event::Done { .. });
                if let (Event::Done { report }, Some(h)) = (&e, &history)
                    && let Err(err) = h.save(report, app.privacy)
                {
                    app.notice = Some(format!("historique non enregistré : {err}"));
                }
                app.apply(e);
                while let Ok(more) = rx.try_recv() {
                    app.apply(more);
                }
                if done {
                    refresh(&mut app, &history);
                }
            }
            Some(Ok(TermEvent::Key(k))) = keys.next() => {
                if k.kind != KeyEventKind::Press {
                    continue;
                }
                // Majuscules acceptées : la barre de touches les affiche ainsi (et Verr. Maj.).
                let code = match k.code {
                    KeyCode::Char(c) => KeyCode::Char(c.to_ascii_lowercase()),
                    other => other,
                };
                let ctrl_c = k.modifiers.contains(KeyModifiers::CONTROL) && code == KeyCode::Char('c');
                match (code, app.view) {
                    _ if ctrl_c => break Ok(()),
                    (KeyCode::Char('q'), _) => break Ok(()),
                    (KeyCode::Esc, View::Main) => break Ok(()),
                    (KeyCode::Esc, _) => app.view = View::Main,
                    (KeyCode::Char('r'), _) => {
                        task.abort();
                        app.restart();
                        (rx, task) = start(&s.options);
                    }
                    (KeyCode::Char('c'), _) => {
                        app.palette = app.palette.next();
                        let palette = app.palette;
                        save_pref(&mut app, |c| c.palette = palette);
                    }
                    (KeyCode::Char('p'), _) => {
                        app.privacy = !app.privacy;
                        let privacy = app.privacy;
                        save_pref(&mut app, |c| c.privacy = privacy);
                    }
                    (KeyCode::Char('h'), v) => app.view = if v == View::History { View::Main } else { View::History },
                    (KeyCode::Char('t'), v) => app.view = if v == View::Trace { View::Main } else { View::Trace },
                    (KeyCode::Up, View::History) => app.selected = (app.selected + 1).min(app.history.len().saturating_sub(1)),
                    (KeyCode::Down, View::History) => app.selected = app.selected.saturating_sub(1),
                    (KeyCode::Char('d'), View::History) => {
                        // `selected` compte depuis le plus récent.
                        let idx = app.history.len().checked_sub(app.selected + 1);
                        if let (Some(h), Some(e)) = (&history, idx.and_then(|i| app.history.get(i))) {
                            app.notice = Some(match h.delete(e.id) {
                                Ok(_) => "test supprimé".into(),
                                Err(err) => format!("suppression impossible : {err}"),
                            });
                            refresh(&mut app, &history);
                            app.selected = app.selected.min(app.history.len().saturating_sub(1));
                        }
                    }
                    _ => {}
                }
            }
        }
    };
    task.abort();
    ratatui::restore();
    result
}

/// Mémorise seulement la préférence changée au clavier : les options de la ligne de commande
/// (`--palette`, `--privacy`) valent pour cette session et ne sont pas enregistrées.
fn save_pref(app: &mut App, change: impl FnOnce(&mut Config)) {
    let mut cfg = Config::load();
    change(&mut cfg);
    if let Err(e) = cfg.save() {
        app.notice = Some(format!("préférences non enregistrées : {e}"));
    }
}
