//! Share links: the game and its settings in the page URL, with no
//! backend. Pure (no browser types), so it is unit-tested natively.
//!
//! # URL format
//!
//! ```text
//! https://host/path/?white=human&black=alphabeta&personality=aggressive&level=5#pgn=<data>
//! ```
//!
//! **Query** (all optional; the settings of the game to start):
//!
//! | parameter                    | values                                                   |
//! |------------------------------|----------------------------------------------------------|
//! | `white`, `black`             | `human`, `random`, `alphabeta[:<p>]`, `mcts[:<p>]`        |
//! | `personality`                | `balanced`, `aggressive`, `positional`, `materialist`    |
//! | `level`                      | `1`..`10`                                                |
//! | `white_level`, `black_level` | `1`..`10`, overriding `level` for that side              |
//!
//! `personality` and `level` apply to the engine sides that do not name
//! their own. One human and one engine start a Play game (the human plays
//! that color); two engines start a Watch game; two humans are refused
//! ("human vs human is not supported yet"). A side left out defaults to
//! `human` when the other side is an engine. With neither side given,
//! `personality` and `level` change the engines of the current settings.
//!
//! **Fragment** (optional; what is on the board):
//!
//! * `#fen=<FEN>`: start from this position. Percent-encoded; spaces may be
//!   written `_` (what [`fen_fragment`] writes), `+`, `%20` or as is.
//! * `#pgn=<data>`: open this game, showing its last position. `<data>` is
//!   the PGN text compressed with raw DEFLATE ([RFC 1951]) and encoded as
//!   base64url without padding ([RFC 4648 §5]). A game that does not start
//!   from the standard position carries its start in the PGN `SetUp`/`FEN`
//!   tags.
//!
//! [RFC 1951]: https://www.rfc-editor.org/rfc/rfc1951
//! [RFC 4648 §5]: https://www.rfc-editor.org/rfc/rfc4648#section-5

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use chess_core::{Color, Game};
use engine::{EngineSpec, Limits, Personality, personality};
use percent_encoding::percent_decode_str;

use crate::app::{Mode, Settings};
use crate::model::{ColorChoice, Opponent, Player};

/// Largest PGN accepted from a link after decompression (a 400-ply game
/// is about 4 KB), so a crafted link cannot exhaust memory.
pub const MAX_PGN_BYTES: usize = 1 << 20;

/// Most plies accepted in a linked or saved game. Real games stay far
/// below (the longest tournament games are under 1 200 plies); the cap
/// keeps a tiny link of a repetitive move list from loading a huge game.
pub const MAX_PLIES: usize = 2000;

/// The error for a link that names two human players.
pub const HUMAN_VS_HUMAN: &str = "human vs human is not supported yet";

/// DEFLATE level for links (miniz's default).
const COMPRESSION_LEVEL: u8 = 6;

/// `text` compressed (raw DEFLATE) and encoded as base64url without
/// padding.
pub fn compress(text: &str) -> String {
    URL_SAFE_NO_PAD.encode(miniz_oxide::deflate::compress_to_vec(
        text.as_bytes(),
        COMPRESSION_LEVEL,
    ))
}

/// The inverse of [`compress`].
pub fn decompress(data: &str) -> Result<String, String> {
    let bytes = URL_SAFE_NO_PAD
        .decode(data.trim())
        .map_err(|e| format!("the link looks truncated or damaged (not base64url: {e})"))?;
    let raw =
        miniz_oxide::inflate::decompress_to_vec_with_limit(&bytes, MAX_PGN_BYTES).map_err(|e| {
            format!("the link looks truncated or damaged (not compressed PGN data: {e})")
        })?;
    String::from_utf8(raw).map_err(|_| "not UTF-8 text".to_owned())
}

/// Percent-decodes a URL component (`+` is left as is).
fn percent_decoded(s: &str) -> Result<String, String> {
    percent_decode_str(s)
        .decode_utf8()
        .map(|s| s.into_owned())
        .map_err(|_| "not UTF-8 text".to_owned())
}

/// What a link's fragment puts on the board.
#[derive(Clone, Debug)]
pub enum Start {
    /// `#fen=`: a position to start from.
    Fen(Game),
    /// `#pgn=`: a game to open at its last position.
    Pgn(Game),
}

impl Start {
    /// The game record.
    pub fn game(&self) -> &Game {
        match self {
            Start::Fen(g) | Start::Pgn(g) => g,
        }
    }

    /// The game record, by value.
    pub fn into_game(self) -> Game {
        match self {
            Start::Fen(g) | Start::Pgn(g) => g,
        }
    }
}

/// Parses the URL fragment (`location.hash`, with or without the `#`):
/// `Ok(None)` when it is empty.
pub fn parse_fragment(hash: &str) -> Result<Option<Start>, String> {
    let hash = hash.strip_prefix('#').unwrap_or(hash);
    if hash.is_empty() {
        return Ok(None);
    }
    let (key, value) = hash.split_once('=').unwrap_or((hash, ""));
    match key {
        "fen" => {
            let fen = percent_decoded(value)
                .map_err(|e| format!("invalid FEN in the link: {e}"))?
                .replace(['_', '+'], " ");
            Game::from_fen(fen.trim())
                .map(|g| Some(Start::Fen(g)))
                .map_err(|e| format!("invalid FEN in the link: {e}"))
        }
        "pgn" => {
            let pgn = decompress(value).map_err(|e| format!("invalid PGN in the link: {e}"))?;
            let game =
                chess_core::parse_pgn(&pgn).map_err(|e| format!("invalid PGN in the link: {e}"))?;
            check_length(&game).map_err(|e| format!("invalid PGN in the link: {e}"))?;
            Ok(Some(Start::Pgn(game)))
        }
        _ => Err(format!(
            "unknown link fragment '#{key}' (expected #fen= or #pgn=)"
        )),
    }
}

/// An error for a game longer than [`MAX_PLIES`].
pub fn check_length(game: &Game) -> Result<(), String> {
    let plies = game.ply_count();
    if plies > MAX_PLIES {
        Err(format!("too long ({plies} plies, max {MAX_PLIES})"))
    } else {
        Ok(())
    }
}

/// The `#fen=` fragment for `fen` (spaces written as `_`).
pub fn fen_fragment(fen: &str) -> String {
    format!("#fen={}", fen.replace(' ', "_"))
}

/// The `#pgn=` fragment for `pgn`.
pub fn pgn_fragment(pgn: &str) -> String {
    format!("#pgn={}", compress(pgn))
}

/// One side as named in the query.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Seat {
    Human,
    /// An engine; `explicit` is the personality written after `:`, if any.
    Engine {
        spec: EngineSpec,
        explicit: bool,
    },
}

fn parse_seat(name: &str, value: &str) -> Result<Seat, String> {
    if value == "human" {
        return Ok(Seat::Human);
    }
    let spec = value
        .parse::<EngineSpec>()
        .map_err(|e| format!("{name}: {e} (or human)"))?;
    Ok(Seat::Engine {
        spec,
        explicit: value.contains(':'),
    })
}

fn parse_level(name: &str, value: &str) -> Result<u8, String> {
    value
        .parse::<u8>()
        .ok()
        .filter(|l| (1..=Limits::MAX_LEVEL).contains(l))
        .ok_or_else(|| {
            format!(
                "{name}: '{value}' is not a level (1 to {})",
                Limits::MAX_LEVEL
            )
        })
}

/// The settings a link's query string asks for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Query {
    white: Option<Seat>,
    black: Option<Seat>,
    personality: Option<&'static Personality>,
    level: Option<u8>,
    white_level: Option<u8>,
    black_level: Option<u8>,
}

/// Parses the query string (`location.search`, with or without the `?`).
/// Unknown parameters are ignored, as is usual. A bad value is reported
/// (one message per parameter, naming it) and that parameter left out;
/// the others still apply.
pub fn parse_query(search: &str) -> (Query, Vec<String>) {
    let search = search.strip_prefix('?').unwrap_or(search);
    let mut q = Query::default();
    let mut errors = Vec::new();
    for pair in search.split('&').filter(|p| !p.is_empty()) {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        if let Err(e) = q.set(key, value) {
            errors.push(e);
        }
    }
    (q, errors)
}

impl Query {
    /// True if the query sets nothing (no known parameter parsed).
    pub fn is_empty(&self) -> bool {
        *self == Query::default()
    }

    /// Sets one parameter from its raw (still percent-encoded) value;
    /// unknown keys are ignored.
    fn set(&mut self, key: &str, raw: &str) -> Result<(), String> {
        const KNOWN: [&str; 6] = [
            "white",
            "black",
            "personality",
            "level",
            "white_level",
            "black_level",
        ];
        if !KNOWN.contains(&key) {
            return Ok(());
        }
        let value = percent_decoded(&raw.replace('+', " ")).map_err(|e| format!("{key}: {e}"))?;
        let value = value.trim();
        match key {
            "white" => self.white = Some(parse_seat(key, value)?),
            "black" => self.black = Some(parse_seat(key, value)?),
            "personality" => {
                self.personality = Some(personality::find(value).ok_or_else(|| {
                    format!(
                        "personality: unknown personality '{value}' (available: {})",
                        personality::names()
                    )
                })?);
            }
            "level" => self.level = Some(parse_level(key, value)?),
            "white_level" => self.white_level = Some(parse_level(key, value)?),
            _ => self.black_level = Some(parse_level(key, value)?),
        }
        Ok(())
    }

    /// `opponent` with this query's `personality` (unless `explicit`) and
    /// level for `color` applied.
    fn apply(&self, opponent: Opponent, color: Option<Color>, explicit: bool) -> Opponent {
        let mut o = opponent;
        if let (Some(p), false) = (self.personality, explicit) {
            o = o.with_personality(p);
        }
        let side_level = match color {
            Some(Color::White) => self.white_level,
            Some(Color::Black) => self.black_level,
            None => None,
        };
        if let (Some(level), false) = (side_level.or(self.level), o.engine == EngineSpec::Random) {
            o.level = level;
        }
        o
    }

    /// The players the query names, with `personality` and the levels
    /// applied (`default_level` where it sets none); `Ok(None)` if it names
    /// neither side; an error for two humans.
    pub fn players(&self, default_level: u8) -> Result<Option<[Player; 2]>, String> {
        let (white, black) = match (self.white, self.black) {
            (None, None) => return Ok(None),
            (Some(Seat::Human), Some(Seat::Human))
            | (Some(Seat::Human), None)
            | (None, Some(Seat::Human)) => return Err(HUMAN_VS_HUMAN.to_owned()),
            (w, b) => (w.unwrap_or(Seat::Human), b.unwrap_or(Seat::Human)),
        };
        let player = |seat: Seat, color: Color| match seat {
            Seat::Human => Player::Human,
            Seat::Engine { spec, explicit } => {
                let o = Opponent {
                    engine: spec,
                    level: default_level,
                };
                Player::Engine(self.apply(o, Some(color), explicit))
            }
        };
        Ok(Some([
            player(white, Color::White),
            player(black, Color::Black),
        ]))
    }
}

/// The query string (without `?`) that names `players`: both sides, and
/// `level` (or `white_level`/`black_level` when the engines' levels
/// differ). The personality is part of each engine's name.
pub fn query_for(players: [Player; 2]) -> String {
    let side = |p: Player| match p {
        Player::Human => "human".to_owned(),
        Player::Engine(o) => o.engine.to_string(),
    };
    let levels: Vec<(Color, u8)> = Color::ALL
        .into_iter()
        .filter_map(|c| match players[c.index()] {
            Player::Engine(o) if o.engine != EngineSpec::Random => Some((c, o.level)),
            _ => None,
        })
        .collect();
    let mut q = format!("white={}&black={}", side(players[0]), side(players[1]));
    match levels.as_slice() {
        [] => {}
        [(_, l)] => q.push_str(&format!("&level={l}")),
        [(_, a), (_, b)] if a == b => q.push_str(&format!("&level={a}")),
        many => {
            for (c, l) in many {
                let name = match c {
                    Color::White => "white_level",
                    Color::Black => "black_level",
                };
                q.push_str(&format!("&{name}={l}"));
            }
        }
    }
    q
}

/// The share link for a game: `base` (the page URL without query or
/// fragment), the players as a query, and the game as a fragment: none
/// for an empty game from the standard position, `#fen=` for an empty
/// game from another position, else `#pgn=` with `pgn` (the game's PGN).
pub fn share_link(base: &str, players: [Player; 2], game: &Game, pgn: &str) -> String {
    let fragment = if game.ply_count() > 0 {
        pgn_fragment(pgn)
    } else if game.starts_from_startpos() {
        String::new()
    } else {
        fen_fragment(&game.start_position().to_fen())
    };
    format!("{base}?{}{fragment}", query_for(players))
}

/// What to do with a link.
#[derive(Clone, Debug)]
pub struct Launch {
    /// The mode to show.
    pub mode: Mode,
    /// The top-bar settings (and the new game's).
    pub settings: Settings,
    /// The game to load (a start position or a game to resume), if any.
    pub start: Option<Start>,
    /// Play mode: the human's color for this game (else
    /// [`Settings::color`] decides).
    pub human: Option<Color>,
}

/// Turns a link into a [`Launch`], starting from the current `mode` and
/// `settings`. The players come from the query, else from the `White` and
/// `Black` tags of a `#pgn=` game written by this app, else from the
/// current settings (with the query's `personality` and `level`); in Play
/// mode the human then plays the side to move of a linked position. An
/// error (two humans) keeps the current mode and settings.
pub fn launch(
    mode: Mode,
    settings: Settings,
    query: &Query,
    start: Option<Start>,
) -> Result<Launch, String> {
    let queried = query.players(settings.opponent.level)?;
    let tagged = match &start {
        Some(Start::Pgn(g)) => {
            let tag = |name| g.tag(name).and_then(Player::from_label);
            match (tag("White"), tag("Black")) {
                (Some(w), Some(b)) if (w, b) != (Player::Human, Player::Human) => Some([w, b]),
                _ => None,
            }
        }
        _ => None,
    };
    let mut settings = settings;
    let side_to_move = start.as_ref().map(|s| s.game().position().side_to_move());
    let (mode, human) = match queried.or(tagged) {
        Some([Player::Engine(w), Player::Engine(b)]) => {
            settings.white = w;
            settings.black = b;
            (Mode::Watch, None)
        }
        Some(players) => {
            let human = if players[0] == Player::Human {
                Color::White
            } else {
                Color::Black
            };
            if let Player::Engine(o) = players[(!human).index()] {
                settings.opponent = o;
            }
            settings.color = match human {
                Color::White => ColorChoice::White,
                Color::Black => ColorChoice::Black,
            };
            (Mode::Play, Some(human))
        }
        None => {
            settings.opponent = query.apply(settings.opponent, None, false);
            settings.white = query.apply(settings.white, Some(Color::White), false);
            settings.black = query.apply(settings.black, Some(Color::Black), false);
            let human = match mode {
                Mode::Play => side_to_move,
                Mode::Watch => None,
            };
            // The top bar shows who the human plays.
            match human {
                Some(Color::White) => settings.color = ColorChoice::White,
                Some(Color::Black) => settings.color = ColorChoice::Black,
                None => {}
            }
            (mode, human)
        }
    };
    Ok(Launch {
        mode,
        settings,
        start,
        human,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::GameState;

    const FEN: &str = "r1bqkbnr/pppp1ppp/2n5/4p3/4P3/5N2/PPPP1PPP/RNBQKB1R w KQkq - 2 3";

    fn ab(level: u8) -> Opponent {
        Opponent {
            engine: EngineSpec::ALPHABETA,
            level,
        }
    }

    /// A query that must parse without errors.
    fn query(s: &str) -> Query {
        let (q, errors) = parse_query(s);
        assert!(errors.is_empty(), "{s}: {errors:?}");
        q
    }

    /// The errors of a query, joined.
    fn query_err(s: &str) -> String {
        let errors = parse_query(s).1;
        assert!(!errors.is_empty(), "{s}: no error");
        errors.join("; ")
    }

    fn defaults() -> Settings {
        Settings {
            color: ColorChoice::White,
            opponent: ab(3),
            white: ab(2),
            black: ab(3),
        }
    }

    #[test]
    fn compression_round_trip() {
        let pgn = "[Event \"Casual game\"]\n\n1. e4 e5 2. Nf3 Nc6 3. Bb5 a6 *\n";
        let data = compress(pgn);
        assert!(
            data.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'),
            "{data}"
        );
        assert_eq!(decompress(&data).unwrap(), pgn);
        assert!(decompress("").is_err(), "no DEFLATE stream");
        assert!(decompress("!!!").unwrap_err().contains("base64url"));
        assert!(decompress("AAAA").is_err(), "not DEFLATE data");
        // A long game compresses well.
        let long = "1. e4 e5 2. Nf3 Nc6 ".repeat(100);
        assert!(compress(&long).len() < long.len() / 4);
    }

    #[test]
    fn decompression_is_bounded() {
        let big = "a".repeat(MAX_PGN_BYTES + 1);
        assert!(decompress(&compress(&big)).is_err());
    }

    #[test]
    fn fen_fragment_variants() {
        let expected = Game::from_fen(FEN).unwrap();
        for hash in [
            fen_fragment(FEN),
            format!("#fen={}", FEN.replace(' ', "%20")),
            format!("fen={}", FEN.replace(' ', "+")),
            format!("#fen={FEN}"),
            format!("#fen={}", FEN.replace('/', "%2F").replace(' ', "%20")),
        ] {
            let Some(Start::Fen(g)) = parse_fragment(&hash).unwrap() else {
                panic!("{hash}: not a FEN start");
            };
            assert_eq!(g.position(), expected.position(), "{hash}");
        }
        assert_eq!(fen_fragment(FEN).matches(' ').count(), 0);
        assert!(parse_fragment("").unwrap().is_none());
        assert!(parse_fragment("#").unwrap().is_none());
    }

    #[test]
    fn bad_fragments_are_errors_not_panics() {
        let e = parse_fragment("#fen=not_a_fen").unwrap_err();
        assert!(e.starts_with("invalid FEN in the link: "), "{e}");
        let e = parse_fragment("#fen=%FF%FE").unwrap_err();
        assert!(e.contains("UTF-8"), "{e}");
        let e = parse_fragment("#pgn=garbage!").unwrap_err();
        assert!(e.starts_with("invalid PGN in the link: "), "{e}");
        let e = parse_fragment(&pgn_fragment("1. e4 Ke7 Ke2 Qxe1")).unwrap_err();
        assert!(e.starts_with("invalid PGN in the link: "), "{e}");
        let e = parse_fragment("#board=1").unwrap_err();
        assert!(e.contains("#board"), "{e}");
    }

    #[test]
    fn pgn_fragment_round_trip_keeps_setup() {
        let mut game = Game::from_fen(FEN).unwrap();
        game.push_san("Bb5").unwrap();
        game.push_san("a6").unwrap();
        let pgn = game.to_pgn();
        assert!(pgn.contains("[SetUp \"1\"]"));
        let Some(Start::Pgn(g)) = parse_fragment(&pgn_fragment(&pgn)).unwrap() else {
            panic!("not a PGN start");
        };
        assert_eq!(g.ply_count(), 2);
        assert_eq!(g.start_position(), game.start_position());
        assert_eq!(g.position(), game.position());
    }

    #[test]
    fn query_parsing() {
        let q = query("?white=human&black=alphabeta&personality=aggressive&level=5");
        let players = q.players(3).unwrap().unwrap();
        assert_eq!(players[0], Player::Human);
        assert_eq!(
            players[1],
            Player::Engine(Opponent {
                engine: EngineSpec::AlphaBeta(&personality::AGGRESSIVE),
                level: 5
            })
        );
        // An explicit personality wins; per-side levels override `level`.
        let q = query(
            "white=mcts:positional&black=alphabeta&personality=materialist&level=4&black_level=7&utm=x",
        );
        let players = q.players(3).unwrap().unwrap();
        assert_eq!(
            players,
            [
                Player::Engine(Opponent {
                    engine: EngineSpec::Mcts(&personality::POSITIONAL),
                    level: 4
                }),
                Player::Engine(Opponent {
                    engine: EngineSpec::AlphaBeta(&personality::MATERIALIST),
                    level: 7
                }),
            ]
        );
        // A side left out is the human; random ignores the personality.
        let q = query("black=random&personality=aggressive");
        assert_eq!(
            q.players(3).unwrap().unwrap(),
            [
                Player::Human,
                Player::Engine(Opponent {
                    engine: EngineSpec::Random,
                    level: 3
                })
            ]
        );
        // Percent-encoded values and empty queries.
        let q = query("white=mcts%3Aaggressive");
        assert!(q.players(1).unwrap().is_some());
        assert!(query("").is_empty());
        assert!(query("?").players(3).unwrap().is_none());
        assert!(query("?foo=bar").is_empty());
    }

    #[test]
    fn query_errors() {
        let e = query_err("white=stockfish");
        assert!(e.contains("unknown engine 'stockfish'"), "{e}");
        let e = query_err("black=alphabeta:wild");
        assert!(e.contains("unknown personality 'wild'"), "{e}");
        let e = query_err("personality=wild");
        assert!(e.contains("available: balanced"), "{e}");
        for bad in ["level=0", "level=11", "level=x", "white_level=-1"] {
            assert!(query_err(bad).contains("not a level"), "{bad}");
        }
        for humans in ["white=human&black=human", "white=human", "black=human"] {
            let q = query(humans);
            assert_eq!(q.players(3).unwrap_err(), HUMAN_VS_HUMAN, "{humans}");
            assert_eq!(
                launch(Mode::Play, defaults(), &q, None).unwrap_err(),
                HUMAN_VS_HUMAN
            );
        }
    }

    #[test]
    fn query_errors_keep_the_parts_that_parsed() {
        let (q, errors) = parse_query("white=human&black=mcts&level=0&personality=wild");
        assert_eq!(errors.len(), 2, "{errors:?}");
        assert!(errors[0].starts_with("level: "), "{errors:?}");
        assert!(errors[1].starts_with("personality: "), "{errors:?}");
        let players = q.players(3).unwrap().unwrap();
        assert_eq!(players[0], Player::Human);
        assert_eq!(
            players[1],
            Player::Engine(Opponent {
                engine: EngineSpec::MCTS,
                level: 3
            })
        );
        // Every message names its parameter.
        assert_eq!(query_err("white=%E2%28"), "white: not UTF-8 text");
        // Only unknown parameters (tracking tags): nothing to apply.
        let (q, errors) = parse_query("fbclid=abc123&utm_source=x");
        assert!(q.is_empty() && errors.is_empty());
    }

    #[test]
    fn long_linked_games_are_refused_quickly() {
        // A tiny link to a huge repetitive game.
        let pgn = "Nf3 Nf6 Ng1 Ng8 ".repeat(25_000);
        let hash = pgn_fragment(&pgn);
        assert!(hash.len() < 2000, "{}", hash.len());
        let start = std::time::Instant::now();
        let e = parse_fragment(&hash).unwrap_err();
        assert!(e.contains("too long (100000 plies, max 2000)"), "{e}");
        assert!(start.elapsed() < std::time::Duration::from_secs(2));
        // At the cap it loads, in linear time.
        let pgn = "Nf3 Nf6 Ng1 Ng8 ".repeat(MAX_PLIES / 4);
        let Some(Start::Pgn(g)) = parse_fragment(&pgn_fragment(&pgn)).unwrap() else {
            panic!("not a PGN start");
        };
        let start = std::time::Instant::now();
        let s = GameState::new(Color::White, ab(3), 1).with_game(g);
        assert_eq!(s.game().ply_count(), MAX_PLIES);
        assert!(start.elapsed() < std::time::Duration::from_secs(1));
    }

    #[test]
    fn query_round_trip() {
        let agg = Opponent {
            engine: EngineSpec::AlphaBeta(&personality::AGGRESSIVE),
            level: 5,
        };
        let mcts = Opponent {
            engine: EngineSpec::MCTS,
            level: 2,
        };
        let random = Opponent {
            engine: EngineSpec::Random,
            level: 1,
        };
        for players in [
            [Player::Human, Player::Engine(agg)],
            [Player::Engine(mcts), Player::Human],
            [Player::Engine(mcts), Player::Engine(agg)],
            [Player::Engine(agg), Player::Engine(agg)],
            [Player::Engine(random), Player::Engine(agg)],
            [Player::Human, Player::Engine(random)],
        ] {
            let q = query_for(players);
            let back = query(&q).players(1).unwrap().unwrap();
            assert_eq!(back, players, "{q}");
        }
        assert_eq!(
            query_for([Player::Human, Player::Engine(agg)]),
            "white=human&black=alphabeta:aggressive&level=5"
        );
        assert_eq!(
            query_for([Player::Engine(mcts), Player::Engine(agg)]),
            "white=mcts&black=alphabeta:aggressive&white_level=2&black_level=5"
        );
    }

    #[test]
    fn share_link_shapes() {
        let players = [Player::Human, Player::Engine(ab(5))];
        let base = "https://example.org/chess/";
        let empty = Game::new();
        assert_eq!(
            share_link(base, players, &empty, ""),
            "https://example.org/chess/?white=human&black=alphabeta&level=5"
        );
        let from_fen = Game::from_fen(FEN).unwrap();
        let link = share_link(base, players, &from_fen, "");
        assert!(link.ends_with(&fen_fragment(FEN)), "{link}");

        // A game in progress: the link opens it again with its players.
        let mut s = GameState::new(Color::White, ab(5), 1).with_game(Game::from_fen(FEN).unwrap());
        assert!(s.press("f1".parse().unwrap()) != crate::model::Action::None);
        s.press("b5".parse().unwrap());
        let pgn = s.pgn_with("2026.12.07", false);
        let link = share_link(base, s.players(), s.game(), &pgn);
        let (search, hash) = link.strip_prefix(base).unwrap().split_once('#').unwrap();
        let q = query(search);
        let start = parse_fragment(hash).unwrap();
        let l = launch(Mode::Watch, defaults(), &q, start).unwrap();
        assert_eq!(l.mode, Mode::Play);
        assert_eq!(l.human, Some(Color::White));
        assert_eq!(l.settings.opponent, ab(5));
        let game = l.start.unwrap().into_game();
        assert_eq!(game.ply_count(), 1);
        assert_eq!(game.position(), s.game().position());
    }

    #[test]
    fn launch_rules() {
        let none = Query::default();
        // A FEN in Play mode: the human plays the side to move.
        let black_to_move = "4k3/8/8/8/8/8/8/4K2R b K - 0 1";
        let start = parse_fragment(&fen_fragment(black_to_move)).unwrap();
        let l = launch(Mode::Play, defaults(), &none, start).unwrap();
        assert_eq!((l.mode, l.human), (Mode::Play, Some(Color::Black)));
        assert_eq!(
            l.settings,
            Settings {
                color: ColorChoice::Black,
                ..defaults()
            },
            "the top bar shows the human's color"
        );
        // ... in Watch mode the current engines play it.
        let start = parse_fragment(&fen_fragment(black_to_move)).unwrap();
        let l = launch(Mode::Watch, defaults(), &none, start).unwrap();
        assert_eq!((l.mode, l.human), (Mode::Watch, None));
        // ... and the query's sides win.
        let q = query("white=human&black=mcts");
        let start = parse_fragment(&fen_fragment(black_to_move)).unwrap();
        let l = launch(Mode::Watch, defaults(), &q, start).unwrap();
        assert_eq!((l.mode, l.human), (Mode::Play, Some(Color::White)));
        assert_eq!(l.settings.color, ColorChoice::White);
        assert_eq!(l.settings.opponent.engine, EngineSpec::MCTS);
        assert_eq!(l.settings.opponent.level, 3, "the current level");
        // Two engines: Watch.
        let q = query("white=mcts&black=alphabeta:aggressive");
        let l = launch(Mode::Play, defaults(), &q, None).unwrap();
        assert_eq!(l.mode, Mode::Watch);
        assert_eq!(l.settings.white.engine, EngineSpec::MCTS);
        assert_eq!(
            l.settings.black.engine,
            EngineSpec::AlphaBeta(&personality::AGGRESSIVE)
        );
        // Only personality and level: the current engines change.
        let q = query("personality=positional&level=8");
        let l = launch(Mode::Play, defaults(), &q, None).unwrap();
        assert_eq!(l.mode, Mode::Play);
        assert_eq!(l.human, None);
        for o in [l.settings.opponent, l.settings.white, l.settings.black] {
            assert_eq!(o.engine, EngineSpec::AlphaBeta(&personality::POSITIONAL));
            assert_eq!(o.level, 8);
        }
    }

    #[test]
    fn launch_uses_the_players_in_a_pgn_without_query() {
        let mcts = Opponent {
            engine: EngineSpec::Mcts(&personality::AGGRESSIVE),
            level: 4,
        };
        let mut s = GameState::watch(mcts, ab(6), 1);
        let mut g = Game::new();
        g.push_san("e4").unwrap();
        s = s.with_game(g);
        let start = parse_fragment(&pgn_fragment(&s.pgn_with("2026.12.07", false))).unwrap();
        let l = launch(Mode::Play, defaults(), &Query::default(), start).unwrap();
        assert_eq!(l.mode, Mode::Watch);
        assert_eq!((l.settings.white, l.settings.black), (mcts, ab(6)));
        // A PGN from elsewhere: the current mode; the human plays on.
        let start = parse_fragment(&pgn_fragment("[White \"Carlsen\"]\n\n1. e4 *")).unwrap();
        let l = launch(Mode::Play, defaults(), &Query::default(), start).unwrap();
        assert_eq!((l.mode, l.human), (Mode::Play, Some(Color::Black)));
    }
}
