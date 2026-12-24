# Changed copy of ogeom-bool 0.24.3

From https://crates.io/crates/ogeom-bool, LGPL-2.1-only (COPYING.LESSER). Construct uses this copy
through `[patch.crates-io]` in its workspace's Cargo.toml. Its tests are left out.

Four changes, on 2026-12-24, all in `src/defeature.rs`. The first (`close_wound`): taking a round off the rim of a half
circle, such as the end of a slot, gave the edge back as the other half of that circle, and a body
whose top was 200 mm² instead of 279. Which part of the circle was meant was read from the middle of
the round's corners, and for half a circle that is the circle's centre. It is now read from the middle
of the round itself. Construct's test is `slots_take_their_rounds_along` in
`construct-kernel-ogeom/tests/moving.rs`.

The others, for rounds of one radius that meet in a ball (test `rounds_that_meet_in_a_ball_come_off` in
`construct-kernel-ogeom/tests/rounding.rs`):

* `close_wound`: a corner's ball between two level rounds and an upright one that stays touches the level
  face in a point only, so nothing said that the upright round and that face meet: "no recovered edge
  bridges the wound's rim". They get a crease of their own.
* `taller`, used by `close_wound` and `rebuild_interrupted`: a round's cylinder ends where the round does. It
  is made longer as far as the wound goes, and the rebuilt face's as far as its edges.
* `survivor`: an edge that lost its corner at both ends was lengthened at one of them only.
