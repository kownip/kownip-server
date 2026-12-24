//! Which metadata server answers for movies and for series: the choice an
//! administrator makes in settings, applied live.

use std::sync::{Arc, RwLock};

/// What a title is, for routing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Movie,
    Series,
}

/// The administrator's choice of metadata server.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Choice {
    /// TMDB for everything.
    #[default]
    Tmdb,
    /// TVDB for everything.
    Tvdb,
    /// TMDB for movies, TVDB for series.
    Hybrid,
}

impl Choice {
    /// Reads the setting's value.
    pub fn parse(value: &str) -> Option<Choice> {
        match value {
            "tmdb" => Some(Choice::Tmdb),
            "tvdb" => Some(Choice::Tvdb),
            "hybrid" => Some(Choice::Hybrid),
            _ => None,
        }
    }

    /// The setting's value.
    pub fn as_str(self) -> &'static str {
        match self {
            Choice::Tmdb => "tmdb",
            Choice::Tvdb => "tvdb",
            Choice::Hybrid => "hybrid",
        }
    }

    /// The provider that answers for `kind`.
    pub fn provider(self, kind: Kind) -> &'static str {
        match (self, kind) {
            (Choice::Tmdb, _) | (Choice::Hybrid, Kind::Movie) => "tmdb",
            (Choice::Tvdb, _) | (Choice::Hybrid, Kind::Series) => "tvdb",
        }
    }
}

/// The live choice, shared by everything that picks a provider. A routing
/// that was never given a choice lets every provider answer.
#[derive(Debug, Default)]
pub struct Routing {
    choice: RwLock<Option<Choice>>,
}

impl Routing {
    /// A routing that lets every provider answer.
    pub fn all() -> Arc<Routing> {
        Arc::new(Routing::default())
    }

    /// A routing that follows `choice`.
    pub fn new(choice: Choice) -> Arc<Routing> {
        Arc::new(Routing {
            choice: RwLock::new(Some(choice)),
        })
    }

    /// Changes the choice; the next lookup follows it.
    pub fn set(&self, choice: Choice) {
        *self.choice.write().expect("routing lock") = Some(choice);
    }

    /// The current choice, if one was made.
    pub fn choice(&self) -> Option<Choice> {
        *self.choice.read().expect("routing lock")
    }

    /// Whether `provider` answers for `kind` now.
    pub fn serves(&self, provider: &str, kind: Kind) -> bool {
        self.choice().is_none_or(|c| c.provider(kind) == provider)
    }

    /// Whether `provider` answers for any kind now.
    pub fn uses(&self, provider: &str) -> bool {
        self.serves(provider, Kind::Movie) || self.serves(provider, Kind::Series)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uses_names_the_providers_of_the_choice() {
        let used = |choice| {
            let routing = Routing::new(choice);
            (routing.uses("tmdb"), routing.uses("tvdb"))
        };
        assert_eq!(used(Choice::Tmdb), (true, false));
        assert_eq!(used(Choice::Tvdb), (false, true));
        assert_eq!(used(Choice::Hybrid), (true, true));
    }
}
