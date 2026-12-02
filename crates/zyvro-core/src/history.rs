//! L'histoire du projet : ce qui a été livré (ou abandonné), pour qui revient
//! des mois plus tard. Les intentions closes quittent la mémoire au bout d'une
//! semaine ([`crate::ProjectState::archive`]) ; ce qu'on veut en relire reste
//! ici, en court : un « chapitre » par intention, ses tâches et leur résumé,
//! ce qu'elle a coûté. Le journal sur disque garde tout le reste.

use crate::cost::Totals;
use crate::ids::{IntentId, TaskId};
use crate::state::ProjectState;
use crate::work::{Intent, IntentStatus, Stage, Task};

/// Chapitres gardés en mémoire, au plus ; les plus anciens restent dans le journal.
pub const CHAPTERS_KEPT: usize = 2_000;
/// Longueur d'un résumé de tâche dans l'histoire.
pub const SUMMARY_CHARS: usize = 280;

/// Une tâche, telle que l'histoire la garde.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChapterTask {
    pub id: TaskId,
    pub title: String,
    /// Ce que sa session a rendu en passant en revue.
    pub summary: Option<String>,
    pub merged: bool,
}

impl ChapterTask {
    pub fn of(task: &Task) -> Self {
        Self {
            id: task.id,
            title: task.title.clone(),
            summary: task.summary.as_deref().map(|s| clip(s, SUMMARY_CHARS)),
            merged: task.stage == Stage::Merged,
        }
    }
}

/// Ce qui reste d'une intention (ou de ses tâches) une fois archivée.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Chapter {
    pub title: String,
    pub status: Option<IntentStatus>,
    pub created_at: u64,
    pub finished_at: Option<u64>,
    /// Ses tâches archivées, dans l'ordre.
    pub tasks: Vec<ChapterTask>,
    pub totals: Totals,
    /// L'intention elle-même a quitté la mémoire (pas seulement des tâches).
    pub closed: bool,
}

/// Une ligne de l'histoire : une intention livrée, validée ou abandonnée.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub intent: IntentId,
    pub title: String,
    pub status: IntentStatus,
    pub created_at: u64,
    /// Livrée ou abandonnée à ce moment (à défaut, sa création).
    pub finished_at: u64,
    pub tasks: Vec<ChapterTask>,
    pub totals: Totals,
    /// Son fil est encore en mémoire : on peut l'ouvrir.
    pub in_memory: bool,
}

impl Entry {
    /// Des tâches fusionnées puis l'intention abandonnée : on est revenu dessus.
    pub fn reverted(&self) -> bool {
        self.status == IntentStatus::Dropped && self.tasks.iter().any(|t| t.merged)
    }

    pub fn merged(&self) -> usize {
        self.tasks.iter().filter(|t| t.merged).count()
    }

    /// Tous les mots de `query` apparaissent dans son titre, ses tâches ou leurs résumés.
    pub fn matches(&self, query: &str) -> bool {
        let words: Vec<String> = query.split_whitespace().map(fold).collect();
        if words.is_empty() {
            return true;
        }
        let mut text = fold(&self.title);
        text.push(' ');
        text.push_str(&self.intent.to_string().to_lowercase());
        for t in &self.tasks {
            text.push(' ');
            text.push_str(&fold(&t.title));
            text.push(' ');
            text.push_str(&t.id.to_string().to_lowercase());
            if let Some(s) = &t.summary {
                text.push(' ');
                text.push_str(&fold(s));
            }
        }
        words.iter().all(|w| text.contains(w.as_str()))
    }
}

/// Minuscules sans accents : « Livrée » se trouve en tapant « livree ».
fn fold(text: &str) -> String {
    text.chars()
        .flat_map(char::to_lowercase)
        .map(|c| match c {
            'à' | 'â' | 'ä' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'î' | 'ï' => 'i',
            'ô' | 'ö' => 'o',
            'ù' | 'û' | 'ü' => 'u',
            'ç' => 'c',
            other => other,
        })
        .collect()
}

pub(crate) fn clip(text: &str, max: usize) -> String {
    let text = text.trim();
    if text.chars().count() <= max { text.to_owned() } else { text.chars().take(max - 1).collect::<String>() + "…" }
}

fn finished(status: IntentStatus) -> bool {
    matches!(status, IntentStatus::Delivered | IntentStatus::Done | IntentStatus::Dropped)
}

/// L'histoire du projet, la plus récente d'abord : les intentions finies encore
/// en mémoire, puis celles qui n'y sont plus que par leur chapitre.
pub fn entries(s: &ProjectState) -> Vec<Entry> {
    let mut out: Vec<Entry> = s
        .intents
        .values()
        .filter(|i| finished(i.status))
        .map(|i| live_entry(s, i))
        .chain(s.chapters.iter().filter(|(_, c)| c.closed).filter_map(|(id, c)| {
            Some(Entry {
                intent: *id,
                title: c.title.clone(),
                status: c.status.filter(|st| finished(*st))?,
                created_at: c.created_at,
                finished_at: c.finished_at.unwrap_or(c.created_at),
                tasks: c.tasks.clone(),
                totals: c.totals,
                in_memory: false,
            })
        }))
        .collect();
    out.sort_by(|a, b| b.finished_at.cmp(&a.finished_at).then(b.intent.cmp(&a.intent)));
    out
}

fn live_entry(s: &ProjectState, i: &Intent) -> Entry {
    let archived = s.chapters.get(&i.id);
    let mut tasks: Vec<ChapterTask> = archived.map(|c| c.tasks.clone()).unwrap_or_default();
    tasks.extend(i.tasks.iter().filter_map(|t| s.tasks.get(t)).map(ChapterTask::of));
    tasks.sort_by_key(|t| t.id);
    let mut totals = s.costs.intents.get(&i.id).copied().unwrap_or_default();
    if let Some(c) = archived {
        totals.merge(&c.totals);
    }
    Entry {
        intent: i.id,
        title: i.title(),
        status: i.status,
        created_at: i.created_at,
        finished_at: i.finished_at.unwrap_or(i.created_at),
        tasks,
        totals,
        in_memory: true,
    }
}

/// Des chiffres pour tout le projet, depuis le début.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Overview {
    /// Livrées ou validées.
    pub delivered: usize,
    pub dropped: usize,
    pub merged_tasks: usize,
    pub totals: Totals,
    /// La première intention de l'histoire.
    pub since: Option<u64>,
    /// Intentions archivées dont le chapitre n'est plus en mémoire.
    pub forgotten: u64,
}

pub fn overview(s: &ProjectState, entries: &[Entry]) -> Overview {
    let delivered = entries.iter().filter(|e| matches!(e.status, IntentStatus::Delivered | IntentStatus::Done)).count();
    let since = entries.iter().map(|e| e.created_at).chain(s.intents.values().map(|i| i.created_at)).min();
    let kept = s.chapters.values().filter(|c| c.closed).count() as u64;
    Overview {
        delivered,
        dropped: entries.len() - delivered,
        merged_tasks: entries.iter().map(Entry::merged).sum(),
        totals: s.costs.total,
        since,
        forgotten: s.archived.intents.saturating_sub(kept),
    }
}
