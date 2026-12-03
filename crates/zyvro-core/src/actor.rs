//! Qui agit : l'humain, le manager, une session d'agent, ou Atlas Editor lui-même.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(into = "String", try_from = "String")]
pub enum Actor {
    Human,
    /// L'agent chef : il découpe les intentions et répartit le travail.
    Manager,
    /// Une session d'agent, par son nom (« texture-streamer »).
    Agent(String),
    System,
}

impl Actor {
    pub fn label(&self) -> String {
        match self {
            Actor::Human => "Toi".to_owned(),
            Actor::Manager => "Manager".to_owned(),
            Actor::Agent(name) => name.clone(),
            Actor::System => "Atlas Editor".to_owned(),
        }
    }
}

impl fmt::Display for Actor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Actor::Human => f.write_str("human"),
            Actor::Manager => f.write_str("manager"),
            Actor::Agent(name) => write!(f, "agent:{name}"),
            Actor::System => f.write_str("system"),
        }
    }
}

impl FromStr for Actor {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "human" => Ok(Actor::Human),
            "manager" => Ok(Actor::Manager),
            "system" => Ok(Actor::System),
            other => match other.strip_prefix("agent:") {
                Some(name) if !name.is_empty() => Ok(Actor::Agent(name.to_owned())),
                _ => Err(format!("acteur inconnu : « {other} »")),
            },
        }
    }
}

impl From<Actor> for String {
    fn from(actor: Actor) -> String {
        actor.to_string()
    }
}

impl TryFrom<String> for Actor {
    type Error = String;
    fn try_from(s: String) -> Result<Self, Self::Error> {
        s.parse()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        for a in [Actor::Human, Actor::Manager, Actor::System, Actor::Agent("mip-selector".into())] {
            assert_eq!(a.to_string().parse::<Actor>(), Ok(a));
        }
        assert!("agent:".parse::<Actor>().is_err());
    }
}
