//! Engine factory: [`EngineSpec`] names an engine configuration as a short
//! string (`"random"`, `"alphabeta[:<personality>]"`,
//! `"mcts[:<personality>]"`) that the arena CLI and the web worker share.

use core::fmt;
use core::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::personality::{self, Personality};
use crate::{AlphaBeta, Engine, Mcts, RandomEngine};

/// Which engine to build, parsed from / displayed as a string.
///
/// | string                    | engine                                     |
/// |---------------------------|--------------------------------------------|
/// | `random`                  | [`RandomEngine`]                           |
/// | `alphabeta`               | [`AlphaBeta`] with the `balanced` weights  |
/// | `alphabeta:<personality>` | [`AlphaBeta`] with a [personality] preset  |
/// | `mcts`                    | [`Mcts`] with the `balanced` weights       |
/// | `mcts:<personality>`      | [`Mcts`] with a [personality] preset       |
///
/// Personality names are those of [`personality::ALL`], and only those
/// presets are supported: the string form stores just the name, so a spec
/// built around another `&'static Personality` (its fields are public) does
/// not round-trip through [`Display`](fmt::Display) / serde. The default
/// personality (`balanced`) is accepted but omitted when displayed, so
/// `"alphabeta:balanced"` displays as `"alphabeta"`. Serde uses the same
/// string.
///
/// [personality]: crate::personality
///
/// ```
/// use engine::{EngineSpec, personality};
///
/// let spec: EngineSpec = "mcts:aggressive".parse().unwrap();
/// assert_eq!(spec, EngineSpec::Mcts(&personality::AGGRESSIVE));
/// assert_eq!(spec.to_string(), "mcts:aggressive");
/// assert_eq!("alphabeta:balanced".parse::<EngineSpec>().unwrap().to_string(), "alphabeta");
/// assert!("alphabeta:reckless".parse::<EngineSpec>().is_err());
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
#[non_exhaustive]
pub enum EngineSpec {
    /// [`RandomEngine`].
    Random,
    /// [`AlphaBeta`] with the personality's weights.
    AlphaBeta(&'static Personality),
    /// [`Mcts`] with the personality's weights.
    Mcts(&'static Personality),
}

impl EngineSpec {
    /// `alphabeta` with the default personality.
    pub const ALPHABETA: EngineSpec = EngineSpec::AlphaBeta(&personality::BALANCED);
    /// `mcts` with the default personality.
    pub const MCTS: EngineSpec = EngineSpec::Mcts(&personality::BALANCED);

    /// Builds a fresh engine. A [`RandomEngine`] gets
    /// [`RandomEngine::DEFAULT_SEED`].
    pub fn build(&self) -> Box<dyn Engine + Send> {
        self.build_with_seed(RandomEngine::DEFAULT_SEED)
    }

    /// Builds a fresh engine; `seed` seeds engines that use randomness
    /// ([`RandomEngine`]) and is ignored by deterministic ones.
    pub fn build_with_seed(&self, seed: u64) -> Box<dyn Engine + Send> {
        match self {
            EngineSpec::Random => Box::new(RandomEngine::new(seed)),
            EngineSpec::AlphaBeta(p) => Box::new(AlphaBeta::with_weights(p.weights)),
            EngineSpec::Mcts(p) => Box::new(Mcts::with_weights(p.weights)),
        }
    }

    /// The engine name without the personality: `"random"`, `"alphabeta"`
    /// or `"mcts"`.
    pub const fn engine_name(&self) -> &'static str {
        match self {
            EngineSpec::Random => "random",
            EngineSpec::AlphaBeta(_) => "alphabeta",
            EngineSpec::Mcts(_) => "mcts",
        }
    }

    /// The personality, for engines that take one.
    pub const fn personality(&self) -> Option<&'static Personality> {
        match self {
            EngineSpec::Random => None,
            EngineSpec::AlphaBeta(p) | EngineSpec::Mcts(p) => Some(p),
        }
    }
}

impl fmt::Display for EngineSpec {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.engine_name())?;
        match self.personality() {
            Some(p) if p.name != personality::BALANCED.name => write!(f, ":{}", p.name),
            _ => Ok(()),
        }
    }
}

/// Error from parsing an [`EngineSpec`].
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum SpecError {
    /// The string is empty.
    Empty,
    /// The engine name is not known.
    UnknownEngine(String),
    /// The personality name is not known.
    UnknownPersonality(String),
    /// The engine does not take a personality (e.g. `random:x`).
    NoPersonalities(String),
}

impl fmt::Display for SpecError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SpecError::Empty => f.write_str("empty engine spec"),
            SpecError::UnknownEngine(name) => {
                write!(
                    f,
                    "unknown engine '{name}' (available: random, alphabeta, mcts)"
                )
            }
            SpecError::UnknownPersonality(name) => {
                write!(
                    f,
                    "unknown personality '{name}' (available: {})",
                    personality::names()
                )
            }
            SpecError::NoPersonalities(engine) => {
                write!(f, "engine '{engine}' takes no personality")
            }
        }
    }
}

impl std::error::Error for SpecError {}

impl FromStr for EngineSpec {
    type Err = SpecError;

    fn from_str(s: &str) -> Result<EngineSpec, SpecError> {
        if s.is_empty() {
            return Err(SpecError::Empty);
        }
        let (name, personality) = match s.split_once(':') {
            Some((name, p)) => (name, Some(p)),
            None => (s, None),
        };
        let lookup = |p: Option<&str>| match p {
            None => Ok(personality::balanced()),
            Some(p) => personality::find(p).ok_or_else(|| SpecError::UnknownPersonality(p.into())),
        };
        match name {
            "random" if personality.is_some() => Err(SpecError::NoPersonalities(name.into())),
            "random" => Ok(EngineSpec::Random),
            "alphabeta" => lookup(personality).map(EngineSpec::AlphaBeta),
            "mcts" => lookup(personality).map(EngineSpec::Mcts),
            _ => Err(SpecError::UnknownEngine(name.to_owned())),
        }
    }
}

impl TryFrom<String> for EngineSpec {
    type Error = SpecError;

    fn try_from(s: String) -> Result<EngineSpec, SpecError> {
        s.parse()
    }
}

impl From<EngineSpec> for String {
    fn from(spec: EngineSpec) -> String {
        spec.to_string()
    }
}
