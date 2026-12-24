// Construct's GPU path tracer: one invocation per pixel, `dims.w` samples per dispatch, added
// to an accumulation buffer (rgb sum, w = samples that missed everything when a solid backdrop
// is set) and tone mapped into the output texture.

struct Params {
    eye: vec4f,
    fwd: vec4f,
    right: vec4f,
    up: vec4f,
    sun: vec4f,
    sky_top: vec4f,
    sky_hor: vec4f,
    ground: vec4f,
    bg: vec4f,
    misc: vec4f,
    lens: vec4f,
    dims: vec4u,
    // lens.z lights: place (w: radius), then strength times the distance squared
    lamps: array<vec4f, 8>,
};

@group(0) @binding(0) var<uniform> p: Params;
@group(0) @binding(1) var<storage, read> tris: array<vec4f>;
@group(0) @binding(2) var<storage, read> nodes: array<vec4f>;
@group(0) @binding(3) var<storage, read> mats: array<vec4u>;
@group(0) @binding(4) var<storage, read_write> acc: array<vec4f>;
@group(0) @binding(5) var out_tex: texture_storage_2d<rgba8unorm, write>;

const TAU: f32 = 6.28318530718;
const BIG: f32 = 3.0e38;

var<private> seed: u32;

fn pcg(v: u32) -> u32 {
    let s = v * 747796405u + 2891336453u;
    let w = ((s >> ((s >> 28u) + 4u)) ^ s) * 277803737u;
    return (w >> 22u) ^ w;
}

fn rnd() -> f32 {
    seed = pcg(seed);
    return f32(seed >> 8u) / 16777216.0;
}

struct Tri {
    t: f32,
    u: f32,
    v: f32,
    i: i32,
};

fn safe_inv(d: vec3f) -> vec3f {
    let e = 1e-20;
    return vec3f(
        select(1.0 / d.x, select(BIG, -BIG, d.x < 0.0), abs(d.x) < e),
        select(1.0 / d.y, select(BIG, -BIG, d.y < 0.0), abs(d.y) < e),
        select(1.0 / d.z, select(BIG, -BIG, d.z < 0.0), abs(d.z) < e),
    );
}

// Nearest triangle along the ray through the bounding-volume hierarchy.
fn trace(o: vec3f, d: vec3f, tmax: f32) -> Tri {
    var best = Tri(tmax, 0.0, 0.0, -1);
    if (p.misc.w < 0.5) {
        return best;
    }
    let inv = safe_inv(d);
    var stack: array<u32, 64>;
    var sp = 1u;
    stack[0] = 0u;
    loop {
        if (sp == 0u) { break; }
        sp -= 1u;
        let ni = stack[sp];
        let a = nodes[ni * 2u];
        let b = nodes[ni * 2u + 1u];
        let t0 = (a.xyz - o) * inv;
        let t1 = (b.xyz - o) * inv;
        let lo = max(max(max(min(t0.x, t1.x), min(t0.y, t1.y)), min(t0.z, t1.z)), 0.0);
        let hi = min(min(min(max(t0.x, t1.x), max(t0.y, t1.y)), max(t0.z, t1.z)), best.t);
        if (lo > hi) { continue; }
        let first = bitcast<u32>(a.w);
        let count = bitcast<u32>(b.w);
        if (count > 0u) {
            for (var i = first; i < first + count; i += 1u) {
                let ta = tris[i * 6u].xyz;
                let e1 = tris[i * 6u + 1u].xyz;
                let e2 = tris[i * 6u + 2u].xyz;
                let pv = cross(d, e2);
                let det = dot(e1, pv);
                if (abs(det) < 1e-12) { continue; }
                let id = 1.0 / det;
                let s = o - ta;
                let u = dot(s, pv) * id;
                if (u < 0.0 || u > 1.0) { continue; }
                let q = cross(s, e1);
                let v = dot(d, q) * id;
                if (v < 0.0 || u + v > 1.0) { continue; }
                let t = dot(e2, q) * id;
                if (t > 0.0 && t < best.t) {
                    best = Tri(t, u, v, i32(i));
                }
            }
        } else if (sp + 2u <= 64u) {
            stack[sp] = first;
            stack[sp + 1u] = first + 1u;
            sp += 2u;
        }
    }
    return best;
}

struct Hit {
    ok: bool,
    ground: bool,
    t: f32,
    n: vec3f,
    color: vec3f,
    metal: f32,
    rough: f32,
    trans: f32,
    pattern: u32,
    // where the pictures on it are described, and how many
    layers: u32,
};

fn hit(o: vec3f, d: vec3f) -> Hit {
    var h: Hit;
    h.ok = false;
    h.ground = false;
    h.t = BIG;
    let tr = trace(o, d, BIG);
    if (tr.i >= 0) {
        let i = u32(tr.i) * 6u;
        let a = tris[i];
        let e1 = tris[i + 1u].xyz;
        let e2 = tris[i + 2u].xyz;
        var n = normalize(tris[i + 3u].xyz * (1.0 - tr.u - tr.v) + tris[i + 4u].xyz * tr.u + tris[i + 5u].xyz * tr.v);
        var gn = normalize(cross(e1, e2));
        if (dot(gn, d) > 0.0) {
            gn = -gn;
            n = -n;
        }
        if (dot(n, gn) <= 0.0) { n = gn; }
        let m = bitcast<u32>(a.w);
        let m0 = bitcast<vec4f>(mats[m * 2u]);
        let m1 = mats[m * 2u + 1u];
        h = Hit(true, false, tr.t, n, m0.xyz, m0.w, bitcast<f32>(m1.x), bitcast<f32>(m1.y), m1.z, m1.w);
    }
    if (p.sky_hor.w > 0.5 && d.z < -1e-6) {
        let t = (p.ground.w - o.z) / d.z;
        let q = o + d * t;
        let far = p.misc.x * 40.0 + length(o.xy);
        if (t > 0.0 && t < h.t && length(q.xy) < far) {
            h = Hit(true, true, t, vec3f(0.0, 0.0, 1.0), p.ground.xyz, 0.0, 0.85, 0.0, 0u, 0u);
        }
    }
    return h;
}

// A pixel of a picture, linear, its colour times how solid it is; over an edge the picture
// again, or its last pixel.
fn pixel(l: vec4u, x: f32, y: f32, again: bool) -> vec4f {
    let n = vec2f(f32(l.y), f32(l.z));
    var q = max(vec2f(x, y), vec2f(0.0));
    if (again) { q = vec2f(x, y) - n * floor(vec2f(x, y) / n); }
    let i = min(u32(q.y), l.z - 1u) * l.y + min(u32(q.x), l.y - 1u);
    let c = unpack4x8unorm(mats[l.x + i / 4u][i % 4u]);
    return vec4f(pow(c.xyz, vec3f(2.2)), 1.0) * c.w;
}

// The pictures at q over a hit's colour, as Cover and Layer in picture.rs: those laid on are
// paint, neither metal nor clear. One loop over the sides a cover is seen from (a layer has one)
// and one over the four nearest pixels, so that the program holds the sampling once.
fn lay(h0: Hit, q: vec3f) -> Hit {
    var h = h0;
    for (var k = 0u; k < (h.layers & 255u); k += 1u) {
        let i = (h.layers >> 8u) + 6u * k;
        let o = bitcast<vec4f>(mats[i]);
        let across = bitcast<vec4f>(mats[i + 1u]);
        let up = bitcast<vec4f>(mats[i + 2u]);
        let out = bitcast<vec4f>(mats[i + 3u]);
        let turn = bitcast<vec4f>(mats[i + 4u]);
        let pic = mats[i + 5u];
        let all_over = o.w < 0.0;
        let d = q - o.xyz;
        var at = vec2f(dot(d, across.xyz) - across.w, dot(d, up.xyz) - up.w);
        if (o.w > 0.0) {
            at.x = atan2(dot(d, across.xyz), dot(d, out.xyz)) * o.w - across.w;
            at.x -= round(at.x / (TAU * o.w)) * TAU * o.w;
        }
        // how much of each side, and which way right is on it
        var share = vec3f(out.w, 0.0, 0.0);
        var right = vec3f(0.0);
        if (all_over) {
            share = pow(abs(h.n), vec3f(8.0));
            share /= share.x + share.y + share.z;
            right = select(vec3f(1.0), vec3f(-1.0), h.n < vec3f(0.0)) * vec3f(q.y, -q.x, q.x);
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
            let s = v * vec2f(f32(pic.y), f32(pic.z)) - 0.5;
            let b = floor(s);
            let f = s - b;
            var near = vec4f(0.0);
            for (var m = 0u; m < 4u; m += 1u) {
                let step = vec2f(f32(m & 1u), f32(m >> 1u));
                let w = mix(vec2f(1.0) - f, f, step);
                near += pixel(pic, b.x + step.x, b.y + step.y, all_over) * (w.x * w.y);
            }
            c += near * share[side];
        }
        h.color = c.xyz + h.color * (1.0 - c.w);
        if (!all_over) {
            h.metal *= 1.0 - c.w;
            h.trans *= 1.0 - c.w;
        }
    }
    return h;
}

fn sky(d: vec3f) -> vec3f {
    let h = clamp(d.z, -1.0, 1.0);
    if (h < 0.0) { return p.sky_hor.xyz * 0.55; }
    return mix(p.sky_hor.xyz, p.sky_top.xyz, pow(h, 0.6));
}

fn basis_t(n: vec3f) -> vec3f {
    let a = select(vec3f(1.0, 0.0, 0.0), vec3f(0.0, 1.0, 0.0), abs(n.x) > 0.9);
    return normalize(cross(n, a));
}

fn cosine_dir(n: vec3f) -> vec3f {
    let u1 = rnd();
    let u2 = rnd();
    let r = sqrt(u1);
    let phi = TAU * u2;
    let t = basis_t(n);
    let b = cross(n, t);
    return normalize(t * (r * cos(phi)) + b * (r * sin(phi)) + n * sqrt(max(1.0 - u1, 0.0)));
}

fn sun_dir() -> vec3f {
    let s = p.sun.xyz;
    let t = basis_t(s);
    let b = cross(s, t);
    let rad = p.sky_top.w * sqrt(rnd());
    let phi = TAU * rnd();
    return normalize(s + t * (rad * cos(phi)) + b * (rad * sin(phi)));
}

fn glossy_dir(r: vec3f, n: vec3f, rough: f32) -> vec3f {
    if (rough < 0.01) { return r; }
    let e = 2.0 / max(rough * rough, 1e-4) - 2.0;
    let cos_t = pow(rnd(), 1.0 / (e + 1.0));
    let sin_t = sqrt(max(1.0 - cos_t * cos_t, 0.0));
    let phi = TAU * rnd();
    let t = basis_t(r);
    let b = cross(r, t);
    let d = normalize(t * (sin_t * cos(phi)) + b * (sin_t * sin(phi)) + r * cos_t);
    return select(d, r, dot(d, n) <= 0.0);
}

// Light let through towards a light `far` away: 0 behind opaque bodies, tinted through clear ones.
fn transmittance(o0: vec3f, d: vec3f, eps: f32, far0: f32) -> vec3f {
    var o = o0;
    var far = far0;
    var tr = vec3f(1.0);
    for (var k = 0; k < 8; k += 1) {
        let h = trace(o, d, far);
        if (h.i < 0) { return tr; }
        let m = bitcast<u32>(tris[u32(h.i) * 6u].w);
        let m0 = bitcast<vec4f>(mats[m * 2u]);
        let tm = bitcast<f32>(mats[m * 2u + 1u].y);
        if (tm <= 0.0) { return vec3f(0.0); }
        tr *= mix(m0.xyz, vec3f(1.0), 0.5) * sqrt(tm);
        if (max(tr.x, max(tr.y, tr.z)) < 0.01) { return vec3f(0.0); }
        o += d * (h.t + eps);
        far -= h.t + eps;
    }
    return tr;
}

// How bright light k is at a point `far` away from it, facing it.
fn lamp_at(k: u32, far: f32) -> vec3f {
    let r = p.lamps[2u * k].w;
    return p.lamps[2u * k + 1u].xyz / max(max(far * far, r * r), 1e-9);
}

fn mean(v: vec3f) -> f32 {
    return (v.x + v.y + v.z) / 3.0;
}

// The sun and the other lights on a surface: what it scatters of each, from a point of its disc,
// or with `shin` above 0 their highlights round `rd`, from the middle. One loop for all of them,
// as a ray towards a light is much of the program wherever it is written.
fn lit(po: vec3f, n: vec3f, eps: f32, rd: vec3f, shin: f32) -> vec3f {
    var sum = vec3f(0.0);
    let shine = shin > 0.0;
    for (var k = 0u; k <= u32(p.lens.z); k += 1u) {
        var to = p.sun.xyz;
        var far = BIG;
        var light = vec3f(p.sun.w);
        if (k > 0u) {
            let c = p.lamps[2u * k - 2u];
            to = c.xyz - po;
            if (!shine) {
                let t = basis_t(normalize(to));
                let b = cross(normalize(to), t);
                let rad = c.w * sqrt(rnd());
                let phi = TAU * rnd();
                to = c.xyz + t * (rad * cos(phi)) + b * (rad * sin(phi)) - po;
            }
            far = length(to);
            to /= far;
            light = lamp_at(k - 1u, far);
        } else if (!shine) {
            to = sun_dir();
        }
        var much = dot(n, to);
        if (shine) {
            much = pow(max(dot(rd, to), 0.0), shin) * (shin + 2.0) / 8.0;
        }
        if (much > select(0.0, 1e-4, shine)) {
            var through = transmittance(po, to, eps, far);
            if (shine) {
                much *= 0.25;
                if (k == 0u) { through = vec3f(mean(through)); }
            }
            sum += through * light * much;
        }
    }
    return sum;
}

// One path from the camera. w = 1 when a solid backdrop is set and the ray misses everything.
fn radiance(o0: vec3f, d0: vec3f) -> vec4f {
    var o = o0;
    var d = d0;
    var thr = vec3f(1.0);
    var col = vec3f(0.0);
    let eps = p.misc.x * 2e-5 + 1e-5;
    for (var bounce = 0; bounce < 6; bounce += 1) {
        var h = hit(o, d);
        if (!h.ok) {
            if (bounce == 0 && p.bg.w > 0.5) { return vec4f(0.0, 0.0, 0.0, 1.0); }
            col += thr * sky(d);
            break;
        }
        let pt = o + d * h.t;
        let po = pt + h.n * eps;
        if (h.pattern > 0u) {
            let pr = pattern_shade(h.pattern, pt, h.n, h.color, h.rough, p.misc.x);
            h.color = pr.xyz;
            h.rough = pr.w;
        }
        h = lay(h, pt);
        let cosv = clamp(dot(-d, h.n), 0.0, 1.0);
        // what is left for the light that the surface scatters, or the highlight of one that shines
        var rest = vec3f(1.0);
        var rd = vec3f(0.0);
        var shin = 0.0;
        if (h.ground) {
            let k = p.misc.y;
            if (k > 0.0) {
                let fres = max(k * (0.04 + 0.96 * pow(1.0 - cosv, 5.0)), 0.35 * k);
                if (rnd() < fres) {
                    o = po;
                    d = reflect(d, h.n);
                    continue;
                }
            }
        } else {
            let f0 = mix(vec3f(0.04), h.color, h.metal);
            let fres = f0 + (vec3f(1.0) - f0) * pow(1.0 - cosv, 5.0);
            let ps = clamp(mix(mean(fres), 1.0, h.metal), 0.04, 1.0);
            if (rnd() < ps) {
                // a reflection, blurred by roughness, with the sun's own highlight
                thr *= fres / ps;
                rd = reflect(d, h.n);
                shin = 2.0 / max(h.rough * h.rough, 2e-3);
            } else {
                rest = (vec3f(1.0) - fres) / (1.0 - ps);
                if (h.trans > 0.0 && rnd() < h.trans) {
                    // clear bodies let what lies behind through, tinted
                    thr *= rest * mix(h.color, vec3f(1.0), 0.5);
                    o = pt - h.n * eps;
                    continue;
                }
            }
        }
        if (shin == 0.0) { thr *= rest * h.color; }
        col += thr * lit(po, h.n, eps, rd, shin);
        o = po;
        if (shin > 0.0) {
            d = glossy_dir(rd, h.n, h.rough);
        } else {
            d = cosine_dir(h.n);
        }
        // Russian roulette after a few bounces keeps long paths cheap but unbiased
        if (bounce >= 2) {
            let q = clamp(max(thr.x, max(thr.y, thr.z)), 0.05, 0.95);
            if (rnd() > q) { break; }
            thr /= q;
        }
    }
    return vec4f(col, 0.0);
}

fn aces(x0: f32) -> f32 {
    let x = x0 * 0.8;
    return clamp((x * (2.51 * x + 0.03)) / (x * (2.43 * x + 0.59) + 0.14), 0.0, 1.0);
}

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) gid: vec3u) {
    let w = p.dims.x;
    let h = p.dims.y;
    if (gid.x >= w || gid.y >= h) { return; }
    let idx = gid.y * w + gid.x;
    var a = acc[idx];
    for (var k = 0u; k < p.dims.w; k += 1u) {
        let n = p.dims.z + k;
        seed = pcg(idx * 1973u + pcg(n * 9277u + 26699u));
        let sx = ((f32(gid.x) + rnd()) / f32(w) * 2.0 - 1.0) * p.right.w * p.fwd.w;
        let sy = (1.0 - (f32(gid.y) + rnd()) / f32(h) * 2.0) * p.fwd.w;
        var o = p.eye.xyz;
        var d = p.fwd.xyz;
        if (p.up.w > 0.5) {
            o = o + p.right.xyz * sx + p.up.xyz * sy;
        } else {
            d = normalize(d + p.right.xyz * sx + p.up.xyz * sy);
            if (p.lens.x > 0.0) {
                // a thin lens: rays from across its disc meet at the focus distance
                let fp = o + d * (p.lens.y / dot(d, p.fwd.xyz));
                let rr = p.lens.x * sqrt(rnd());
                let phi = TAU * rnd();
                o = o + p.right.xyz * (rr * cos(phi)) + p.up.xyz * (rr * sin(phi));
                d = normalize(fp - o);
            }
        }
        var c = radiance(o, d);
        // guard the sum against the odd invalid value
        if (!(c.x == c.x && c.y == c.y && c.z == c.z) || max(c.x, max(c.y, c.z)) > 1e4) {
            c = vec4f(min(c.xyz, vec3f(1e4)), c.w);
            if (!(c.x == c.x && c.y == c.y && c.z == c.z)) { c = vec4f(0.0, 0.0, 0.0, c.w); }
        }
        a += c;
    }
    acc[idx] = a;
    let total = f32(p.dims.z + p.dims.w);
    let hits = total - a.w;
    var lit = vec3f(0.0);
    if (hits > 0.0) {
        let c = a.xyz / hits * p.misc.z;
        lit = pow(vec3f(aces(c.x), aces(c.y), aces(c.z)), vec3f(1.0 / 2.2));
    }
    let f = a.w / total;
    let rgb = lit * (1.0 - f) + clamp(p.bg.xyz, vec3f(0.0), vec3f(1.0)) * f;
    textureStore(out_tex, vec2i(i32(gid.x), i32(gid.y)), vec4f(rgb, 1.0));
}
