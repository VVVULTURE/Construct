// The light of a traced picture on a surface by itself, without tracing: what `radiance` in
// trace.wgsl comes to for a body on which no other thing, nor itself, casts a reflection. Shadows
// are looked up in maps of depths. The same surfaces, sky, sun and lights, so that the live view is no other material.
struct Light {
    // w: how bright the background is shown
    sky_top: vec4<f32>,
    // w: the exposure
    sky_hor: vec4<f32>,
    // towards the sun; w: its strength
    sun: vec4<f32>,
    // x: the sun's radius, y: how much of it arrives slanting, z: how many lamps, w: the light that is shown as the background
    more: vec4<f32>,
    // the colour of the ground; w: whether there is one
    ground: vec4<f32>,
    // the light from below the horizon: of the sky, or of the ground
    low: vec4<f32>,
    // each its place (w: radius), then its strength times the distance squared
    lamps: array<vec4<f32>, 8>,
    // for each roughness and height: how much of a blurred view is above the horizon, and how far up
    blurred: array<vec4<f32>, LIVE_CELLS>,
};
fn live_cell(row: u32, col: u32) -> vec2<f32> {
    let k = row * LIVE_COLS + col;
    let two = live.blurred[k / 2u];
    return select(two.xy, two.zw, k % 2u == 1u);
}
// The sky as seen towards a height, blurred as by a row of the table.
fn live_row(row: u32, x: f32) -> vec2<f32> {
    let c = min(u32(x), LIVE_COLS - 2u);
    return mix(live_cell(row, c), live_cell(row, c + 1u), x - f32(c));
}
fn live_seen(up: f32, row: f32) -> vec2<f32> {
    let h = clamp(up, -1.0, 1.0);
    let x = (sign(h) * sqrt(abs(h)) * 0.5 + 0.5) * f32(LIVE_COLS - 1u);
    let r = u32(row);
    let s = live_row(r, x);
    if (row > f32(r)) { return mix(s, live_row(r + 1u, x), row - f32(r)); }
    return s;
}
fn live_sky(s: vec2<f32>) -> vec3<f32> {
    return live.low.xyz * (1.0 - s.x) + live.sky_hor.xyz * (s.x - s.y) + live.sky_top.xyz * s.y;
}
// How much of a round light of radius `r` (seen from one away) falls on a surface at `cosine`.
fn live_facing(cosine: f32, r: f32) -> f32 {
    if (cosine >= r) { return cosine; }
    if (cosine <= -r) { return 0.0; }
    return (cosine + r) * (cosine + r) / (4.0 * r);
}
struct Shades {
    // whether there are any, then how far off a surface they are looked for, for sky and lights,
    // and how high the ground is
    how: vec4<f32>,
    // the least and the most x and y of what shadows may lie on of it
    floor: vec4<f32>,
    // the same of the model itself
    foot: vec4<f32>,
    // the first map of the sun and of each lamp, and how many it has
    runs: array<vec4<f32>, LIVE_LAMPS + 1u>,
    // towards the sky, and how bright it is there
    ways: array<vec4<f32>, LIVE_SKIES>,
    views: array<mat4x4<f32>, LIVE_VIEWS>,
};
// Where a place is in one of the maps; z: how far, below 0 if it is in none.
fn live_spot(view: u32, one: u32, side: f32, at: vec3<f32>) -> vec3<f32> {
    let q = live_shades.views[view] * vec4<f32>(at, 1.0);
    if (q.w <= 0.0) { return vec3<f32>(0.0, 0.0, -1.0); }
    let c = q.xyz / q.w;
    if (max(abs(c.x), abs(c.y)) > 1.0 || c.z <= 0.0) { return vec3<f32>(0.0, 0.0, -1.0); }
    // (not over the rim into the next map)
    let edge = 0.5 * side / LIVE_MAPS;
    let uv = clamp(vec2<f32>(0.5 + 0.5 * c.x, 0.5 - 0.5 * c.y), vec2<f32>(edge), vec2<f32>(1.0 - edge));
    let k = f32(one);
    return vec3<f32>((vec2<f32>(k - floor(k / side) * side, floor(k / side)) + uv) / side, min(c.z, 1.0) - 2e-4);
}
// How much of a light arrives past the model at a place, which is off the surface it is asked for.
fn live_arrives(light: u32, off: vec3<f32>) -> f32 {
    let run = vec2<u32>(live_shades.runs[light].xy);
    if (live_shades.how.x < 0.5 || run.y == 0u) { return 1.0; }
    var sum = 0.0;
    for (var i = run.x; i < run.x + run.y; i += 1u) {
        let s = live_spot(LIVE_SKIES + i, i, LIVE_SIDES.y, off);
        sum += select(textureSampleCompareLevel(live_near_maps, live_nearer, s.xy, s.z), 1.0, s.z < 0.0);
    }
    return sum / f32(run.y);
}
// How much of the sky's light arrives at a surface, and of what it mirrors, blurred by a power.
fn live_open(off: vec3<f32>, n: vec3<f32>, r: vec3<f32>, power: f32) -> vec2<f32> {
    if (live_shades.how.x < 0.5) { return vec2<f32>(1.0); }
    var all = vec2<f32>(1e-6);
    var open = vec2<f32>(1e-6);
    for (var i = 0u; i < LIVE_SKIES; i += 1u) {
        let w = live_shades.ways[i];
        let c = dot(n, w.xyz);
        if (c <= 0.0) { continue; }
        // (along the surface its own bend is in the way, and that is no thing to be mirrored)
        let much = w.w * vec2<f32>(c, min(4.0 * c, 1.0) * pow(max(dot(r, w.xyz), 0.0), power));
        let s = live_spot(i, i, LIVE_SIDES.x, off);
        all += much;
        open += much * select(textureSampleCompareLevel(live_sky_maps, live_nearer, s.xy, s.z), 1.0, s.z < 0.0);
    }
    return open / all;
}
// How much of its light from all round a surface has where so much of it is open: where the model
// hides the sky from itself it is seen instead, and gives back light in its colour, as Jimenez and
// others fitted that (Practical Realtime Strategies for Accurate Indirect Occlusion, 2016).
fn live_back(open: f32, color: vec3<f32>) -> vec3<f32> {
    return max(vec3<f32>(open), ((open * (2.0404 * color - 0.3324) + (0.6417 - 4.7951 * color)) * open + (2.7552 * color + 0.6903)) * open);
}
struct Lit { shines: vec3<f32>, scatters: vec3<f32>, };
// The sun, or a lamp, as it is at a place: where to, its radius seen from one away, its light, and
// how much of that arrives slanting.
struct From { to: vec3<f32>, wide: f32, light: vec3<f32>, slant: f32, };
fn live_from(k: u32, at: vec3<f32>) -> From {
    if (k == 0u) { return From(live.sun.xyz, live.more.x, vec3<f32>(live.sun.w), live.more.y); }
    let c = live.lamps[2u * k - 2u];
    let far = max(distance(c.xyz, at), 1e-9);
    return From((c.xyz - at) / far, c.w / far, live.lamps[2u * k - 1u].xyz / max(max(far * far, c.w * c.w), 1e-9), 1.0);
}
// What a surface mirrors towards the eye at `vd`, and what it scatters. One seen from behind has
// no shadows: a hair of the far side of a body may show at its edge, and that is in the dark.
fn live_light(at: vec3<f32>, n: vec3<f32>, front: bool, vd: vec3<f32>, color: vec3<f32>, metal: f32, rough: f32) -> Lit {
    let f0 = mix(vec3<f32>(0.04), color, metal);
    let fres = f0 + (vec3<f32>(1.0) - f0) * pow(1.0 - clamp(dot(n, vd), 0.0, 1.0), 5.0);
    let r = reflect(-vd, n);
    let shin = 2.0 / max(rough * rough, 2e-3);
    let row = clamp(rough, 0.0, 1.0) * f32(LIVE_ROUGH);
    // what of the blur would come from inside the surface, the pictures take from straight ahead
    let inside = 1.0 - live_seen(dot(r, n), row).x;
    var shines = live_sky(mix(live_seen(r.z, row), live_seen(r.z, 0.0), inside));
    var scatters = live_sky(live_seen(n.z, f32(LIVE_ROUGH + 1u)));
    var open = vec2<f32>(1.0);
    if (LIVE_SHADES && front) { open = live_open(at + n * live_shades.how.y, n, r, min(shin, 3.0)); }
    scatters *= live_back(open.x, color);
    let dim = scatters;
    var spots = vec3<f32>(0.0);
    for (var k = 0u; k <= u32(live.more.z); k += 1u) {
        let lamp = live_from(k, at);
        let to = lamp.to;
        let wide = lamp.wide;
        let slant = lamp.slant;
        var light = lamp.light;
        let facing = dot(n, to);
        if (LIVE_SHADES && front && facing > -wide) { light *= live_arrives(k, at + n * live_shades.how.z); }
        scatters += light * slant * live_facing(facing, wide);
        if (facing > 0.0) { spots += light * pow(max(dot(r, to), 0.0), shin) * (shin + 2.0) / 32.0; }
    }
    // (metal that is mirrored gives back the sky alone)
    shines = mix(mix(scatters, dim, metal) * color, shines, open.y) + spots;
    // (metal through and through scatters nothing; between the corners of a triangle 1 may come
    // out a hair less)
    return Lit(shines * fres, select(scatters * color * (vec3<f32>(1.0) - fres), vec3<f32>(0.0), metal > 0.999));
}
// As the pictures show light.
fn live_shown(c: vec3<f32>) -> vec3<f32> {
    let x = c * live.sky_hor.w * 0.8;
    let y = clamp((x * (2.51 * x + 0.03)) / (x * (2.43 * x + 0.59) + 0.14), vec3<f32>(0.0), vec3<f32>(1.0));
    return pow(y, vec3<f32>(1.0 / 2.2));
}
// The corners, as two triangles, of what the model's shadow may lie on of the ground.
fn live_floor(i: u32) -> vec3<f32> {
    let far = vec2<f32>(f32(i & 1u), f32((i + 1u) / 3u % 2u));
    return vec3<f32>(mix(live_shades.floor.xy, live_shades.floor.zw, far), live_shades.how.w);
}
// How bright the ground is shown there against how it would be without the model. (It is in no map
// itself, so its shadows are looked for right on it.)
fn live_ground(at: vec3<f32>) -> vec3<f32> {
    if (!LIVE_SHADES) { return vec3<f32>(1.0); }
    let up = vec3<f32>(0.0, 0.0, 1.0);
    let sky = live_sky(live_seen(1.0, f32(LIVE_ROUGH + 1u)));
    var full = sky;
    // each direction stands for a piece of the sky a quarter wide, seen from one away. What is in
    // the way is at least as far off as the model is, and so its rim is at least so soft
    let off = max(max(live_shades.foot.xy - at.xy, at.xy - live_shades.foot.zw), vec2<f32>(0.0));
    let soft = 0.25 * length(off);
    var open = 0.0;
    for (var i = 0; i < 4; i += 1) {
        let side = vec2<f32>(f32(i & 1), f32(i >> 1u)) - 0.5;
        open += 0.25 * live_open(at + vec3<f32>(side.x * 0.8 - side.y * 0.6, side.x * 0.6 + side.y * 0.8, 0.0) * 1.4 * soft, up, up, 1.0).x;
    }
    var has = sky * live_back(open, live.ground.xyz);
    for (var k = 0u; k <= u32(live.more.z); k += 1u) {
        let lamp = live_from(k, at);
        let light = lamp.light * lamp.slant * live_facing(lamp.to.z, lamp.wide);
        full += light;
        if (lamp.to.z > -lamp.wide) { has += light * live_arrives(k, at); }
    }
    let part = live_shown(has * live.ground.xyz) / max(live_shown(full * live.ground.xyz), vec3<f32>(1e-4));
    // (what is left at the rim of it goes out softly)
    let size = live_shades.floor.zw - live_shades.floor.xy;
    let rim = min(at.xy - live_shades.floor.xy, live_shades.floor.zw - at.xy) / size;
    return mix(vec3<f32>(1.0), clamp(part, vec3<f32>(0.0), vec3<f32>(1.0)), smoothstep(0.0, 0.1, min(rim.x, rim.y)));
}
// What a clear surface adds to what is seen through it, where the light behind it is dimmed to
// `lets` and it gives `own` itself. The view can only add what is shown, not light, and twice the
// light is not shown twice as bright: so it adds what makes the front and the back of a body come
// out right together where the background is behind them.
fn live_adds(lets: vec3<f32>, own: vec3<f32>) -> vec3<f32> {
    let dims = pow(lets, vec3<f32>(1.0 / 2.2));
    let both = live_shown(live.more.w * lets * lets + own * (vec3<f32>(1.0) + lets));
    return max(both - live.sky_top.w * dims * dims, vec3<f32>(0.0)) / (vec3<f32>(1.0) + dims);
}
