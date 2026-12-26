# Changed copy of ogeom-offset 0.24.3

From https://crates.io/crates/ogeom-offset, LGPL-2.1-only (COPYING.LESSER). Construct uses this copy
through `[patch.crates-io]` in its workspace's Cargo.toml. Its tests are left out.

Six changes, on 2026-12-24. The first two are in `src/sheet/guided.rs`.

A loft through closed profiles that follows
guides spreads each guide's pull round the profile by functions that go on smoothly across the
seam (`round_cardinals`). Before, they were those of an open profile, so the skin had a crease along
the first guide and two guides that mirror each other gave a lopsided body: 6.66 mm from the middle
on one side and 5.45 mm on the other where both should be the same. And the pull was
added to weighted points without the weight the profile has there, so round a circle it came out up
to 17 % too strong between the quarters, with creases at them; the blends now carry that weight
(`gordon`). Construct's test of both is
`rails_that_mirror_each_other_make_a_loft_that_does` in construct-model.

Added in `src/sheet/ends.rs` and `src/loft.rs`: `make_loft_surface_with_slopes` and
`make_loft_solid_with_slopes`, a loft with a direction of its own at every point of its first and last
section, so that it can run on from the faces beside them. What was there gives what it gave.
Construct's tests are in `construct-model/tests/lofts.rs`.

Moving faces of a solid (`src/shape.rs`): a face of a torus between two circles was rebuilt from the
circles alone, which bound two bands of it, and often came out as the other one: 440 mm² for 113, the
solid 1,323 mm³ too small, with nothing said, whenever any flat face of a part with a ring-shaped round
was moved. It is now rebuilt over its old place in the chart (`in_old_turn`). And a moved circle that is
closed keeps the vertex a seam ends on; it had one of its own, so that a cylinder with one rim in two
arcs and one closed was refused. Construct's tests of both are in
`construct-kernel-ogeom/tests/moving.rs`.

`move_faces` (`src/shape.rs`): the rebuild now knows the motion. A corner or an edge between a carried
face and a resting one goes along where it still lies on both, stays where it still does where it was,
slides along the straight edge of two resting faces (`slid_corner`), and is otherwise solved from where
it was carried to; carried surfaces are run on past their edges as resting ones are (`run_on`). Before,
it was solved from its old place, and a pocket turned a right angle, a boss moved with the round at its
foot or a top leaning over rounded corners was refused. Offsets and drafts give what they gave.

A solid grown by at least the radius of a round in an inner corner, or of a hole (`offset_shape`), and
walls put round the outside of it (`make_thick_solid_with`), now go through the solid without that round,
as shrinking past the rounds on outer edges already did (`consumed_rounds` has a side). Construct's test is
`walls_can_be_thicker_than_the_rounds` in `construct-kernel-ogeom/tests/rounding.rs`.

Cones moved inward (`src/shape.rs`; the tests are in `construct-kernel-ogeom/tests/cones.rs`, against volumes by
formula). A cone is measured from a circle somewhere on it, and one whose circle lies at its narrow end or its tip
was refused as soon as the wall was as thick as that is wide: it is measured from further along then. The edge without
length at the tip goes where the moved cone has its tip, and a piece of a seam where its ends are, not where one
that starts at that circle would be (`assembled_with_seam`). Where the moved cone closes before its moved narrow end
(`end_consumed`), Shell and offset go through the solid without that end, as they do with rounds that vanish; past
its tip a cone opens again, and the end was built there, with a body through itself. An opening at a narrow end that
the walls close is refused by name.

An offset or a hollowed body whose faces cross where a step narrower than the offset was is refused by the first way of
making it (`right_side_out`), so that the slabs get their turn. It was handed out as it was. The test is
`an_offset_is_as_far_from_the_skin_as_it_says` in `construct-kernel-ogeom/tests/offsets.rs`, which goes by what an
offset is: no point of it nearer to the old skin than the distance, and nothing missing that is further.

Circles of a mirrored body keep running the way they ran (`same_hand` in `shape.rs`, used there twice and in
`thick.rs`). `Frame::new` makes right-handed frames only, so the arcs of a mirrored body, whose frames are left-handed,
were rebuilt as the rest of their circles: offsets had wrong volumes that no check noticed, and hollowing was refused.
The test is `a_mirrored_body_is_offset_hollowed_and_thickened_as_it_was` in `construct-kernel-ogeom/tests/offsets.rs`.

A body in several pieces stays a compound of solids (`src/shape.rs`, where the shells are put together). Offsetting,
drafting and moving faces put the shells of all pieces into one solid; moved or mirrored after that, every piece but the
first was taken for a cavity and turned inside out. The test is `a_body_in_two_pieces_can_be_moved_after_every_step` in
`construct-kernel-ogeom/tests/moved.rs`.

A cone moved past its own tip is refused (`src/shape.rs`, after the corners are solved). A conical hole made narrower by
more than its narrow end came out as an hourglass, or turned over beyond the tip, with nothing said. The test is
`a_cone_is_not_moved_past_its_tip` in `construct-kernel-ogeom/tests/offsets.rs`.

An edge whose two faces stay, but whose corner is taken along by the third face there, runs on along its own curve to
the new corner (`ended_at` in `src/shape.rs`). It kept its old end, the corner was called as blurred as the gap was wide,
and the check found nothing: a wall drafted beside a cone gave 3996.97 for 3557.21. The test is
`a_leaned_wall_takes_the_ends_of_curved_edges_along` in `construct-kernel-ogeom/tests/moving.rs`.

A hole that moves off the face it is in is refused (`src/shape.rs`, through `stray_hole`). A ball sticking out of a block's
side and top left a chip in the hollow, or cut it twice. The test is `a_hole_does_not_leave_its_wall` in
`construct-kernel-ogeom/tests/offsets.rs`.

What fills a hole narrower than walls that grow outwards is wall (`shell_past_rounds` in `src/shape.rs`): a plate lost the
content of its hole. The test is `walls_outward_fill_a_narrow_hole` in `construct-kernel-ogeom/tests/offsets.rs`.

The rounds of a rounded offset have to stand its distance from the solid all over (`keeps_its_distance`), or it is refused:
beside a step lower than the offset they cut into the wall behind it. The test is
`a_rounded_offset_beside_a_low_step_is_right_or_refused` in the same file.

A straight edge beside a cylinder or a cone is looked for anew where a move bends it (`bowed`), and the ends on a section are
found to the rounding (`nearer`): a wall drafted beside a round groove kept straight edges. The test is
`a_leaned_wall_meets_a_groove_along_its_true_edge` in `construct-kernel-ogeom/tests/moving.rs`.

A strip of a wall beside another strip of the same plane, cylinder or cone, narrower than the move, is refused in the
rebuild (`chart_area`, in `right_side_out`), which leaves the way free to the slabs. It came out folded over, closed at
every edge and with the volume of the offset right; the hollow of a shell was then added to the body in place of taken
from it. An opening beside another opening in its plane does not lift the rim (`has_tangent_neighbour`): walls outward
stood higher than the open side by their own thickness. The test for both is `strips_narrower_than_the_shell` in
`construct-kernel-ogeom/tests/offsets.rs`.

A bump no larger than the shell is thick stays on the outside (`shell_past_rounds`): the walls were what the shell of the
solid without it and the solid have in common, and the bump was lost. The test is
`a_bump_smaller_than_the_shell_is_thick_stays` in `construct-kernel-ogeom/tests/offsets.rs`.

A cylinder that a move uses up goes with its flat ends (`without_rounds` in `src/shape.rs`), where the solid does not close
without it alone: a peg, a blind hole, a rod that lies in a face. They were refused. The tests are
`pegs_and_blind_holes_are_used_up_with_their_ends` and `a_bump_smaller_than_the_shell_is_thick_stays` in
`construct-kernel-ogeom/tests/offsets.rs`.

`make_thick_solid_past`: a shell inward as if small bumps were not there, for bumps the wall nearly fills (Construct's kernel
says which, and warns). The test is `a_bump_a_little_larger_than_the_shell_is_filled`.

`keeps_its_distance` looks at the middles of flat faces too: pieces left over beyond a rounded edge have their corners at
the right distance. The test is `no_flat_pieces_are_left_beyond_a_rounded_edge`. All in
`construct-kernel-ogeom/tests/offsets.rs`.

A draft asks one exact boundary of the solid on which side of its faces the material lies (`outward_sign` in
`src/draft.rs`). It meshed the whole solid for every point it asked about, as fine as a ten-thousandth of the face, which
took minutes on a small solid with rounds. The test is `a_draft_on_a_rounded_body_takes_no_time` in
`construct-kernel-ogeom/tests/offsets.rs`.

Of the flat faces only what is nearer than the offset counts there: a corner that stays sharp is farther off, and right
offsets were refused for it. The test is `a_corner_that_stays_sharp_is_no_fault`.

A sweep that grows along a line that runs on into an arc (`adopted_image` in `src/sweep/skin.rs`): the border two walls share
is read off the second wall place by place, each search starting where the last one ended, and such a search could come to
rest far away. The border was then said to be loose by up to 13 mm, and sewing with that much slack lost whole walls: mostly
nothing was made ("the cornered loft did not close"), and once a body with two of its six faces missing. Where a search ends
further away than the border is known to lie, the whole wall is searched. The test is
`a_sweep_grows_along_a_line_and_an_arc` in `construct-model/tests/lofts.rs`.

Pieces of one wall (`walls_of`, `edge_within_wall` in `src/shape.rs`; `moved_free_form` in `src/freeform.rs`). Two faces on one
cone or free-form surface that move alike get one moved surface, and the edge between them is moved within it. Each had a fit
of its own, and the two, the same all over, were cut against each other for the edge: refused, often after minutes. Their
boundaries are read as those of seamed faces are, so that both have one trace of the edge.

What goes all round a closed wall is fitted over one turn, no more, so that the moved wall closes too. The fit ran on by a
fiftieth past the seam on each side: a point beside the seam had two places in it, and a turned round bar could not be
hollowed at all ("the curve does not close"). The tests are in `construct-kernel-ogeom/tests/divided.rs`.

New: `make_thick_solid_following` (`src/shape.rs`). Where a part of a flat face is opened, the opening is drilled straight on from
the hollow's floor, and a wall that leans beside it comes out thinner than asked, or thicker: 0.29 for 1 at 45 degrees. Here
the hole is cut out of the hollow the solid has with all of the flat face open, whose walls run through it as they lean.
`make_thick_solid` is as it was. The tests are in `construct-kernel-ogeom/tests/openings.rs`.
