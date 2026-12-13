# Kernel bake-off

Before committing to a geometry kernel, each candidate ran the same cases with exactly known
answers. The harnesses are in `tools/kernel-bakeoff/`; each prints PASS/FAIL lines and writes
`RESULTS.txt`. The results below were re-run on 2026-12-12 in a release build on the developer's
Windows 11 PC.

## ogeom 0.24.3 (pure Rust, LGPL-2.1-only): 12/12

```
PASS cut box-cylinder (coplanar caps)    got  3497.345175 want  3497.345175 (8.0 ms) valid=true faces=7
PASS fuse boxes sharing a face           got  2000.000000 want  2000.000000 (7.3 ms) valid=true faces=10
PASS fuse overlapping coplanar boxes     got  1750.000000 want  1750.000000 (8.3 ms) valid=true faces=14
PASS fuse box + tangent cylinder         got  1785.398163 want  1785.398163 (11.5 ms) valid=true
PASS identity union+common (sphere)      got  1904.778684 want  1904.778684 (14.1 ms) common=113.0973 (exact 113.0973)
PASS fillet 3 edges at a corner          got  3958.418867 want  3958.418867 (15.2 ms) valid=true faces=10
PASS shell box open top, wall 1 (inward) got  1084.000000 want  1084.000000 (9.1 ms) valid=true
PASS extrude L profile by 7.5            got  3375.000000 want  3375.000000 (1.7 ms) history_generated=true
PASS revolve ring profile 360            got  3141.592654 want  3141.592654 (6.6 ms) valid=true
PASS STEP write+read drilled block       got  3497.345175 want  3497.345175 (5.9 ms) bytes=13810
PASS history: box faces with modified images = 6, cylinder faces -> outputs = 1
PASS 20 sequential drill cuts            got 23743.362939 want 23743.362939 (36.2 ms) valid=true
```

The shell case first failed (1324 against an expected 1084) because of a thickness-sign mistake in
the harness. The harness was fixed, not ogeom, and the case now passes. Construct's `shell` uses
the inward convention.

## cadrum 0.9.3 (Rust bindings to OpenCASCADE): 4/4

Only the cases cadrum's API exposes directly were run:

```
PASS cut box-cylinder (coplanar caps)    got  3497.345175 want  3497.345175 (2.7 ms)
     history pairs reported by cut: 7
PASS identity union+common (sphere)      got  1904.778684 want  1904.778684 (6.4 ms)
PASS fuse overlapping coplanar boxes     got  1750.000000 want  1750.000000 (3.5 ms)
PASS 20 sequential drill cuts            got 23743.362939 want 23743.362939 (78.7 ms)
```

## truck / monstertruck

Not run. Their harnesses were never filled in because ogeom had already passed every case.
monstertruck does include a fillet module, so it remains a possible future candidate. The empty
harnesses were deleted so they don't suggest a result that was never measured.

## Decision

* **ogeom** is the kernel because it:
  * passed every case exactly;
  * is pure Rust (no C++ toolchain);
  * provides operation history (modified/generated shapes), which persistent naming is built on.
* **cadrum/OCCT** is the planned second backend behind the same `KernelSession` trait. It would
  serve as an independent reference and for operations ogeom lacks.

## Risks

* ogeom is a young library maintained by a small team. Construct pins the exact version
  (`=0.24.3`) and keeps every kernel call behind `KernelSession`, so the kernel can be swapped or
  forked.
