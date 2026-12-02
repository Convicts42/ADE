//! Noms des icônes du design system (grille de 16, en trait).
//!
//! Le cœur ne connaît que le nom ; le tracé SVG vit dans l'interface.

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum IconName {
    Dashboard,
    Inbox,
    Kanban,
    Agents,
    Gauge,
    Book,
    Sliders,
    Search,
    Bell,
    BellOff,
    Shell,
    Edit,
    Web,
    Question,
    Eye,
    Merge,
    Coins,
    Alert,
    Lock,
    Steer,
    Stop,
    Compact,
    Release,
    Undo,
    Play,
    Pause,
    Send,
    Plus,
    Close,
    Check,
    ChevronRight,
    ChevronDown,
    More,
    External,
    Copy,
    Filter,
    Sparkle,
    Branch,
    Cube,
    Flask,
    File,
    Folder,
    Clock,
    User,
    Terminal,
    Graph,
    Refresh,
    Offline,
    Info,
    Message,
    Keyboard,
    Layers,
    Cpu,
    Minus,
    Square,
    Prompt,
    Hub,
    Code,
    /// Un tracé de pouls : « Maintenant », ce qui bat en ce moment.
    Pulse,
    /// Un fanion : une étape de la feuille de route.
    Flag,
    ChevronUp,
}

impl IconName {
    /// Toutes les icônes, dans l'ordre de déclaration (`ALL[i as usize] == i`).
    pub const ALL: [IconName; 61] = [
        IconName::Dashboard,
        IconName::Inbox,
        IconName::Kanban,
        IconName::Agents,
        IconName::Gauge,
        IconName::Book,
        IconName::Sliders,
        IconName::Search,
        IconName::Bell,
        IconName::BellOff,
        IconName::Shell,
        IconName::Edit,
        IconName::Web,
        IconName::Question,
        IconName::Eye,
        IconName::Merge,
        IconName::Coins,
        IconName::Alert,
        IconName::Lock,
        IconName::Steer,
        IconName::Stop,
        IconName::Compact,
        IconName::Release,
        IconName::Undo,
        IconName::Play,
        IconName::Pause,
        IconName::Send,
        IconName::Plus,
        IconName::Close,
        IconName::Check,
        IconName::ChevronRight,
        IconName::ChevronDown,
        IconName::More,
        IconName::External,
        IconName::Copy,
        IconName::Filter,
        IconName::Sparkle,
        IconName::Branch,
        IconName::Cube,
        IconName::Flask,
        IconName::File,
        IconName::Folder,
        IconName::Clock,
        IconName::User,
        IconName::Terminal,
        IconName::Graph,
        IconName::Refresh,
        IconName::Offline,
        IconName::Info,
        IconName::Message,
        IconName::Keyboard,
        IconName::Layers,
        IconName::Cpu,
        IconName::Minus,
        IconName::Square,
        IconName::Prompt,
        IconName::Hub,
        IconName::Code,
        IconName::Pulse,
        IconName::Flag,
        IconName::ChevronUp,
    ];

    pub fn index(self) -> usize {
        self as usize
    }

    pub fn from_index(index: usize) -> Option<Self> {
        Self::ALL.get(index).copied()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_is_in_declaration_order() {
        for (i, icon) in IconName::ALL.iter().enumerate() {
            assert_eq!(icon.index(), i);
        }
    }
}
