# Changed copy of ogeom-bool 0.24.3

From https://crates.io/crates/ogeom-bool, LGPL-2.1-only (COPYING.LESSER). Construct uses this copy
through `[patch.crates-io]` in its workspace's Cargo.toml. Its tests are left out.

One change, on 2026-12-24, in `src/defeature.rs` (`close_wound`): taking a round off the rim of a half
circle, such as the end of a slot, gave the edge back as the other half of that circle, and a body
whose top was 200 mm² instead of 279. Which part of the circle was meant was read from the middle of
the round's corners, and for half a circle that is the circle's centre. It is now read from the middle
of the round itself. Construct's test is `slots_take_their_rounds_along` in
`construct-kernel-ogeom/tests/moving.rs`.
