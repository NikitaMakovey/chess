//! Opening positions the games start from.
//!
//! Deterministic engines would replay the same game over and over from the
//! initial position, so every pair of games starts from an opening line
//! (played once with each engine as White, the cutechess-cli convention).
//!
//! Without `--openings` the arena uses [`builtin`]: common, roughly balanced
//! main lines. An openings file has one opening per line, either a FEN or a
//! SAN move sequence from the initial position (move numbers such as `1.`,
//! `2.c4` or `3...` and a trailing result token such as `1-0` or `*` are
//! ignored; PGN comments and variations are not supported); blank lines and
//! lines starting with `#` are skipped.

use core::fmt;

use chess_core::Game;

/// An opening: a start position plus SAN moves played from it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Opening {
    /// Name (the `Opening` PGN tag).
    pub name: String,
    /// Starting FEN, `None` for the initial position.
    pub fen: Option<String>,
    /// Moves in SAN, played as "book" moves (no engine search).
    pub moves: Vec<String>,
}

impl Opening {
    /// A game with the opening already played.
    pub fn to_game(&self) -> Result<Game, OpeningError> {
        let mut game = match &self.fen {
            Some(fen) => Game::from_fen(fen).map_err(|e| OpeningError {
                opening: self.name.clone(),
                message: format!("invalid FEN: {e}"),
            })?,
            None => Game::new(),
        };
        for san in &self.moves {
            game.push_san(san).map_err(|e| OpeningError {
                opening: self.name.clone(),
                message: format!("move '{san}': {e}"),
            })?;
        }
        if game.outcome().is_some() {
            return Err(OpeningError {
                opening: self.name.clone(),
                message: "the game is already over".to_owned(),
            });
        }
        Ok(game)
    }
}

/// An opening that cannot be played.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpeningError {
    /// The opening's name (for files: `<path>:<line>`).
    pub opening: String,
    /// What is wrong.
    pub message: String,
}

impl fmt::Display for OpeningError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "opening {}: {}", self.opening, self.message)
    }
}

impl std::error::Error for OpeningError {}

/// Built-in opening lines: (name, SAN moves from the initial position).
const BUILTIN: [(&str, &str); 16] = [
    ("Italian Game", "e4 e5 Nf3 Nc6 Bc4 Bc5"),
    ("Ruy Lopez", "e4 e5 Nf3 Nc6 Bb5 a6 Ba4 Nf6"),
    ("Scotch Game", "e4 e5 Nf3 Nc6 d4 exd4 Nxd4"),
    ("Petrov Defence", "e4 e5 Nf3 Nf6 Nxe5 d6 Nf3 Nxe4"),
    // The Najdorf is defined by its 10th ply (5...a6).
    (
        "Sicilian Defence, Najdorf",
        "e4 c5 Nf3 d6 d4 cxd4 Nxd4 Nf6 Nc3 a6",
    ),
    ("French Defence", "e4 e6 d4 d5 Nc3 Nf6"),
    ("Caro-Kann Defence", "e4 c6 d4 d5 Nc3 dxe4 Nxe4 Bf5"),
    ("Scandinavian Defence", "e4 d5 exd5 Qxd5 Nc3 Qa5"),
    ("Queen's Gambit Declined", "d4 d5 c4 e6 Nc3 Nf6 Bg5 Be7"),
    ("Queen's Gambit Accepted", "d4 d5 c4 dxc4 Nf3 Nf6 e3 e6"),
    ("Slav Defence", "d4 d5 c4 c6 Nf3 Nf6 Nc3 dxc4"),
    ("King's Indian Defence", "d4 Nf6 c4 g6 Nc3 Bg7 e4 d6"),
    ("Nimzo-Indian Defence", "d4 Nf6 c4 e6 Nc3 Bb4"),
    ("Grunfeld Defence", "d4 Nf6 c4 g6 Nc3 d5"),
    ("English Opening", "c4 e5 Nc3 Nc6 g3 g6 Bg2 Bg7"),
    ("London System", "d4 d5 Bf4 Nf6 e3 e6 Nf3 c5"),
];

/// The built-in opening lines.
pub fn builtin() -> Vec<Opening> {
    BUILTIN
        .iter()
        .map(|(name, moves)| Opening {
            name: (*name).to_owned(),
            fen: None,
            moves: moves.split_whitespace().map(str::to_owned).collect(),
        })
        .collect()
}

/// Parses an openings file's text (see the [module docs](self)); `source`
/// names the file in opening names and errors. Every opening is checked to
/// be playable.
pub fn parse(text: &str, source: &str) -> Result<Vec<Opening>, OpeningError> {
    let mut openings = Vec::new();
    for (i, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let name = format!("{source}:{}", i + 1);
        let first = line.split_whitespace().next().unwrap_or_default();
        let opening = if first.contains('/') {
            Opening {
                name,
                fen: Some(line.to_owned()),
                moves: Vec::new(),
            }
        } else {
            let moves = line
                .split_whitespace()
                .filter(|t| !RESULTS.contains(t))
                .map(strip_move_number)
                .filter(|t| !t.is_empty())
                .map(str::to_owned)
                .collect();
            Opening {
                name,
                fen: None,
                moves,
            }
        };
        opening.to_game()?;
        openings.push(opening);
    }
    if openings.is_empty() {
        return Err(OpeningError {
            opening: source.to_owned(),
            message: "no openings in file".to_owned(),
        });
    }
    Ok(openings)
}

/// PGN game-termination markers, skipped in move lines.
const RESULTS: [&str; 4] = ["1-0", "0-1", "1/2-1/2", "*"];

/// Strips a leading move number (`12.` or `12...`) from a token; a token
/// whose digits are not followed by a dot is returned unchanged.
fn strip_move_number(token: &str) -> &str {
    let rest = token.trim_start_matches(|c: char| c.is_ascii_digit());
    if rest.len() < token.len() && rest.starts_with('.') {
        rest.trim_start_matches('.')
    } else {
        token
    }
}

/// Reads and parses an openings file.
pub fn load(path: &str) -> Result<Vec<Opening>, OpeningError> {
    let text = std::fs::read_to_string(path).map_err(|e| OpeningError {
        opening: path.to_owned(),
        message: format!("cannot read file: {e}"),
    })?;
    parse(&text, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_openings_are_legal_and_distinct() {
        let openings = builtin();
        assert_eq!(openings.len(), 16);
        let mut fens = Vec::new();
        for o in &openings {
            let game = o.to_game().unwrap_or_else(|e| panic!("{e}"));
            assert!((4..=10).contains(&game.ply_count()), "{}", o.name);
            assert!(game.outcome().is_none());
            fens.push(game.position().to_fen());
        }
        fens.sort();
        fens.dedup();
        assert_eq!(fens.len(), openings.len());
    }

    #[test]
    fn parses_file_lines() {
        let text = "# comment\n\n1. e4 e5 2. Nf3 Nc6\n\
                    rnbqkbnr/pppp1ppp/8/4p3/4P3/8/PPPP1PPP/RNBQKBNR w KQkq - 0 2\n\
                    d4 d5 2.c4\n\
                    1. e4 e5 2. Nf3 Nc6 1-0\n\
                    1. d4 d5 1/2-1/2\n\
                    c4 e5 *\n";
        let openings = parse(text, "book.txt").unwrap();
        assert_eq!(openings.len(), 6);
        assert_eq!(openings[3].moves, ["e4", "e5", "Nf3", "Nc6"]);
        assert_eq!(openings[4].moves, ["d4", "d5"]);
        assert!(openings[4].fen.is_none());
        assert_eq!(openings[5].moves, ["c4", "e5"]);
        assert_eq!(openings[0].name, "book.txt:3");
        assert_eq!(openings[0].moves, ["e4", "e5", "Nf3", "Nc6"]);
        assert!(openings[1].fen.is_some());
        assert_eq!(openings[2].moves, ["d4", "d5", "c4"]);
    }

    #[test]
    fn rejects_bad_lines() {
        let err = parse("e4 e5\ne4 e5 Ke3\n", "f").unwrap_err();
        assert_eq!(err.opening, "f:2");
        assert!(err.to_string().contains("'Ke3'"), "{err}");
        assert!(parse("8/8/8 w - - 0 1\n", "f").is_err());
        assert!(parse("# only comments\n", "f").is_err());
        assert!(load("/nonexistent/openings.txt").is_err());
    }
}
