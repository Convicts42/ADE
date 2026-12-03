//! Lecture d'un diff unifié (`git diff`) pour l'écran de revue.
//!
//! Pur et sans entrée-sortie : le moteur lance Git, le cœur découpe la sortie
//! en fichiers, blocs et lignes numérotées.

/// Nature d'une ligne de diff.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineKind {
    Context,
    Added,
    Removed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffLine {
    pub kind: LineKind,
    /// Numéro dans l'ancienne version (absent pour une ligne ajoutée).
    pub old: Option<u32>,
    /// Numéro dans la nouvelle version (absent pour une ligne retirée).
    pub new: Option<u32>,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hunk {
    /// L'en-tête `@@ -a,b +c,d @@ contexte`.
    pub header: String,
    pub lines: Vec<DiffLine>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FileDiff {
    /// Chemin dans la nouvelle version (ou l'ancienne, pour un fichier supprimé).
    pub path: String,
    /// Ancien chemin, s'il a été renommé.
    pub renamed_from: Option<String>,
    pub created: bool,
    pub deleted: bool,
    pub binary: bool,
    pub added: u32,
    pub removed: u32,
    pub hunks: Vec<Hunk>,
}

/// Totaux d'un diff.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DiffStats {
    pub files: u32,
    pub added: u32,
    pub removed: u32,
}

impl DiffStats {
    pub fn of(files: &[FileDiff]) -> Self {
        files.iter().fold(Self::default(), |s, f| Self {
            files: s.files + 1,
            added: s.added + f.added,
            removed: s.removed + f.removed,
        })
    }

    /// « 2 fichiers, +3 −1 ».
    pub fn label(&self) -> String {
        let files = if self.files == 1 { "1 fichier".to_owned() } else { format!("{} fichiers", self.files) };
        format!("{files}, +{} −{}", self.added, self.removed)
    }
}

/// Découpe la sortie de `git diff` (format unifié).
pub fn parse_unified(text: &str) -> Vec<FileDiff> {
    let mut files: Vec<FileDiff> = Vec::new();
    let (mut old_no, mut new_no) = (0u32, 0u32);

    for raw in text.lines() {
        let line = raw.strip_suffix('\r').unwrap_or(raw);

        if let Some(rest) = line.strip_prefix("diff --git ") {
            files.push(FileDiff { path: git_path(rest).unwrap_or_default(), ..FileDiff::default() });
            continue;
        }
        let Some(file) = files.last_mut() else { continue };

        // En-têtes, avant le premier bloc.
        if file.hunks.is_empty() && !line.starts_with("@@") {
            if let Some(from) = line.strip_prefix("rename from ") {
                file.renamed_from = Some(from.to_owned());
            } else if let Some(to) = line.strip_prefix("rename to ") {
                file.path = to.to_owned();
            } else if line.starts_with("new file mode") {
                file.created = true;
            } else if line.starts_with("deleted file mode") {
                file.deleted = true;
            } else if line.starts_with("Binary files ") || line == "GIT binary patch" {
                file.binary = true;
            } else if let Some(path) = line.strip_prefix("+++ ") {
                if let Some(p) = path.strip_prefix("b/") {
                    file.path = p.to_owned();
                }
            } else if let Some(path) = line.strip_prefix("--- ")
                && file.path.is_empty()
                && let Some(p) = path.strip_prefix("a/")
            {
                file.path = p.to_owned();
            }
            continue;
        }

        if line.starts_with("@@") {
            let (o, n) = hunk_starts(line);
            old_no = o;
            new_no = n;
            file.hunks.push(Hunk { header: line.to_owned(), lines: Vec::new() });
            continue;
        }
        let Some(hunk) = file.hunks.last_mut() else { continue };
        let (kind, text) = match line.as_bytes().first() {
            Some(b'+') => (LineKind::Added, &line[1..]),
            Some(b'-') => (LineKind::Removed, &line[1..]),
            Some(b' ') => (LineKind::Context, &line[1..]),
            // « \ No newline at end of file » et lignes vides de fin.
            _ => continue,
        };
        let (old, new) = match kind {
            LineKind::Added => {
                new_no += 1;
                file.added += 1;
                (None, Some(new_no))
            }
            LineKind::Removed => {
                old_no += 1;
                file.removed += 1;
                (Some(old_no), None)
            }
            LineKind::Context => {
                old_no += 1;
                new_no += 1;
                (Some(old_no), Some(new_no))
            }
        };
        hunk.lines.push(DiffLine { kind, old, new, text: text.to_owned() });
    }
    files
}

/// `a/x b/y` → `y` (chemins sans espaces ; sinon le `+++` corrige).
fn git_path(rest: &str) -> Option<String> {
    rest.rsplit_once(" b/").map(|(_, p)| p.to_owned())
}

/// Premiers numéros de ligne d'un en-tête `@@ -a,b +c,d @@`, moins un (le
/// compteur est incrémenté avant chaque ligne).
fn hunk_starts(header: &str) -> (u32, u32) {
    let mut old = 0;
    let mut new = 0;
    for part in header.split_whitespace().skip(1).take(2) {
        let n = part[1..].split(',').next().and_then(|n| n.parse::<u32>().ok()).unwrap_or(1);
        if part.starts_with('-') {
            old = n.saturating_sub(1);
        } else if part.starts_with('+') {
            new = n.saturating_sub(1);
        }
    }
    (old, new)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "diff --git a/HELLO.md b/HELLO.md\r
new file mode 100644\r
index 0000000..4b1b1b1\r
--- /dev/null\r
+++ b/HELLO.md\r
@@ -0,0 +1 @@\r
+Bienvenue à toutes les personnes qui contribuent.\r
diff --git a/README.md b/README.md\r
index 1111111..2222222 100644\r
--- a/README.md\r
+++ b/README.md\r
@@ -1,3 +1,5 @@\r
 # Atelier de test\r
 \r
-Un petit dépôt.\r
+Un petit dépôt pour essayer Atlas Editor.\r
+\r
+Commencez par le [mot d’accueil](HELLO.md).\r
\\ No newline at end of file\r
diff --git a/logo.png b/logo.png\r
Binary files a/logo.png and b/logo.png differ\r
";

    #[test]
    fn files_hunks_and_line_numbers() {
        let files = parse_unified(SAMPLE);
        assert_eq!(files.len(), 3);

        let hello = &files[0];
        assert_eq!(hello.path, "HELLO.md");
        assert!(hello.created);
        assert_eq!((hello.added, hello.removed), (1, 0));
        assert_eq!(hello.hunks[0].lines[0].new, Some(1));

        let readme = &files[1];
        assert_eq!((readme.added, readme.removed), (3, 1));
        let lines = &readme.hunks[0].lines;
        assert_eq!(lines.len(), 6);
        assert_eq!((lines[0].kind, lines[0].old, lines[0].new), (LineKind::Context, Some(1), Some(1)));
        assert_eq!((lines[2].kind, lines[2].old, lines[2].new), (LineKind::Removed, Some(3), None));
        assert_eq!((lines[3].kind, lines[3].old, lines[3].new), (LineKind::Added, None, Some(3)));
        assert_eq!(lines[5].text, "Commencez par le [mot d’accueil](HELLO.md).");

        assert!(files[2].binary);
        assert_eq!(DiffStats::of(&files).label(), "3 fichiers, +4 −1");
    }

    #[test]
    fn renames_and_deletions() {
        let text = "diff --git a/old.rs b/new.rs\nsimilarity index 90%\nrename from old.rs\nrename to new.rs\n\
diff --git a/gone.txt b/gone.txt\ndeleted file mode 100644\n--- a/gone.txt\n+++ /dev/null\n@@ -1 +0,0 @@\n-adieu\n";
        let files = parse_unified(text);
        assert_eq!(files[0].path, "new.rs");
        assert_eq!(files[0].renamed_from.as_deref(), Some("old.rs"));
        assert_eq!(files[1].path, "gone.txt");
        assert!(files[1].deleted);
        assert_eq!(files[1].hunks[0].lines[0].old, Some(1));
    }

    #[test]
    fn empty_diff() {
        assert!(parse_unified("").is_empty());
        assert_eq!(DiffStats::of(&[]).label(), "0 fichiers, +0 −0");
    }
}
