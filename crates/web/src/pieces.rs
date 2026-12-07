//! The project's own piece set (`assets/pieces`, MIT, see its LICENSE),
//! compiled into the app and served to the SVG board as `data:` URLs, so
//! the board draws without extra requests or a flash of missing pieces.

use std::sync::LazyLock;

use chess_core::{Color, Piece, PieceKind};

/// The SVG source of each piece.
const SOURCES: [(Piece, &str); 12] = {
    use Color::{Black, White};
    use PieceKind::{Bishop, King, Knight, Pawn, Queen, Rook};
    [
        (
            Piece::new(White, Pawn),
            include_str!("../../../assets/pieces/wP.svg"),
        ),
        (
            Piece::new(White, Knight),
            include_str!("../../../assets/pieces/wN.svg"),
        ),
        (
            Piece::new(White, Bishop),
            include_str!("../../../assets/pieces/wB.svg"),
        ),
        (
            Piece::new(White, Rook),
            include_str!("../../../assets/pieces/wR.svg"),
        ),
        (
            Piece::new(White, Queen),
            include_str!("../../../assets/pieces/wQ.svg"),
        ),
        (
            Piece::new(White, King),
            include_str!("../../../assets/pieces/wK.svg"),
        ),
        (
            Piece::new(Black, Pawn),
            include_str!("../../../assets/pieces/bP.svg"),
        ),
        (
            Piece::new(Black, Knight),
            include_str!("../../../assets/pieces/bN.svg"),
        ),
        (
            Piece::new(Black, Bishop),
            include_str!("../../../assets/pieces/bB.svg"),
        ),
        (
            Piece::new(Black, Rook),
            include_str!("../../../assets/pieces/bR.svg"),
        ),
        (
            Piece::new(Black, Queen),
            include_str!("../../../assets/pieces/bQ.svg"),
        ),
        (
            Piece::new(Black, King),
            include_str!("../../../assets/pieces/bK.svg"),
        ),
    ]
};

static URLS: LazyLock<Vec<(Piece, String)>> = LazyLock::new(|| {
    SOURCES
        .iter()
        .map(|&(piece, svg)| (piece, data_url(svg)))
        .collect()
});

/// The `data:` URL of `piece`'s image.
pub fn href(piece: Piece) -> &'static str {
    URLS.iter()
        .find(|(p, _)| *p == piece)
        .map_or("", |(_, url)| url.as_str())
}

/// A `data:image/svg+xml` URL for SVG text (percent-encoding only the
/// characters that are unsafe in a URL).
fn data_url(svg: &str) -> String {
    let mut out = String::from("data:image/svg+xml,");
    for c in svg.trim().chars() {
        match c {
            '%' => out.push_str("%25"),
            '#' => out.push_str("%23"),
            '<' => out.push_str("%3C"),
            '>' => out.push_str("%3E"),
            '"' => out.push('\''),
            '\n' | '\r' => out.push(' '),
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_piece_has_an_image() {
        for color in Color::ALL {
            for kind in PieceKind::ALL {
                let url = href(Piece::new(color, kind));
                assert!(url.starts_with("data:image/svg+xml,%3Csvg"), "{url}");
                assert!(!url.contains('#') && !url.contains('"'));
            }
        }
    }
}
