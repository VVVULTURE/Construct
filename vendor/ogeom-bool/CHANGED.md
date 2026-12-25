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

A fifth, in `src/rebuild.rs` (`nest_shells`): whether a shell lies in another, as a hollow does in its body, was
only asked where its box lies in the other's. A box may be drawn larger than what is in it, for the end of a cone by
several millimetres; the hollow was then handed back as a body of its own beside the full one, and its volume added
instead of taken off. Now a corner outside the other's box settles it, not the box. The test is
`a_hollow_stays_a_hollow_where_its_box_is_drawn_too_large` in `construct-kernel-ogeom/tests/moved.rs`.

A sixth, in `src/defeature.rs` (`run_to_tip`): the narrow end of a cone taken away left the seam ending where the end
had been, a body 16 % too small with, one way up, nothing said. The cone now runs on to its tip, and a pit with it; one
cut off at a slant is refused. The test is `a_cone_without_its_narrow_end_has_a_tip` in
`construct-kernel-ogeom/tests/cones.rs`.

A seventh, in `src/defeature.rs` (`runs_out`): the end of a round boss, or the bottom of a hole, taken away left its wall
bounded at one end only, and nothing said. Such a removal is refused now. The test is
`a_boss_does_not_lose_its_end` in `construct-kernel-ogeom/tests/moving.rs`.

`runs_out` asks every wall that goes round, a ring and a ball as well. The flat end of a ball taken away made a body of
the wrong size, half the time with nothing said: now the ball closes (`ball_closed`, by the cap that is missing, as
`run_to_tip` does for a cone), and it is refused where the volume does not change by just that cap. The test is
`a_ball_without_its_flat_end_closes` in `construct-kernel-ogeom/tests/moving.rs`.

`remove_faces_own` (`src/defeature.rs`) follows the faces of the second and later features through what the removals before
them did: they are not always untouched, and "a face named for removal is not a face of this solid" was said of faces that
were there. The test is `several_holes_go_as_often_as_one_likes` in `construct-io/tests/recognise.rs`.

Taking faces off (`close_by_extension` in `src/defeature.rs`) does not try a second time to close faces as one where no
two of them are one, which was the first time over again, and does not walk farther than 4000 points along a curve: where
two surfaces only touch, the walk creeps and gets nowhere. A round that is refused after such a try took 159 s, and takes
12 (seed 60556 of `one_step_after_another_holds` in `construct-kernel-ogeom/tests/chains.rs`).

Rounds where two rods cross (`src/rail.rs`, asked in `src/fill.rs`): the band of a round touches its walls along its
borders, off them by what it is fitted to. Where the maker of the band did not say that it touches, the wavering was taken
for tens of crossings, and each was followed: up to two minutes and more for one round. A band that runs out into a wall along
its border is now known by its distance from the wall, which grows with the square of the way from the border. Construct's
test is `a_round_where_two_rods_cross_is_not_taken_for_crossings` in `construct-kernel-ogeom/tests/rounding.rs`.
