# Notes on the live view, rendering, annotations and drawings

What is easy to get wrong there, for whoever works on it next.

## Light and shadows

* The view's shader comes in versions: lines ending in `//still` or `//moving` go into only one of the two, and
  without the render's light its branches (`u.mode.y > 1.5`) are taken out. The software device of Windows Server
  2022 is lost over the whole shader when bodies stand elsewhere, so the ordinary view must stay without them.
* A software device has no light of the render (`has_light`): Server 2022's is lost over its shader, with shadows
  and without, and a frame with shadows would take over half a second.
* `CONSTRUCT_SOFTWARE=1` lets the view's tests run on the software device. Do that for each change here; Windows 11
  has a newer one than Server 2022, so GitHub's run counts too.
* `Light`, `Shades` and the structs of `live.wgsl` are changed together, in the same order. Each buffer stays below
  16 KB (OpenGL as WebGL 2 has it).
* WGSL keeps some usual words for itself, such as `from`. That is found when a device makes the shader, not when
  building.
* The ground is in none of the shadow maps: its shadows are looked for right on it. The offset that bodies need
  there would let light through under thin plates.
* With moving bodies all 80 maps are drawn anew for each frame (4.6 ms for 200,000 triangles on an RTX 5070).
* Known: under the overcast sky the ground lights a part from below as brightly as open ground does (3.6 of 255 off
  instead of 2.7). Not tried: dim `live.low` by `live_open` of the ground below the place. Metal shows faint steps,
  as 64 directions are few for a mirror.
* Shadows switch off by themselves by the card's own clock (`clock.rs`, `slow.rs`), never by the time between
  frames. A card without that clock keeps them.

## Tracing

* Work goes to the card in pieces of about 80 ms (`construct-render/src/gpu.rs`). A whole picture at once can take
  many seconds, and the system then resets the driver.
* A driver was seen to stop for good where one thread asked for a device while another used its own: each test with a
  graphics card begins with `alone()`.

## Annotations and drawings

* A frame or note goes left or right of its leader's end by the sign of its offset; move it with `mark_beside`, or
  it jumps by its width.
* Tests read where the letters are drawn, not the reckoning. See each new test fail without the change once.
* Lines may still cross other words.
* "Take from the model" leaves out what a sheet could not write exactly alike and says why. It puts nothing on
  isometric or named views, where lengths are not true.

## Measuring

* `CONSTRUCT_PICTURES=folder`, `CONSTRUCT_DESIGN=file` with the tests `a_part_shades_itself...` and
  `the_ground_has...` put the view and the traced picture side by side. `how_long` (ignored) with
  `CONSTRUCT_LIGHT=shadows` gives the time of a frame.
