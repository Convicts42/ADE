//! Journal d'événements sur disque : un événement JSON par ligne, ajouté à la
//! fin et synchronisé à chaque écriture. Rien n'est réécrit ; l'état se
//! reconstruit en rejouant le fichier ligne à ligne (sans tout garder en mémoire).

use std::fs::{File, OpenOptions};
use std::io::{self, BufRead, BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use zyvro_core::ProjectState;
use zyvro_core::event::Event;

/// Tous les combien d'événements le travail terminé quitte la mémoire : pendant
/// le rejeu, la mémoire ne monte jamais au-delà du travail vivant.
pub const ARCHIVE_EVERY: u64 = 1_000;

pub struct EventLog {
    path: PathBuf,
    writer: BufWriter<File>,
}

/// Ce que le rejeu a trouvé.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Replay {
    pub events: u64,
    /// Lignes illisibles ignorées (écriture interrompue, par exemple).
    pub skipped: u64,
}

impl EventLog {
    /// Ouvre (ou crée) le journal et reconstruit l'état.
    pub fn open(path: &Path) -> io::Result<(Self, ProjectState, Replay)> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let mut state = ProjectState::default();
        state.costs = zyvro_core::cost::Ledger::local(crate::engine::local_offset_minutes());
        let mut replay = Replay::default();

        if path.exists() {
            let reader = BufReader::new(File::open(path)?);
            for line in reader.lines() {
                let line = line?;
                if line.trim().is_empty() {
                    continue;
                }
                match serde_json::from_str::<Event>(&line) {
                    Ok(event) => {
                        state.apply(&event);
                        replay.events += 1;
                        // L'horloge du rejeu est celle du journal.
                        if replay.events.is_multiple_of(ARCHIVE_EVERY) {
                            state.archive(event.at);
                        }
                    }
                    Err(_) => replay.skipped += 1,
                }
            }
        }
        state.archive(crate::engine::now_ms());

        let mut file = OpenOptions::new().create(true).read(true).append(true).open(path)?;
        // Une ligne interrompue ne doit pas se coller au prochain événement.
        if file.metadata()?.len() > 0 {
            let mut last = [0u8; 1];
            file.seek(SeekFrom::End(-1))?;
            file.read_exact(&mut last)?;
            if last[0] != b'\n' {
                file.write_all(b"\n")?;
            }
        }
        Ok((Self { path: path.to_owned(), writer: BufWriter::new(file) }, state, replay))
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn append(&mut self, event: &Event) -> io::Result<()> {
        serde_json::to_writer(&mut self.writer, event)?;
        self.writer.write_all(b"\n")
    }

    /// Vide le tampon et force l'écriture sur disque.
    pub fn sync(&mut self) -> io::Result<()> {
        self.writer.flush()?;
        self.writer.get_ref().sync_data()
    }
}
