# Changed copy of ogeom-geom 0.24.3

From https://crates.io/crates/ogeom-geom, LGPL-2.1-only (COPYING.LESSER). Construct uses this copy
through `[patch.crates-io]` in its workspace's Cargo.toml.

Two changes. The first, on 2026-12-24, in `src/project.rs`: the nearest point on a surface is looked for again
from places round a pole when the search ends in one (`beside_pole`). A pole is one point for a whole
side of the chart, the surface has no direction along it there, and every step of the search ended
where it began: up to 0.16 mm from the pole of a ball of 2.4 mm the pole itself was given as the
nearest point, and the normal there was null. What is found beside it is taken only if it is nearer.
Construct's test is `a_rounded_corner_has_a_normal_up_to_its_pole` in construct-kernel-ogeom.

The second, on 2026-12-25, in `src/fit.rs`: a sampled fit stops when 24 rounds have not made its error a tenth smaller
(`SAMPLED_PATIENCE`). Points read by projection are off by a little, and a target below that is never met: a few spans
were split round after round, for minutes, and the best fit so far was returned in the end, as it is now, with its error.
Construct's test is `a_fit_stops_where_the_noise_begins` in construct-kernel-ogeom.
