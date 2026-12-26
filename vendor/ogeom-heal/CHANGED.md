# Changed copy of ogeom-heal 0.24.3

From https://crates.io/crates/ogeom-heal, LGPL-2.1-only (COPYING.LESSER). Construct uses this copy
through `[patch.crates-io]` in its workspace's Cargo.toml. Its tests are left out.

Changed on 2026-12-25, in `src/split.rs` (`meetings`): a curve that splits a face is asked at the corners of the
outline too. Where it runs through a corner, its polygon crosses one of the two edges there a hair past that edge's end,
and neither edge was found to be met. The cut then went on outside the face and came back in: of a rod's end that a
circle crosses on both sides two pieces were left that lay over each other, in the place of three, or the end was left
whole, and nothing was said. Corners stand there as soon as the faces beside it were cut along the same curve first.
`Split::corners` says how many cuts end in a corner that was not found before. Construct's test is
`a_curve_across_several_faces_cuts_each_of_them` in `construct-kernel-ogeom/tests/splits.rs`.

And: the edges a cut makes state how far they stand off their faces at the same parameters
(`ogeom_algo::state_claimed_gaps_of`), which they claim and are held to, and not only to the nearest point. Construct's test
is `a_cut_says_how_loose_it_is` in the same file.

And, for the corners once more: a corner is asked with the looseness it states itself, which can be more than its edges
state. And where a crossing was seen on an edge by the polygons and lies a hair past the end of it, on the next edge, where
nobody saw it, the corner between them is taken; it was dropped before, and a flat end stayed whole or got a whole circle.
Of 675 turned bars that were cut by a circle at all, 442 had an end like that before the first of these changes, 30 of
2983 after it, none of 5953 now. The test is `a_circle_through_a_whole_bar_cuts_its_ends_too`.

And a curve carried along a direction (`projected`) is refused where it is fitted more than 0.001 off: one in two hundred
was, by up to a millimetre, and that was only written down as the looseness of the cut. Construct cuts by the curve swept
along the direction then (`split_by_swept_curves` in `construct-kernel-ogeom/src/lib.rs`).
