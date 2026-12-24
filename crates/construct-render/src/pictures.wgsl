// Pictures on surfaces, as Cover and Layer in picture.rs have them. Shared by the path tracer and
// the app's viewport shader, which each say where picture_row(i) and picture_pixels(i) are.

const TURN: f32 = 6.28318530718;

// A pixel of a picture w wide and h high, linear, its colour times how solid it is; over an edge
// the picture again, or its last pixel.
fn picture_pixel(first: u32, w: u32, h: u32, x: f32, y: f32, again: bool) -> vec4f {
    let n = vec2f(f32(w), f32(h));
    var q = max(vec2f(x, y), vec2f(0.0));
    if (again) { q = vec2f(x, y) - n * floor(vec2f(x, y) / n); }
    let i = min(u32(q.y), h - 1u) * w + min(u32(q.x), w - 1u);
    let c = unpack4x8unorm(picture_pixels(first + i / 4u)[i % 4u]);
    return vec4f(pow(c.xyz, vec3f(2.2)), 1.0) * c.w;
}

// The pictures at q, on a surface facing n, over a linear colour: that, and how much of the
// surface's metal and clearness is left, as those laid on are paint. `layers` says where they
// are described and, in its last 8 bits, how many. `foot` is what a pixel on the screen covers of
// the surface; 0: as sharp as they are.
//
// A picture is described by its first pixels, width, height, and how many smaller sizes follow,
// each half the one before. One loop over the sides a cover is seen from (a layer has one), one
// over the two sizes nearest to what is needed and one over the four nearest pixels, so that the
// program holds the sampling once: it takes long to be made ready where it is there many times.
fn laid(layers: u32, q: vec3f, n: vec3f, color0: vec3f, foot: f32) -> vec4f {
    var color = color0;
    var left = 1.0;
    for (var k = 0u; k < (layers & 255u); k += 1u) {
        let i = (layers >> 8u) + 6u * k;
        let o = bitcast<vec4f>(picture_row(i));
        let across = bitcast<vec4f>(picture_row(i + 1u));
        let up = bitcast<vec4f>(picture_row(i + 2u));
        let out = bitcast<vec4f>(picture_row(i + 3u));
        let turn = bitcast<vec4f>(picture_row(i + 4u));
        let pic = picture_row(i + 5u);
        let all_over = o.w < 0.0;
        let d = q - o.xyz;
        var at = vec2f(dot(d, across.xyz) - across.w, dot(d, up.xyz) - up.w);
        if (o.w > 0.0) {
            at.x = atan2(dot(d, across.xyz), dot(d, out.xyz)) * o.w - across.w;
            at.x -= round(at.x / (TURN * o.w)) * TURN * o.w;
        }
        // how much of each side, and which way right is on it
        var share = vec3f(out.w, 0.0, 0.0);
        var right = vec3f(0.0);
        if (all_over) {
            share = pow(abs(n), vec3f(8.0));
            share /= share.x + share.y + share.z;
            right = select(vec3f(1.0), vec3f(-1.0), n < vec3f(0.0)) * vec3f(q.y, -q.x, q.x);
        }
        // the size where one pixel of the picture is about one on the screen
        var base = pic.xyz;
        var level = 0.0;
        if (foot > 0.0) {
            level = clamp(log2(max(foot * length(turn.xy) * f32(pic.y), 1.0)), 0.0, f32(pic.w));
            for (var m = 1u; m <= u32(level); m += 1u) {
                base = vec3u(base.x + (base.y * base.z + 3u) / 4u, max(base.yz / 2u, vec2u(1u)));
            }
        }
        var c = vec4f(0.0);
        for (var side = 0u; side < 3u; side += 1u) {
            if (share[side] <= 0.0) { continue; }
            if (all_over) { at = vec2f(right[side], select(q.z, q.y, side == 2u)); }
            var v = vec2f(at.x * turn.x + at.y * turn.y, at.x * turn.z - at.y * turn.w);
            if (!all_over) {
                v += 0.5;
                if (min(v.x, v.y) < 0.0 || max(v.x, v.y) > 1.0) { continue; }
            }
            var size = base;
            var much = 1.0 - fract(level);
            loop {
                let s = v * vec2f(size.yz) - 0.5;
                let b = floor(s);
                let f = s - b;
                var near = vec4f(0.0);
                for (var m = 0u; m < 4u; m += 1u) {
                    let step = vec2f(f32(m & 1u), f32(m >> 1u));
                    let w = mix(vec2f(1.0) - f, f, step);
                    near += picture_pixel(size.x, size.y, size.z, b.x + step.x, b.y + step.y, all_over) * (w.x * w.y);
                }
                c += near * (share[side] * much);
                // then the next smaller one for the rest
                if (foot <= 0.0 || much >= 1.0 || any(size != base)) { break; }
                size = vec3u(size.x + (size.y * size.z + 3u) / 4u, max(size.yz / 2u, vec2u(1u)));
                much = 1.0 - much;
            }
        }
        color = c.xyz + color * (1.0 - c.w);
        if (!all_over) { left *= 1.0 - c.w; }
    }
    return vec4f(color, left);
}
