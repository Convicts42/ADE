//! Outils de texte partagés.

/// Met en minuscules et retire les accents courants, pour une recherche
/// qui trouve « Tâches » en tapant « taches ».
pub fn fold(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars().flat_map(char::to_lowercase) {
        match c {
            'à' | 'á' | 'â' | 'ä' | 'ã' | 'å' => out.push('a'),
            'ç' => out.push('c'),
            'é' | 'è' | 'ê' | 'ë' => out.push('e'),
            'í' | 'ì' | 'î' | 'ï' => out.push('i'),
            'ñ' => out.push('n'),
            'ó' | 'ò' | 'ô' | 'ö' | 'õ' => out.push('o'),
            'ú' | 'ù' | 'û' | 'ü' => out.push('u'),
            'ý' | 'ÿ' => out.push('y'),
            'œ' => out.push_str("oe"),
            'æ' => out.push_str("ae"),
            '’' | '‘' => out.push('\''),
            _ => out.push(c),
        }
    }
    out
}

/// Montant en dollars à la française : « 1 240 $ » (espace fine insécable).
pub fn format_usd(cents: u64) -> String {
    let dollars = (cents + 50) / 100;
    let digits = dollars.to_string();
    let mut grouped = String::new();
    for (i, d) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            grouped.push('\u{202F}');
        }
        grouped.push(d);
    }
    format!("{grouped}\u{00A0}$")
}

const DAY_MS: i64 = 86_400_000;
const WEEKDAYS: [&str; 7] = ["dim.", "lun.", "mar.", "mer.", "jeu.", "ven.", "sam."];
const MONTHS: [&str; 12] = ["janv.", "févr.", "mars", "avr.", "mai", "juin", "juil.", "août", "sept.", "oct.", "nov.", "déc."];

/// Une durée, sans fausse précision : « 3 j 4 h », « 5 h 20 », « 12 min », « 18 s ».
pub fn format_duration(ms: u64) -> String {
    let minutes = ms / 60_000;
    match (minutes / 1440, minutes / 60 % 24, minutes % 60) {
        (0, 0, 0) => format!("{} s", ms / 1000),
        (0, 0, m) => format!("{m} min"),
        (0, h, 0) => format!("{h} h"),
        (0, h, m) => format!("{h} h {m:02}"),
        (d, 0, _) => format!("{d} j"),
        (d, h, _) => format!("{d} j {h} h"),
    }
}

/// Date civile (année, mois de 1 à 12, jour) d'un jour Unix.
fn civil(days: i64) -> (i64, usize, i64) {
    // Algorithme de Howard Hinnant (days_from_civil inversé).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month as usize, day)
}

/// Un moment en heure locale, relatif à `now` : « aujourd’hui à 14 h 05 »,
/// « demain à 9 h », « ven. 4 déc. à 9 h ». `offset_minutes` : décalage de
/// l'heure locale sur UTC.
pub fn format_moment(ms: u64, now: u64, offset_minutes: i32) -> String {
    let local = |t: u64| t as i64 + i64::from(offset_minutes) * 60_000;
    let (t, n) = (local(ms), local(now));
    let day = t.div_euclid(DAY_MS);
    let minutes = t.rem_euclid(DAY_MS) / 60_000;
    let time = match (minutes / 60, minutes % 60) {
        (h, 0) => format!("{h} h"),
        (h, m) => format!("{h} h {m:02}"),
    };
    match day - n.div_euclid(DAY_MS) {
        0 => format!("aujourd’hui à {time}"),
        1 => format!("demain à {time}"),
        -1 => format!("hier à {time}"),
        _ => {
            let (_, month, date) = civil(day);
            let weekday = WEEKDAYS[(day + 4).rem_euclid(7) as usize];
            format!("{weekday} {date} {} à {time}", MONTHS[month - 1])
        }
    }
}

/// Le jour local d'un instant, en jours Unix.
pub fn local_day(ms: u64, offset_minutes: i32) -> i64 {
    (ms as i64 + i64::from(offset_minutes) * 60_000).div_euclid(DAY_MS)
}

/// « 4 déc. » pour un jour Unix.
pub fn format_day(day: i64) -> String {
    let (_, month, date) = civil(day);
    format!("{date} {}", MONTHS[month - 1])
}

/// Le titre d'un jour dans une liste qui remonte le temps : « Aujourd’hui »,
/// « Hier », « lun. 30 nov. », et l'année quand ce n'est pas celle de `today`.
pub fn day_heading(day: i64, today: i64) -> String {
    match today - day {
        0 => "Aujourd’hui".to_owned(),
        1 => "Hier".to_owned(),
        _ => {
            let (year, month, date) = civil(day);
            let weekday = WEEKDAYS[(day + 4).rem_euclid(7) as usize];
            if civil(today).0 == year { format!("{weekday} {date} {}", MONTHS[month - 1]) } else { format!("{weekday} {date} {} {year}", MONTHS[month - 1]) }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn day_headings() {
        // 1796371200 s : vendredi 4 décembre 2026.
        let friday = local_day(1_796_371_200_000, 60);
        assert_eq!(day_heading(friday, friday), "Aujourd’hui");
        assert_eq!(day_heading(friday - 1, friday), "Hier");
        assert_eq!(day_heading(friday - 4, friday), "lun. 30 nov.");
        assert_eq!(day_heading(friday - 365, friday), "jeu. 4 déc. 2025");
    }

    #[test]
    fn durations_and_moments() {
        assert_eq!(format_duration(18_400), "18 s");
        assert_eq!(format_duration(12 * 60_000), "12 min");
        assert_eq!(format_duration(5 * 3_600_000 + 20 * 60_000), "5 h 20");
        assert_eq!(format_duration(2 * 3_600_000), "2 h");
        assert_eq!(format_duration(3 * 86_400_000 + 4 * 3_600_000 + 59 * 60_000), "3 j 4 h");

        // 1796371200 s : vendredi 4 décembre 2026, 8 h UTC ; 9 h à Paris (UTC+1).
        let reset = 1_796_371_200_000;
        let tuesday = reset - 3 * 86_400_000;
        assert_eq!(format_moment(reset, tuesday, 60), "ven. 4 déc. à 9 h");
        assert_eq!(format_moment(reset, reset - 86_400_000, 60), "demain à 9 h");
        assert_eq!(format_moment(reset + 5 * 60_000, reset, 0), "aujourd’hui à 8 h 05");
        assert_eq!(format_day(local_day(reset, 60)), "4 déc.");
        assert_eq!(civil(0), (1970, 1, 1));
        assert_eq!(civil(11_016), (2000, 2, 29));
    }

    #[test]
    fn fold_removes_accents_and_case() {
        assert_eq!(fold("Tâches"), "taches");
        assert_eq!(fold("Coûts et SANTÉ"), "couts et sante");
        assert_eq!(fold("Œuvre"), "oeuvre");
    }

    #[test]
    fn usd_is_grouped_by_thousands() {
        assert_eq!(format_usd(31_200), "312\u{00A0}$");
        assert_eq!(format_usd(124_000), "1\u{202F}240\u{00A0}$");
        assert_eq!(format_usd(0), "0\u{00A0}$");
    }
}
