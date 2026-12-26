# Changed copy of ogeom-algo 0.24.3

From https://crates.io/crates/ogeom-algo, LGPL-2.1-only (COPYING.LESSER). Construct uses this copy
through `[patch.crates-io]` in its workspace's Cargo.toml. Its tests are left out.

Two changes, on 2026-12-24, in `src/convert.rs`, in how a shape that was moved is rebuilt where it
stands (`baked_shape`, `baked_where_placed`). Version 0.27.0 still has the first fault.

An edge's curve in the chart of a surface was straightened where it jumps across the chart's end in `u`
but not in `v` (`fit_pcurve_at`). A torus closes both ways, so an edge across its outer equator got a
curve that ran back through the whole chart: its tolerance came to the thickness of the ring, 10 mm for
one of 5 mm radius, checking such a body took a minute, and it could not be cut.
And a curve that starts on the closure is moved by whole turns to where its middle lies in the chart, in
`u` and in `v`. Before, it could lie a turn beside its neighbours; a mirrored or scaled body could then
not be cut, and the volume of a stretched one came out 0.2 % too small.

A face that is only put somewhere else, not mirrored or scaled, now keeps the curves its edges had in its
chart, as long as each lies on its edge (`has_every_pcurve`, `pcurves_that_hold`). Before, they were
fitted anew, a little differently each time, and some bodies that could be cut could not be once moved.

Asked on which side of a solid a point lies (`reached` in `src/classify.rs`), it draws each face to have three
points to aim at. It drew it as fine as the band it was asked for, and `ogeom-bool` asks a second time in one of
a millionth of a millimetre: rounding an edge at a torus took over 60 GB. The faces are now drawn no finer than
in the usual band, nor than a hundred thousandth of their size; what is aimed at is tested as before. 0.27.0 has
this fault too. The test is `construct-kernel-ogeom/tests/memory.rs`.

`join_seam_columns` (`src/seam_columns.rs`) gives an edge that a face goes along there and back the two curves it
needs, one for each side of the chart. It asked the edges next to it which side a walk is on. That says nothing
where they are pieces of the same seam, or stated a whole turn away, and the edge stayed with one curve: a box with
a torus, one edge rounded, was sound to the check and could not be cut, and a moved or mirrored copy was not sound.
Where the neighbours do not say, it now goes round the whole ring, each edge taken by whole turns to where the one
before it ends (`copies_walked`). Construct calls it after each step whose body has such an edge; the rounding in
`ogeom-fillet` has its own (`seam_columns_split`), which only knows charts that close in `u`. 0.27.0 has the same
function there.

And `check_crossings` is new (`src/check.rs`): the part of `check` that looks for a boundary passing
through itself, alone.

Making a solid of facets (`src/primitive.rs`) and joining faces and edges (`src/upgrade.rs`) can be
stopped while they run (`checkpoint` in their loops); `construct-kernel-ogeom/tests/stops.rs`.

Construct's tests of both are in `construct-kernel-ogeom/tests/moved.rs`.

`classify_on_face` (`src/classify.rs`), asked for on a finer chord than a ten thousandth of a millimetre, looks at
the face's rings drawn to a thousandth first, and answers by them where the point is more than two such chords and
the face's reach off them. `ogeom-fillet` asks at the confusion distance, for one point at a time, and each time
thousands of points were drawn on every arc of the face: two thirds of the time of rounding a rim with arcs.

`SolidBoundary::prepared` (`src/classify.rs`) reads the boxes of fewer than 128 faces one after the other where each
is a plane, cylinder, cone, sphere or torus. It started threads for that, which takes 0.4 to 1.1 ms, a face 4 us; a
rounding prepares a solid a thousand times and more.

`degenerate_row` (`src/convert.rs`), the edge without length at the tip of a cone or the pole of a ball, ran with the
new chart's `u` even where the old one had run against it, as it does on a cone moved outwards. A mirrored Shell of a
pointed cone was drawn as something else, by up to several times its volume. The test is
`a_mirrored_shell_keeps_its_tips` in `construct-kernel-ogeom/tests/moved.rs`.

Added: `merge_seams_at` (`src/upgrade.rs`), which joins the pieces of one seam at the vertices named. `merge_edges`
and `merge_edges_at` leave seams as they are, as before.

A mirrored cylinder, cone, ball, ring or plane is written on a right-handed frame (`on_right_handed_frame`), and its
chart is then the old one turned round, `u` or for a plane `v`. The curves its edges have in it are turned round with
it (`chart_turned`), all of a face or none (`every_pcurve_holds`). They were worked out anew, and a ring whose seam
lies elsewhere than its chart closes, as on the rounded rim of a boss, came out as another ring: a plate of 14,582
mm3 had 14,380 mirrored. A mirrored surface that is on no such frame, as the corner patch of a rounded trapezium, has
the chart it had, and its curves stay. The test is `a_mirrored_body_is_the_body_mirrored` in `construct-kernel-ogeom/tests/moved.rs`.

`certify_face_within` asks a face's box first: where its corners lie within the region, so does the face. For a face
that does not, the drawn trim is kept in the model (`Model::kept_read`) from 1024 segments on. The rounding of a
plate's rims asks every other face for every strip, and drew each of them again: 200 holes took 176 s, now 7. The
test is `many_holes_take_no_longer_each_than_a_few` in `construct-kernel-ogeom/tests/many_holes.rs`.

`closed_at_poles` (`src/build/chart_branch.rs`) takes an image that ends within a rounding error of a pole's row as
ending on it. The rounding engine leaves pole edges out and has them put in again here; one was left out where the seam
ended 1.5e-8 rad beside the pole, and the volume of the whole body was then off, with nothing said. The test is
`a_ball_keeps_its_pole_when_an_edge_elsewhere_is_rounded` in `construct-kernel-ogeom/tests/poles.rs`.

A mirrored circle or ellipse is written with its axis turned round (`on_right_handed_axis` in `src/convert.rs`): the
same points at the same parameters, on a right-handed frame. The rounding engine makes circles again from their axis,
and refused every rim of a bore or a cone on a mirrored body. The test is `rims_are_rounded_on_a_mirrored_body` in
`construct-kernel-ogeom/tests/rounding.rs`.

The check (`passes_its_tip` in `src/check.rs`) reports a face on a cone with corners on both sides of the cone's tip.

`closed_at_poles` (`src/build/chart_branch.rs`) puts in the edge at a pole also where images elsewhere on the outline stand
whole periods off their neighbours, if there is one such place only: the outline laid out without the jumps says how it
runs. A turned ball lost that edge when any other edge of the body was rounded, had no exact sum any more, and its size
came off a coarse mesh. The test is `a_turned_ball_is_as_large_after_a_round_elsewhere` in
`construct-kernel-ogeom/tests/rounding.rs`.

`stray_hole` (`src/chart_cross.rs`), which the check asks: a hole that lies outside its face or in another hole.

The outlines of a face are brought beside the first by whole periods where they are laid out (`src/chart_cross.rs`), so
that neither `stray_hole` nor `chart_crossings` depends on how many turns off one is stored. The test is
`a_hole_is_where_it_is_however_many_turns_off` in `construct-kernel-ogeom/src/lib.rs`.

`closed_at_poles` again, for two outlines whose parts are stored on other turns. One through both poles is in two parts, and
the runs between them were as long as the two stood apart: a ball through a plate was laid twice. What is enclosed says how
many turns it is. And a seam walked to the pole and back on one column showed no run missing, where a neighbour that starts
and ends on the seam had been moved a turn: a dent lost its edge at the pole. The tests are
`a_ball_through_a_plate_is_laid_once` and `a_dent_keeps_its_edge_at_the_pole` in `construct-kernel-ogeom/tests/poles.rs`.

`unify_same_domain_within` (`src/upgrade.rs`) merges the faces of a group with each other and with nothing beside them:
what a tool that only touched has parted goes together again, and what was parted before stays so. The test is
`a_step_keeps_its_rules` in `construct-model/tests/rules.rs`.

`face_walks` (`src/mass.rs`) passes over the places of an outline where the surface has no normal, a ball's pole or a cone's
tip, and does not give up the face for them: the edges it shares with others say which way it faces. The solid was asked
in its place, and where that did not help either the whole body was weighed by its mesh. The test is
`a_mirrored_body_weighs_the_same` in `construct-kernel-ogeom/tests/poles.rs`.

`bounded_to_face` (`src/convert.rs`), which says how much of its surface a baked face needs, looks at a border closely and not
at nine places only. A border that turns back between two of those ran out of the surface of a mirrored rod, and the body was
weighed by a mesh. What was wide enough stays as it was. The test is `a_mirrored_rod_reaches_as_far_as_its_border` in
`construct-kernel-ogeom/tests/poles.rs`.

A free-form face is made ready for rays at the tolerance the rays are cast at (`src/classify.rs`). It was made ready at the
one its solid was read at, and where a boolean asked at another one, what was ready was not used, and the face was cut into
its patches again for every ray. No answer changes by this. Construct's test is
`a_round_where_two_rods_cross_is_not_taken_for_crossings` in `construct-kernel-ogeom/tests/rounding.rs`.

New: `state_claimed_gaps_of` (`src/pcurve_gap.rs`), for the edges that a cut makes in ogeom-heal: as `state_pcurve_gaps_of`,
and an edge that claims `same_parameter` states the distance at the same parameters too.

New: `unify_pieces` (`src/upgrade.rs`), as `unify_same_domain_within`, also for the pieces of a face on a surface of any other
kind, a B-spline wall for one, and for pieces on equal copies of one surface. No other way of joining faces is changed by it.
The test is `a_divided_wall_is_hollowed_as_the_whole_one` in `construct-kernel-ogeom/tests/divided.rs`.

Pieces of one ring go together across its own seam (`src/upgrade/curved.rs`, `merge`). Two pieces on one surface were taken to
lie where their pcurves put them; where the seam runs between them they lie a whole turn apart, and were left as two faces.
Where the merge does not come together so, it is tried again with such pieces moved by whole turns, and the pcurves of edges
that no other face of the shape walks are moved with them. What came together before does so as it did. The tests are
`silhouette_faces_stay_sound` and `split_face_by_planes_faces_and_bodies` in `construct-model/tests/parametric.rs`, and
`a_ring_cut_by_planes` in `construct-kernel-ogeom/tests/aslant.rs`.

A fitted pcurve that ends on the end of its surface may pass it by what it was fitted within; `lifted_apart` (`src/sew.rs`)
takes that for the end. It was refused as outside the surface, and with it most slanted cuts of a cone that cross its rim.
The test is `a_cone_cut_by_planes` in `construct-kernel-ogeom/tests/aslant.rs`.
