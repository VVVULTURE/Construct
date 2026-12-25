# Changed copy of ogeom-heal 0.24.3

From https://crates.io/crates/ogeom-heal, LGPL-2.1-only (COPYING.LESSER). Construct uses this copy
through `[patch.crates-io]` in its workspace's Cargo.toml. Its tests are left out.

One change, on 2026-12-25, in `src/split.rs` (`meetings`): a curve that splits a face is asked at the corners of the
outline too. Where it runs through a corner, its polygon crosses one of the two edges there a hair past that edge's end,
and neither edge was found to be met. The cut then went on outside the face and came back in: of a rod's end that a
circle crosses on both sides two pieces were left that lay over each other, in the place of three, or the end was left
whole, and nothing was said. Corners stand there as soon as the faces beside it were cut along the same curve first.
`Split::corners` says how many cuts end in a corner that was not found before. Construct's test is
`a_curve_across_several_faces_cuts_each_of_them` in `construct-kernel-ogeom/tests/splits.rs`.
