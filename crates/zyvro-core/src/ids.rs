//! Identifiants lisibles : `I-3` (intention), `T-142` (tâche), `D-12`
//! (décision), `K-7` (savoir), `R-2` (étape de la feuille de route). Sérialisés tels quels dans le journal.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

macro_rules! readable_id {
    ($(#[$doc:meta])* $name:ident, $prefix:literal) => {
        $(#[$doc])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
        #[serde(into = "String", try_from = "String")]
        pub struct $name(pub u32);

        impl $name {
            pub const PREFIX: &'static str = $prefix;
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, "{}-{}", $prefix, self.0)
            }
        }

        impl FromStr for $name {
            type Err = String;

            /// Accepte « T-12 », « t-12 » ou « 12 ».
            fn from_str(s: &str) -> Result<Self, Self::Err> {
                let s = s.trim();
                let digits = match s.split_once('-') {
                    Some((prefix, rest)) if prefix.eq_ignore_ascii_case($prefix) => rest,
                    Some(_) => return Err(format!("« {s} » n’est pas un identifiant {}-…", $prefix)),
                    None => s,
                };
                digits
                    .parse::<u32>()
                    .map($name)
                    .map_err(|_| format!("« {s} » n’est pas un identifiant {}-…", $prefix))
            }
        }

        impl From<$name> for String {
            fn from(id: $name) -> String {
                id.to_string()
            }
        }

        impl TryFrom<String> for $name {
            type Error = String;
            fn try_from(s: String) -> Result<Self, Self::Error> {
                s.parse()
            }
        }
    };
}

readable_id!(
    /// Une intention donnée par l'humain.
    IntentId, "I"
);
readable_id!(
    /// Une tâche du plan.
    TaskId, "T"
);
readable_id!(
    /// Une décision qui attend (ou a reçu) une réponse.
    DecisionId, "D"
);
readable_id!(
    /// Une entrée du savoir du projet.
    KnowledgeId, "K"
);
readable_id!(
    /// Une étape de la feuille de route du projet.
    MilestoneId, "R"
);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_and_display() {
        assert_eq!("T-142".parse::<TaskId>(), Ok(TaskId(142)));
        assert_eq!("t-7".parse::<TaskId>(), Ok(TaskId(7)));
        assert_eq!("12".parse::<DecisionId>(), Ok(DecisionId(12)));
        assert!("D-3".parse::<TaskId>().is_err());
        assert!("T-x".parse::<TaskId>().is_err());
        assert_eq!(IntentId(3).to_string(), "I-3");
    }

    #[test]
    fn serde_uses_readable_form() {
        assert_eq!(serde_json::to_string(&KnowledgeId(7)).unwrap(), "\"K-7\"");
        assert_eq!(serde_json::from_str::<TaskId>("\"T-9\"").unwrap(), TaskId(9));
    }
}
