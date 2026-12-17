// Procedural surface textures (wood, brushed metal, carbon fibre, speckle), worked out from the
// surface position. Pattern ids: 0 none, 1 wood, 2 brushed, 3 carbon, 4 speckle.

fn hash3(x: i32, y: i32, z: i32) -> f32 {
    let h = (bitcast<u32>(x) * 73856093u) ^ (bitcast<u32>(y) * 19349663u) ^ (bitcast<u32>(z) * 83492791u);
    let s = h * 747796405u + 2891336453u;
    let w = ((s >> ((s >> 28u) + 4u)) ^ s) * 277803737u;
    return f32(((w >> 22u) ^ w) >> 8u) / 16777216.0;
}

fn noise(q: vec3f) -> f32 {
    let i = floor(q);
    let f = q - i;
    let u = f * f * (vec3f(3.0) - 2.0 * f);
    let x = i32(i.x);
    let y = i32(i.y);
    let z = i32(i.z);
    return mix(
        mix(mix(hash3(x, y, z), hash3(x + 1, y, z), u.x), mix(hash3(x, y + 1, z), hash3(x + 1, y + 1, z), u.x), u.y),
        mix(mix(hash3(x, y, z + 1), hash3(x + 1, y, z + 1), u.x), mix(hash3(x, y + 1, z + 1), hash3(x + 1, y + 1, z + 1), u.x), u.y),
        u.z);
}

fn fbm(q: vec3f) -> f32 {
    return clamp(noise(q) * 0.57 + noise(q * 2.03) * 0.29 + noise(q * 4.07) * 0.14, 0.0, 1.0);
}

// The same procedural textures as the CPU tracer's pattern_shade: colour (xyz), roughness (w).
// Shared by the path tracer and the app's viewport shader.
fn pattern_shade(kind: u32, q0: vec3f, n: vec3f, color: vec3f, rough: f32, extent: f32) -> vec4f {
    if (kind == 1u) {
        let ring = max(extent / 45.0, 1.2);
        let q = q0 / ring;
        let r = sqrt(q.y * q.y + q.z * q.z) + 1.4 * fbm(vec3f(q.x * 0.08, q.y * 0.6, q.z * 0.6));
        let t = fract(r);
        let late = smoothstep(0.0, 0.12, t) * (1.0 - smoothstep(0.45, 0.8, t));
        let fibre = noise(vec3f(q.x * 0.15, q.y * 9.0, q.z * 9.0));
        return vec4f(color * (1.12 - 0.42 * late) * (0.94 + 0.12 * fibre), rough);
    }
    if (kind == 2u) {
        let w = max(extent / 2500.0, 0.01);
        let s = fbm(vec3f(q0.x / (w * 300.0), q0.y / w, q0.z / w));
        return vec4f(color * (0.95 + 0.1 * s), clamp(rough * (0.75 + 0.5 * s), 0.02, 1.0));
    }
    if (kind == 3u) {
        let cell = max(extent / 60.0, 3.0);
        let a = abs(n);
        var uv = q0.yz;
        if (a.z >= a.x && a.z >= a.y) { uv = q0.xy; } else if (a.y >= a.x) { uv = q0.xz; }
        uv = uv / cell;
        let across = ((i32(floor(uv.x)) + i32(floor(uv.y))) & 1) == 0;
        let side = select(fract(uv.x), fract(uv.y), across);
        let tow = sin(3.14159265 * side);
        let sheen = select(0.72, 1.0, across);
        return vec4f(color * (0.45 + 0.9 * tow * sheen), clamp(rough * (1.6 - tow), 0.05, 1.0));
    }
    if (kind == 4u) {
        let s = max(extent / 400.0, 0.15);
        let m = fbm(q0 / (s * 12.0));
        let fleck = select(1.0, 0.78, noise(q0 / s) > 0.84);
        return vec4f(color * (0.84 + 0.3 * m) * fleck, rough);
    }
    return vec4f(color, rough);
}
