//! Personalities: named presets of evaluation [`Weights`].
//!
//! A personality is data, not code: the same search runs with a different
//! set of per-term percentages, so it prefers different moves. Every preset
//! keeps the terms it does not mention at 100 %.
//!
//! | name          | weights (percent; others 100)                           |
//! |---------------|---------------------------------------------------------|
//! | `balanced`    | all 100 (the default)                                   |
//! | `aggressive`  | King safety 180, Mobility 160, Material 90              |
//! | `positional`  | Pawn structure 170, Piece placement 160, Mobility 110   |
//! | `materialist` | Material 130, every other term 70                       |
//!
//! "King attack weighted up": the King safety term of a side includes the
//! penalty for enemy pieces attacking its king zone (see [`crate::eval`]),
//! and the evaluation is the difference of both sides' terms. Raising the
//! King safety weight therefore rewards attacking the enemy king zone as
//! much as it punishes exposing one's own king; no separate attack term is
//! needed.
//!
//! ```
//! use engine::personality::{self, Personality};
//!
//! let p = personality::find("aggressive").unwrap();
//! assert_eq!(p.weights.king_safety, 180);
//! assert_eq!(Personality::default().name, "balanced");
//! assert_eq!(personality::ALL.len(), 4);
//! ```

use crate::eval::Weights;

/// A named evaluation weight preset.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Personality {
    /// Lower-case name used in engine specs, e.g. `"aggressive"`.
    pub name: &'static str,
    /// One-line description for the UI.
    pub description: &'static str,
    /// The evaluation weights.
    pub weights: Weights,
}

/// All weights at 100 %.
const NEUTRAL: Weights = Weights {
    material: 100,
    piece_placement: 100,
    mobility: 100,
    king_safety: 100,
    pawn_structure: 100,
    bishop_pair: 100,
    rook_open_file: 100,
};

/// Every term at 100 %: the default evaluation.
pub const BALANCED: Personality = Personality {
    name: "balanced",
    description: "Default weights: every evaluation term at 100%",
    weights: NEUTRAL,
};

/// King attack and mobility weighted up, material slightly down.
pub const AGGRESSIVE: Personality = Personality {
    name: "aggressive",
    description: "King attack and mobility weighted up, material slightly down",
    weights: Weights {
        king_safety: 180,
        mobility: 160,
        material: 90,
        ..NEUTRAL
    },
};

/// Pawn structure and piece placement weighted up.
pub const POSITIONAL: Personality = Personality {
    name: "positional",
    description: "Pawn structure and piece placement weighted up",
    weights: Weights {
        pawn_structure: 170,
        piece_placement: 160,
        mobility: 110,
        ..NEUTRAL
    },
};

/// Material weighted up, everything else down.
pub const MATERIALIST: Personality = Personality {
    name: "materialist",
    description: "Material weighted up, every positional term down",
    weights: Weights {
        material: 130,
        piece_placement: 70,
        mobility: 70,
        king_safety: 70,
        pawn_structure: 70,
        bishop_pair: 70,
        rook_open_file: 70,
    },
};

/// Every preset, the default ([`BALANCED`]) first.
pub static ALL: [Personality; 4] = [BALANCED, AGGRESSIVE, POSITIONAL, MATERIALIST];

/// The preset called `name` (exact, lower-case match).
pub fn find(name: &str) -> Option<&'static Personality> {
    ALL.iter().find(|p| p.name == name)
}

/// The default preset, [`BALANCED`], as a `'static` reference.
pub fn balanced() -> &'static Personality {
    &ALL[0]
}

/// The preset names, comma-separated (for error messages).
pub fn names() -> String {
    ALL.iter().map(|p| p.name).collect::<Vec<_>>().join(", ")
}

impl Default for Personality {
    fn default() -> Personality {
        BALANCED
    }
}
