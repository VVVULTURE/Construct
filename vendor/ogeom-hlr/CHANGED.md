# Changed copy of ogeom-hlr 0.24.3

From https://crates.io/crates/ogeom-hlr, LGPL-2.1-only (COPYING.LESSER). Construct uses this copy
through `[patch.crates-io]` in its workspace's Cargo.toml.

One change, on 2026-12-19, in `src/project.rs`: the ray that decides whether something stands in
front of an edge meets a triangle up to a billionth of its size past its edges. Before, a ray
straight through the edge two faces share could miss both, and a hidden edge was drawn as a
visible one: 16 of 432 isometric and similar views of plain boxes. Release 0.26.0 still has this.
Construct's test is `hidden_edges_stay_hidden_for_every_proportion` in construct-kernel-ogeom.
