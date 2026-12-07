//! Zobrist hashing keys.
//!
//! All keys are generated at compile time from a fixed-seed SplitMix64
//! generator, so hashes are identical across runs, platforms and builds
//! (native and wasm). A position's hash is the XOR of:
//!
//! * one key per (color, piece kind, square) for each piece on the board,
//! * [`side_key`] if black is to move,
//! * [`castling_key`] of the current castling rights,
//! * [`en_passant_key`] of the en-passant file, **only** if the side to move
//!   has a *legal* en-passant capture (a pawn that attacks the square, is not
//!   pinned, does not expose its king along the rank when both pawns vanish,
//!   and resolves any check). Positions that differ only by an unusable
//!   en-passant square therefore hash equal, matching the FIDE definition of
//!   a repeated position (Art. 9.2.3: same pieces, same side to move, same
//!   possible moves).

use crate::types::{CastlingRights, Color, PieceKind, Square};

const fn splitmix64(state: u64) -> (u64, u64) {
    let state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    (state, z ^ (z >> 31))
}

struct Keys {
    pieces: [[[u64; 64]; 6]; 2],
    castling: [u64; 16],
    ep_file: [u64; 8],
    side: u64,
}

const KEYS: Keys = {
    let mut state = 0x00C0_FFEE_D15E_A5E5u64;
    let mut pieces = [[[0u64; 64]; 6]; 2];
    let mut c = 0;
    while c < 2 {
        let mut k = 0;
        while k < 6 {
            let mut s = 0;
            while s < 64 {
                let (ns, v) = splitmix64(state);
                state = ns;
                pieces[c][k][s] = v;
                s += 1;
            }
            k += 1;
        }
        c += 1;
    }
    let mut base = [0u64; 4];
    let mut i = 0;
    while i < 4 {
        let (ns, v) = splitmix64(state);
        state = ns;
        base[i] = v;
        i += 1;
    }
    // Key for a set of rights = XOR of the keys of its individual rights.
    let mut castling = [0u64; 16];
    let mut bits = 0;
    while bits < 16 {
        let mut b = 0;
        while b < 4 {
            if bits & (1 << b) != 0 {
                castling[bits] ^= base[b];
            }
            b += 1;
        }
        bits += 1;
    }
    let mut ep_file = [0u64; 8];
    let mut f = 0;
    while f < 8 {
        let (ns, v) = splitmix64(state);
        state = ns;
        ep_file[f] = v;
        f += 1;
    }
    let (_, side) = splitmix64(state);
    Keys {
        pieces,
        castling,
        ep_file,
        side,
    }
};

/// Key for a piece of `color` and `kind` standing on `sq`.
#[inline]
pub const fn piece_key(color: Color, kind: PieceKind, sq: Square) -> u64 {
    KEYS.pieces[color.index()][kind.index()][sq.index()]
}

/// Key for a castling-rights set.
#[inline]
pub const fn castling_key(rights: CastlingRights) -> u64 {
    KEYS.castling[(rights.bits() & 15) as usize]
}

/// Key for an en-passant square's file (only hashed when a capture is possible).
#[inline]
pub const fn en_passant_key(sq: Square) -> u64 {
    KEYS.ep_file[sq.file() as usize]
}

/// Key XORed in when black is to move.
#[inline]
pub const fn side_key() -> u64 {
    KEYS.side
}
