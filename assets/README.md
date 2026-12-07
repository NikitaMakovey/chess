# Assets

## `pieces/` — Explainable Chess piece set

An original chess piece set drawn for this project (MIT, see
[`pieces/LICENSE`](pieces/LICENSE)). It does not reproduce any existing set.

Files are named `<color><piece>.svg`: color `w`/`b`, piece `K Q R B N P`
(e.g. `wN.svg` is the white knight). Every file is a standalone SVG with
`viewBox="0 0 45 45"`, no scripts, fonts, external references or raster
images, and under 1.5 KB.

### Style

Flat, geometric shapes (circles, rounded rectangles and a few simple paths)
standing on a shared rounded base, with a uniform 1.5-unit stroke and round
joins/caps.

- White: off-white fill (`#f6f3ec`) with a dark outline (`#23232a`).
- Black: dark fill (`#2d2d35`) with a dark outer contour (`#16161b`), a
  thin grey rim (`#6a6876`) that keeps the parts separated, and light
  inner details (`#e9e5dc`), so they read on light and dark squares.

Piece identities: king has a cross over a domed body, queen has a
three-ball crown of points, rook has crenellations, bishop has a mitre with a
diagonal slit, knight is a horse head facing left with an eye, nostril and mane
line, and the pawn has a round head on a collar.
