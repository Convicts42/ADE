//! Cœur d'Atlas Editor, la passerelle entre des agents et un humain.
//!
//! Ce crate ne dépend d'aucune interface et ne fait aucune entrée-sortie. Il
//! porte le domaine (intentions, tâches, décisions, savoir), le journal
//! d'événements qui le fait évoluer, et les outils typés qui le manipulent.
//! Principe du design system : « ce que voit l'humain, un agent sait le
//! faire » — l'interface appelle les mêmes outils que les agents.

pub mod actor;
pub mod autopilot;
pub mod budget;
pub mod checks;
pub mod command;
pub mod cost;
pub mod decision;
pub mod diff;
pub mod event;
pub mod history;
pub mod icon;
pub mod ids;
pub mod knowledge;
pub mod model;
pub mod models;
pub mod policy;
pub mod quota;
pub mod remote;
pub mod report;
pub mod review;
pub mod roadmap;
pub mod state;
pub mod text;
pub mod tools;
pub mod work;

pub use actor::Actor;
pub use command::{Action, Command, Group};
pub use icon::IconName;
pub use model::{Destination, ShellSnapshot, Zoom};
pub use state::ProjectState;
