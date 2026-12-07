//! Engine factory: [`EngineSpec`] names an engine configuration as a short
//! string (`"random"`, `"alphabeta"`, `"alphabeta:<personality>"`) that the
//! arena CLI and the web worker share.

use core::fmt;
use core::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::{AlphaBeta, Engine, RandomEngine};

/// Which engine to build, parsed from / displayed as a string.
///
/// | string                    | engine                                   |
/// |---------------------------|------------------------------------------|
/// | `random`                  | [`RandomEngine`]                         |
/// | `alphabeta`               | [`AlphaBeta`] with default weights       |
/// | `alphabeta:<personality>` | reserved: no personalities exist yet, so |
/// |                           | every name is rejected                   |
///
/// ```
/// use engine::EngineSpec;
///
/// let spec: EngineSpec = "alphabeta".parse().unwrap();
/// assert_eq!(spec, EngineSpec::AlphaBeta);
/// assert_eq!(spec.to_string(), "alphabeta");
/// assert!("alphabeta:aggressive".parse::<EngineSpec>().is_err());
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
#[non_exhaustive]
pub enum EngineSpec {
    /// [`RandomEngine`].
    Random,
    /// [`AlphaBeta`] with default weights.
    AlphaBeta,
}

impl EngineSpec {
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
            EngineSpec::AlphaBeta => Box::new(AlphaBeta::new()),
        }
    }

    /// The canonical string for this spec (what [`Display`](fmt::Display)
    /// prints and [`FromStr`] accepts).
    pub const fn as_str(&self) -> &'static str {
        match self {
            EngineSpec::Random => "random",
            EngineSpec::AlphaBeta => "alphabeta",
        }
    }
}

impl fmt::Display for EngineSpec {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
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
                write!(f, "unknown engine '{name}' (available: random, alphabeta)")
            }
            SpecError::UnknownPersonality(name) => {
                write!(f, "unknown personality '{name}' (available: none yet)")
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
        let spec = match name {
            "random" => EngineSpec::Random,
            "alphabeta" => EngineSpec::AlphaBeta,
            _ => return Err(SpecError::UnknownEngine(name.to_owned())),
        };
        match (spec, personality) {
            (_, None) => Ok(spec),
            (EngineSpec::AlphaBeta, Some(p)) => Err(SpecError::UnknownPersonality(p.to_owned())),
            (_, Some(_)) => Err(SpecError::NoPersonalities(name.to_owned())),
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
        spec.as_str().to_owned()
    }
}
