//! Préférences (`~/.bwip/config.json`) et historique des tests (`~/.bwip/history.db`).

use std::path::PathBuf;

use bwip_core::Report;
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};

pub fn dir() -> Option<PathBuf> {
    dirs::home_dir().map(|h| h.join(".bwip"))
}

/// Crée `~/.bwip`, lisible par son seul propriétaire (il contient IP, FAI et chemin réseau).
fn ensure_dir() -> std::io::Result<PathBuf> {
    let d = dir().ok_or_else(|| std::io::Error::other("dossier personnel introuvable"))?;
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(&d)?;
    Ok(d)
}

/// Fichier réservé à son propriétaire (sans effet hors Unix).
fn owner_only(path: &std::path::Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    }
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default, clap::ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum Palette {
    #[default]
    Auto,
    Craie,
    Nuit,
    Ambre,
}

impl Palette {
    pub fn next(self) -> Self {
        match self {
            Palette::Auto => Palette::Craie,
            Palette::Craie => Palette::Nuit,
            Palette::Nuit => Palette::Ambre,
            Palette::Ambre => Palette::Auto,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Palette::Auto => "auto",
            Palette::Craie => "craie",
            Palette::Nuit => "nuit",
            Palette::Ambre => "ambre",
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub palette: Palette,
    pub privacy: bool,
}

impl Config {
    /// Préférences enregistrées, ou valeurs par défaut si le fichier manque ou est illisible.
    pub fn load() -> Self {
        dir()
            .and_then(|d| std::fs::read_to_string(d.join("config.json")).ok())
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) -> std::io::Result<()> {
        let path = ensure_dir()?.join("config.json");
        let json = serde_json::to_string_pretty(self).map_err(std::io::Error::other)?;
        std::fs::write(&path, json)?;
        owner_only(&path)
    }
}

/// Une ligne de l'historique.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Entry {
    pub id: i64,
    pub started_at: u64,
    pub server: String,
    pub down: Option<f64>,
    pub up: Option<f64>,
    pub idle_ms: Option<f64>,
    pub loaded_ms: Option<f64>,
    pub grade: Option<String>,
    pub loss: Option<f64>,
}

pub struct History {
    db: Connection,
}

impl History {
    pub fn open_default() -> rusqlite::Result<Self> {
        let d = ensure_dir().map_err(|_| rusqlite::Error::InvalidPath(PathBuf::from("~/.bwip")))?;
        let path = d.join("history.db");
        let db = Connection::open(&path)?;
        owner_only(&path).map_err(|_| rusqlite::Error::InvalidPath(path.clone()))?;
        Self::with(db)
    }

    pub fn with(db: Connection) -> rusqlite::Result<Self> {
        db.execute_batch(
            "CREATE TABLE IF NOT EXISTS runs (
                id INTEGER PRIMARY KEY,
                started_at INTEGER NOT NULL,
                server TEXT NOT NULL,
                down REAL, up REAL, idle_ms REAL, loaded_ms REAL,
                grade TEXT, loss REAL,
                report TEXT NOT NULL
            );
            CREATE INDEX IF NOT EXISTS runs_started ON runs(started_at);",
        )?;
        Ok(Self { db })
    }

    /// Enregistre un test ; en mode confidentialité, sans ce qui identifie la personne.
    /// Un test incomplet (pas de débit descendant) n'est pas gardé : il fausserait les tendances.
    pub fn save(&self, r: &Report, private: bool) -> rusqlite::Result<Option<i64>> {
        if r.download.is_none() {
            return Ok(None);
        }
        let redacted;
        let r = if private {
            redacted = r.redacted();
            &redacted
        } else {
            r
        };
        let loaded = [r.latency.loaded_down, r.latency.loaded_up].into_iter().flatten().map(|s| s.median).reduce(f64::max);
        let json = serde_json::to_string(r).map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?;
        self.db.execute(
            "INSERT INTO runs (started_at, server, down, up, idle_ms, loaded_ms, grade, loss, report)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                r.started_at as i64,
                r.server,
                r.download.as_ref().map(|d| d.mbps),
                r.upload.as_ref().map(|u| u.mbps),
                r.latency.idle.map(|s| s.median),
                loaded,
                r.latency.grade.map(|g| g.as_str()),
                r.loss.as_ref().map(|l| l.percent),
                json,
            ],
        )?;
        Ok(Some(self.db.last_insert_rowid()))
    }

    /// Les `limit` derniers tests, du plus ancien au plus récent.
    pub fn recent(&self, limit: usize) -> rusqlite::Result<Vec<Entry>> {
        let mut stmt = self.db.prepare(
            "SELECT id, started_at, server, down, up, idle_ms, loaded_ms, grade, loss
             FROM runs ORDER BY started_at DESC, id DESC LIMIT ?1",
        )?;
        let rows = stmt.query_map([limit as i64], |row| {
            Ok(Entry {
                id: row.get(0)?,
                started_at: row.get::<_, i64>(1)? as u64,
                server: row.get(2)?,
                down: row.get(3)?,
                up: row.get(4)?,
                idle_ms: row.get(5)?,
                loaded_ms: row.get(6)?,
                grade: row.get(7)?,
                loss: row.get(8)?,
            })
        })?;
        let mut entries = rows.collect::<rusqlite::Result<Vec<_>>>()?;
        entries.reverse();
        Ok(entries)
    }

    pub fn delete(&self, id: i64) -> rusqlite::Result<bool> {
        Ok(self.db.execute("DELETE FROM runs WHERE id = ?1", [id])? > 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bwip_core::*;

    fn report(started_at: u64, down: f64) -> Report {
        Report {
            started_at,
            seconds: 20.0,
            server: "Cloudflare CDG".into(),
            connection: bwip_core::Connection::default(),
            download: Some(Throughput { mbps: down, peak: down, bytes: 1, streams: 6, seconds: 8.0, samples: vec![] }),
            upload: None,
            latency: Latency {
                idle: None,
                loaded_down: None,
                loaded_up: None,
                increase: None,
                grade: Some(Grade::C),
                note: None,
                timeline: vec![],
            },
            dns: None,
            loss: None,
            trace: vec![],
            mtu: None,
            skipped: vec![],
            verdict: Verdict { level: Level::Warn, title: "t".into(), detail: "d".into() },
        }
    }

    #[test]
    fn saves_and_lists_oldest_first() {
        let h = History::with(rusqlite::Connection::open_in_memory().unwrap()).unwrap();
        h.save(&report(200, 300.0), false).unwrap();
        h.save(&report(100, 100.0), false).unwrap();
        h.save(&report(300, 412.6), false).unwrap();
        let recent = h.recent(2).unwrap();
        assert_eq!(recent.iter().map(|e| e.started_at).collect::<Vec<_>>(), vec![200, 300]);
        assert_eq!(recent[1].down, Some(412.6));
        assert_eq!(recent[1].grade.as_deref(), Some("C"));
    }

    #[test]
    fn private_save_strips_identity() {
        let h = History::with(rusqlite::Connection::open_in_memory().unwrap()).unwrap();
        let mut r = report(1, 1.0);
        r.connection.client_ip = Some("203.0.113.7".into());
        r.connection.isp = Some("FAI".into());
        h.save(&r, true).unwrap();
        let json: String = h.db.query_row("SELECT report FROM runs", [], |row| row.get(0)).unwrap();
        assert!(!json.contains("203.0.113.7") && !json.contains("\"FAI\""), "{json}");
    }

    #[test]
    fn incomplete_test_is_not_saved() {
        let h = History::with(rusqlite::Connection::open_in_memory().unwrap()).unwrap();
        let mut r = report(1, 1.0);
        r.download = None;
        assert_eq!(h.save(&r, false).unwrap(), None);
        assert!(h.recent(10).unwrap().is_empty());
    }

    #[test]
    fn deletes_one_entry() {
        let h = History::with(rusqlite::Connection::open_in_memory().unwrap()).unwrap();
        let id = h.save(&report(1, 1.0), false).unwrap().unwrap();
        assert!(h.delete(id).unwrap());
        assert!(!h.delete(id).unwrap());
        assert!(h.recent(10).unwrap().is_empty());
    }

    #[test]
    fn palette_cycles_back_to_auto() {
        let mut p = Palette::Auto;
        for _ in 0..4 {
            p = p.next();
        }
        assert_eq!(p, Palette::Auto);
    }
}
