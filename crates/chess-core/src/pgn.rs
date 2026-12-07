//! PGN (Portable Game Notation) export and import.
//!
//! # Export ([`export`])
//! Tags come first (the Seven Tag Roster in standard order, then the other
//! tags in stored order, plus `SetUp "1"` / `FEN` when the game does not
//! start from the standard position), then a blank line and the movetext:
//! move numbers (`12... e5` when Black moves first or after a comment), SAN
//! moves, comments as `{ ... }` and the result token. Movetext lines are
//! wrapped at 80 columns (a single word longer than that, which can only
//! come from a comment, is kept intact on its own line). Comment whitespace is
//! collapsed to single spaces, `}` is removed from comment text and empty
//! comments are omitted; tag values have `\` and `"` escaped and control
//! characters replaced by spaces.
//!
//! # Import ([`parse_pgn`], [`parse_pgn_multi`])
//! Handles a byte-order mark, CRLF line endings, `%` escape lines, tag
//! strings with `\"` / `\\` escapes, multi-line `{ }` comments, `;`
//! rest-of-line comments, move numbers (`1.`, `1...`, `12...`), annotation
//! glyphs (`!`, `?!`, ...), and the result tokens `1-0`, `0-1`, `1/2-1/2`,
//! `*`. SAN is parsed leniently (see [`crate::san::parse_san`]).
//!
//! v1 limitations (by design): recursive annotation variations `( ... )`,
//! possibly nested, are **skipped** together with any comments/NAGs inside;
//! NAGs (`$1`) are skipped. A comment before the first move becomes the game
//! comment; several comments after one move are joined with a space. A game
//! without a result token is accepted; when present, the token overrides the
//! `Result` tag. Recorded moves are replayed as written even past an
//! automatic draw (threefold, 50 moves), since over-the-board games may
//! continue when no claim was made.
//!
//! Round trip: `export(&parse_pgn(&export(g))?) == export(g)`.

use core::fmt;

use crate::fen::FenError;
use crate::game::{Game, SEVEN_TAG_ROSTER};
use crate::position::Position;
use crate::san::{SanError, parse_san, to_san};
use crate::types::Color;
use crate::uci::quote;

/// Maximum movetext line length produced by [`export`].
pub const MAX_LINE_LEN: usize = 80;

/// PGN import error. Line numbers are 1-based.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum PgnError {
    /// The input contains no game.
    NoGame,
    /// A `{` comment is never closed.
    UnterminatedComment {
        /// Line of the opening brace.
        line: usize,
    },
    /// A tag string is not closed before the end of its line.
    UnterminatedString {
        /// Line of the opening quote.
        line: usize,
    },
    /// A tag pair is malformed or not closed with `]`.
    MalformedTag {
        /// Line where the problem was found.
        line: usize,
    },
    /// A `(` variation is never closed.
    UnterminatedVariation {
        /// Line of the outermost unclosed `(`.
        line: usize,
    },
    /// A `)` without matching `(`.
    UnmatchedParen {
        /// Line of the `)`.
        line: usize,
    },
    /// A token that does not belong in movetext.
    UnexpectedToken {
        /// The token (truncated).
        token: String,
        /// Its line.
        line: usize,
    },
    /// The `FEN` tag could not be parsed.
    BadFen {
        /// The tag value (truncated).
        fen: String,
        /// Why it failed.
        error: FenError,
    },
    /// A move could not be played.
    IllegalMove {
        /// 1-based ply number of the move in the game.
        ply: usize,
        /// The move text as written (truncated).
        token: String,
        /// Its line.
        line: usize,
        /// Why it failed (illegal, ambiguous, malformed).
        error: SanError,
    },
}

impl fmt::Display for PgnError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PgnError::NoGame => f.write_str("no game found"),
            PgnError::UnterminatedComment { line } => {
                write!(f, "unterminated comment starting at line {line}")
            }
            PgnError::UnterminatedString { line } => {
                write!(f, "unterminated string at line {line}")
            }
            PgnError::MalformedTag { line } => write!(f, "malformed tag at line {line}"),
            PgnError::UnterminatedVariation { line } => {
                write!(f, "unterminated variation starting at line {line}")
            }
            PgnError::UnmatchedParen { line } => write!(f, "unmatched ')' at line {line}"),
            PgnError::UnexpectedToken { token, line } => {
                write!(f, "unexpected token '{token}' at line {line}")
            }
            PgnError::BadFen { fen, error } => write!(f, "invalid FEN tag '{fen}': {error}"),
            PgnError::IllegalMove {
                ply,
                token,
                line,
                error,
            } => {
                let kind = match error {
                    SanError::AmbiguousMove(_) => "ambiguous move",
                    SanError::InvalidSyntax(_) => "invalid move",
                    _ => "illegal move",
                };
                write!(f, "{kind} '{token}' at ply {ply} (line {line})")
            }
        }
    }
}

impl std::error::Error for PgnError {}

// ---------------------------------------------------------------- export

fn escape_tag_value(v: &str) -> String {
    let mut out = String::with_capacity(v.len());
    for c in v.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            c if c.is_control() => out.push(' '),
            c => out.push(c),
        }
    }
    out
}

/// Words of a comment as exported: whitespace collapsed, `}` removed.
fn comment_words(text: &str) -> Vec<String> {
    text.split_whitespace()
        .map(|w| w.replace('}', ""))
        .filter(|w| !w.is_empty())
        .collect()
}

fn push_comment(atoms: &mut Vec<String>, text: Option<&str>) -> bool {
    let words = comment_words(text.unwrap_or(""));
    let n = words.len();
    if n == 0 {
        return false;
    }
    for (i, w) in words.into_iter().enumerate() {
        let mut a = String::with_capacity(w.len() + 2);
        if i == 0 {
            a.push('{');
        }
        a.push_str(&w);
        if i + 1 == n {
            a.push('}');
        }
        atoms.push(a);
    }
    true
}

/// Exports `game` as PGN text (ending with a newline). See the
/// [module docs](self) for the format.
pub fn export(game: &Game) -> String {
    let result = game.result_token();
    let mut out = String::new();

    let write_tag = |out: &mut String, name: &str, value: &str| {
        out.push('[');
        out.push_str(name);
        out.push_str(" \"");
        out.push_str(&escape_tag_value(value));
        out.push_str("\"]\n");
    };
    for name in SEVEN_TAG_ROSTER {
        let value = match name {
            "Result" => result,
            "Date" => game.tag(name).unwrap_or("????.??.??"),
            _ => game.tag(name).unwrap_or("?"),
        };
        write_tag(&mut out, name, value);
    }
    if !game.starts_from_startpos() {
        write_tag(&mut out, "SetUp", "1");
        write_tag(&mut out, "FEN", &game.start_position().to_fen());
    }
    for (name, value) in game.tags() {
        if !SEVEN_TAG_ROSTER.contains(&name.as_str()) && name != "SetUp" && name != "FEN" {
            write_tag(&mut out, name, value);
        }
    }
    out.push('\n');

    let mut atoms: Vec<String> = Vec::new();
    let mut need_number = push_comment(&mut atoms, game.game_comment());
    let mut pos = *game.start_position();
    for (i, gm) in game.moves().iter().enumerate() {
        let n = pos.fullmove_number();
        if pos.side_to_move() == Color::White {
            atoms.push(format!("{n}."));
        } else if i == 0 || need_number {
            atoms.push(format!("{n}..."));
        }
        atoms.push(to_san(&pos, gm.mv));
        pos.make_move(gm.mv);
        need_number = push_comment(&mut atoms, gm.comment.as_deref());
    }
    atoms.push(result.to_owned());

    let mut line_len = 0;
    for a in atoms {
        let len = a.chars().count();
        if line_len > 0 && line_len + 1 + len > MAX_LINE_LEN {
            out.push('\n');
            line_len = 0;
        }
        if line_len > 0 {
            out.push(' ');
            line_len += 1;
        }
        out.push_str(&a);
        line_len += len;
    }
    out.push('\n');
    out
}

// ---------------------------------------------------------------- lexer

#[derive(Clone, Debug, PartialEq, Eq)]
enum Tok {
    LBracket,
    RBracket,
    LParen,
    RParen,
    Period,
    Str(String),
    Symbol(String),
    Comment(String),
    Nag,
    Unknown(char),
    Error(PgnError),
}

fn is_symbol_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || "_+#=:-/".contains(c)
}

fn is_result(s: &str) -> bool {
    matches!(s, "1-0" | "0-1" | "1/2-1/2" | "*")
}

/// Splits input into `(token, line)` pairs. Never fails: lexical errors are
/// emitted as [`Tok::Error`] and lexing resumes.
fn lex(input: &str) -> Vec<(Tok, usize)> {
    let input = input.strip_prefix('\u{feff}').unwrap_or(input);
    let chars: Vec<char> = input.chars().collect();
    let mut toks = Vec::new();
    let mut i = 0;
    let mut line = 1;
    let mut line_start = true;
    while i < chars.len() {
        let c = chars[i];
        if c == '\n' {
            line += 1;
            line_start = true;
            i += 1;
            continue;
        }
        let at_line_start = line_start;
        line_start = false;
        match c {
            '%' if at_line_start => {
                while i < chars.len() && chars[i] != '\n' {
                    i += 1;
                }
            }
            ';' => {
                while i < chars.len() && chars[i] != '\n' {
                    i += 1;
                }
            }
            c if c.is_whitespace() => i += 1,
            '{' => {
                let start_line = line;
                let mut text = String::new();
                i += 1;
                loop {
                    match chars.get(i) {
                        None => {
                            toks.push((
                                Tok::Error(PgnError::UnterminatedComment { line: start_line }),
                                start_line,
                            ));
                            break;
                        }
                        Some('}') => {
                            i += 1;
                            toks.push((Tok::Comment(text), start_line));
                            break;
                        }
                        Some(&ch) => {
                            if ch == '\n' {
                                line += 1;
                            }
                            text.push(ch);
                            i += 1;
                        }
                    }
                }
            }
            '"' => {
                let mut text = String::new();
                i += 1;
                loop {
                    match chars.get(i) {
                        None | Some('\n') => {
                            toks.push((Tok::Error(PgnError::UnterminatedString { line }), line));
                            break;
                        }
                        Some('"') => {
                            i += 1;
                            toks.push((Tok::Str(text), line));
                            break;
                        }
                        Some('\\') if matches!(chars.get(i + 1), Some('"' | '\\')) => {
                            if let Some(&e) = chars.get(i + 1) {
                                text.push(e);
                            }
                            i += 2;
                        }
                        Some(&ch) => {
                            text.push(ch);
                            i += 1;
                        }
                    }
                }
            }
            '[' | ']' | '(' | ')' | '.' => {
                let t = match c {
                    '[' => Tok::LBracket,
                    ']' => Tok::RBracket,
                    '(' => Tok::LParen,
                    ')' => Tok::RParen,
                    _ => Tok::Period,
                };
                toks.push((t, line));
                i += 1;
            }
            '$' => {
                i += 1;
                while chars.get(i).is_some_and(char::is_ascii_digit) {
                    i += 1;
                }
                toks.push((Tok::Nag, line));
            }
            '!' | '?' => {
                while matches!(chars.get(i), Some('!' | '?')) {
                    i += 1;
                }
                toks.push((Tok::Nag, line));
            }
            '<' | '>' => i += 1, // reserved for future expansion
            c if c.is_ascii_alphanumeric() || c == '*' => {
                let mut s = String::new();
                if c == '*' {
                    s.push('*');
                    i += 1;
                } else {
                    while let Some(&ch) = chars.get(i) {
                        if !is_symbol_char(ch) {
                            break;
                        }
                        s.push(ch);
                        i += 1;
                    }
                }
                toks.push((Tok::Symbol(s), line));
            }
            other => {
                toks.push((Tok::Unknown(other), line));
                i += 1;
            }
        }
    }
    toks
}

/// Splits the token stream into per-game chunks: a game ends after a result
/// token outside variations, or when a tag section starts after movetext.
fn split_games(toks: Vec<(Tok, usize)>) -> Vec<Vec<(Tok, usize)>> {
    let mut games = Vec::new();
    let mut cur: Vec<(Tok, usize)> = Vec::new();
    let mut seen_movetext = false;
    let mut in_tag = false;
    let mut depth = 0usize;
    let flush = |cur: &mut Vec<(Tok, usize)>, games: &mut Vec<Vec<(Tok, usize)>>| {
        let only_comments = cur.iter().all(|(t, _)| matches!(t, Tok::Comment(_)));
        if !only_comments {
            games.push(core::mem::take(cur));
        }
        cur.clear();
    };
    for (tok, line) in toks {
        match &tok {
            Tok::LBracket => {
                if seen_movetext || in_tag {
                    flush(&mut cur, &mut games);
                    seen_movetext = false;
                    depth = 0;
                }
                in_tag = true;
            }
            Tok::RBracket => in_tag = false,
            _ if in_tag => {}
            Tok::LParen => {
                depth += 1;
                seen_movetext = true;
            }
            Tok::RParen => {
                depth = depth.saturating_sub(1);
                seen_movetext = true;
            }
            _ => seen_movetext = true,
        }
        let ends = depth == 0 && !in_tag && matches!(&tok, Tok::Symbol(s) if is_result(s));
        cur.push((tok, line));
        if ends {
            flush(&mut cur, &mut games);
            seen_movetext = false;
        }
    }
    flush(&mut cur, &mut games);
    games
}

fn normalize_comment(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn append_comment(slot: &mut Option<String>, text: &str) {
    let text = normalize_comment(text);
    if text.is_empty() {
        return;
    }
    match slot {
        Some(s) => {
            s.push(' ');
            s.push_str(&text);
        }
        None => *slot = Some(text),
    }
}

fn parse_game(toks: Vec<(Tok, usize)>) -> Result<Game, PgnError> {
    let mut it = toks.into_iter().peekable();
    let mut tags: Vec<(String, String)> = Vec::new();

    // Tag section.
    while let Some((Tok::LBracket, line)) = it.peek() {
        let line = *line;
        it.next();
        let name = match it.next() {
            Some((Tok::Symbol(s), _)) => s,
            Some((Tok::Error(e), _)) => return Err(e),
            _ => return Err(PgnError::MalformedTag { line }),
        };
        let value = match it.next() {
            Some((Tok::Str(s), _)) => s,
            Some((Tok::Error(e), _)) => return Err(e),
            _ => return Err(PgnError::MalformedTag { line }),
        };
        match it.next() {
            Some((Tok::RBracket, _)) => {}
            Some((Tok::Error(e), _)) => return Err(e),
            _ => return Err(PgnError::MalformedTag { line }),
        }
        tags.push((name, value));
    }

    let start = match tags.iter().find(|(n, _)| n == "FEN") {
        Some((_, fen)) => Position::from_fen(fen).map_err(|error| PgnError::BadFen {
            fen: quote(fen),
            error,
        })?,
        None => Position::startpos(),
    };
    let mut game = Game::from_position(start);
    for (name, value) in &tags {
        // Tag names come from the lexer's symbol rule; names with
        // characters outside [A-Za-z0-9_] are dropped.
        let _ = game.set_tag(name, value);
    }

    let mut depth = 0usize;
    let mut variation_line = 0;
    let mut game_comment: Option<String> = None;
    let mut saw_anything = !tags.is_empty();
    for (tok, line) in it {
        match tok {
            Tok::Error(e) => return Err(e),
            Tok::LParen => {
                if depth == 0 {
                    variation_line = line;
                }
                depth += 1;
            }
            Tok::RParen => {
                if depth == 0 {
                    return Err(PgnError::UnmatchedParen { line });
                }
                depth -= 1;
            }
            _ if depth > 0 => {}
            Tok::Period | Tok::Nag => {}
            Tok::Comment(text) => {
                let ply = game.ply_count();
                if ply == 0 {
                    append_comment(&mut game_comment, &text);
                } else {
                    let mut c = game.comment(ply - 1).map(str::to_owned);
                    append_comment(&mut c, &text);
                    let _ = game.set_comment(ply - 1, c);
                }
            }
            Tok::Symbol(s) if is_result(&s) => {
                let _ = game.set_tag("Result", &s);
                saw_anything = true;
            }
            Tok::Symbol(s) if s.bytes().all(|b| b.is_ascii_digit()) => {}
            Tok::Symbol(s) => {
                saw_anything = true;
                let ply = game.ply_count() + 1;
                let err = |error| PgnError::IllegalMove {
                    ply,
                    token: quote(&s),
                    line,
                    error,
                };
                let m = parse_san(game.position(), &s).map_err(err)?;
                if game.push_unchecked_end(m).is_err() {
                    return Err(err(SanError::IllegalMove(quote(&s))));
                }
            }
            Tok::Unknown(c) => {
                return Err(PgnError::UnexpectedToken {
                    token: c.to_string(),
                    line,
                });
            }
            Tok::Str(s) => {
                return Err(PgnError::UnexpectedToken {
                    token: format!("\"{}\"", quote(&s)),
                    line,
                });
            }
            Tok::LBracket | Tok::RBracket => {
                return Err(PgnError::MalformedTag { line });
            }
        }
    }
    if depth > 0 {
        return Err(PgnError::UnterminatedVariation {
            line: variation_line,
        });
    }
    if !saw_anything && game_comment.is_none() {
        return Err(PgnError::NoGame);
    }
    game.set_game_comment(game_comment);
    Ok(game)
}

/// Parses every game in `input` (a PGN file). Each game is parsed
/// independently, so one broken game does not prevent reading the others.
/// Never panics.
pub fn parse_pgn_multi(input: &str) -> Vec<Result<Game, PgnError>> {
    split_games(lex(input))
        .into_iter()
        .map(parse_game)
        .collect()
}

/// Parses the first game in `input` (any further games are ignored).
/// Returns [`PgnError::NoGame`] if there is none.
pub fn parse_pgn(input: &str) -> Result<Game, PgnError> {
    match split_games(lex(input)).into_iter().next() {
        Some(toks) => parse_game(toks),
        None => Err(PgnError::NoGame),
    }
}

impl Game {
    /// Exports the game as PGN; see [`export`].
    pub fn to_pgn(&self) -> String {
        export(self)
    }

    /// Parses one game from PGN; see [`parse_pgn`].
    pub fn from_pgn(pgn: &str) -> Result<Game, PgnError> {
        parse_pgn(pgn)
    }
}
