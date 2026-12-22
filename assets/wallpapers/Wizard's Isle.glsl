// A tower on an island in a still lake, in smooth layers of mist.
// Part of Backdrift, MIT licensed.
#iUniform color3 Night = color3(0.08, 0.13, 0.30)
#iUniform color3 Dawn = color3(0.98, 0.62, 0.55)
#iUniform color3 Magic = color3(0.45, 0.95, 1.0)
#iUniform float Mist = 1.0 in { 0.0, 2.0 }

const float LAKE = 0.27;

// Mixes the bits of both numbers into one between 0 and 1.
float hash(vec2 p) {
    // The half makes sure that 0 and -0 give the same.
    uvec2 bits = floatBitsToUint(p + 0.5);
    uint mixed = bits.x * 2654435769u;
    mixed = ((mixed ^ (mixed >> 16)) + bits.y) * 3242174889u;
    mixed = (mixed ^ (mixed >> 15)) * 2654435769u;
    return float((mixed ^ (mixed >> 14)) >> 8) / 16777216.0;
}

float noise(vec2 p) {
    vec2 i = floor(p), f = fract(p);
    f = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
    return mix(mix(hash(i), hash(i + vec2(1, 0)), f.x), mix(hash(i + vec2(0, 1)), hash(i + vec2(1, 1)), f.x), f.y);
}

float soft() { return 1.5 / iResolution.y; }
float fill(float d) { return smoothstep(soft(), -soft(), d); }

vec3 sky(vec2 uv) {
    float h = clamp((uv.y - LAKE) / (1.0 - LAKE), 0.0, 1.0);
    vec3 violet = mix(Night, Dawn, 0.45) * vec3(0.95, 0.80, 1.20);
    vec3 col = mix(Dawn * 1.06, violet, smoothstep(0.0, 0.42, h));
    return mix(col, Night, smoothstep(0.30, 1.0, h));
}

float ridge(float x, float size, float seed) {
    float a = noise(vec2(x * size, seed)), b = noise(vec2(x * size * 2.3, seed + 5.0));
    return a * a * 0.8 + 0.22 * b;
}

// How wide the tower is at each height: a slender curve that opens under the roof.
float tower(vec2 p) {
    float body = abs(p.x) - (0.021 + 0.020 * exp(-p.y * 16.0) + 0.012 * smoothstep(0.20, 0.285, p.y));
    body = max(body, max(-p.y, p.y - 0.300));
    float rail = max(abs(p.x) - 0.040, abs(p.y - 0.287) - 0.0045);
    float up = (p.y - 0.300) / 0.125;
    float roof = max(abs(p.x - 0.006 * up * up) - 0.043 * pow(max(1.0 - up, 0.0), 1.45), max(-up, up - 1.0) * 0.1);
    vec2 s = p - vec2(0.034, 0.165);
    float side = max(abs(s.x) - 0.0125, max(-s.y - 0.02 + abs(s.x), s.y - 0.040));
    float hat = max(abs(s.x) - 0.019 * pow(clamp(1.0 - (s.y - 0.040) / 0.052, 0.0, 1.0), 1.3), max(0.040 - s.y, s.y - 0.092));
    return min(min(min(body, rail), min(roof, side)), hat);
}

float lights(vec2 p) {
    float d = 1.0;
    for (int i = 0; i < 4; i++) {
        float n = float(i);
        vec2 q = p - vec2(0.007 * sin(n * 2.4), 0.060 + 0.058 * n);
        d = min(d, length(vec2(q.x, max(abs(q.y) - 0.0045, 0.0))) - 0.0032);
    }
    vec2 q = p - vec2(0.034, 0.182);
    return min(d, length(vec2(q.x, max(abs(q.y) - 0.0035, 0.0))) - 0.0028);
}

vec3 scene(vec2 uv, float wide) {
    vec3 col = sky(uv);
    vec2 star = uv * 90.0;
    float n = hash(floor(star));
    float twinkle = 0.6 + 0.4 * sin(iTime * (0.4 + n) + n * 60.0);
    float dot_size = length(fract(star) - 0.5);
    col += step(0.985, n) * smoothstep(0.14, 0.02, dot_size) * twinkle * smoothstep(0.55, 0.95, uv.y) * 0.8;
    // The sun is about to rise behind the mountains.
    vec2 sun = uv - vec2(-0.30, 0.52);
    col += Dawn * vec3(1.0, 0.85, 0.60) * 0.42 * exp(-length(sun) * 3.4);
    col = mix(col, vec3(1.0, 0.93, 0.82), fill(length(sun) - 0.062) * 0.92);

    // Mountains, from pale and far to dark and near, with mist between them.
    for (int i = 0; i < 5; i++) {
        float k = float(i) / 4.0, seed = float(i) * 13.7 + 22.0;
        float x = uv.x + iTime * 0.0006 * (1.0 + float(i));
        float top = LAKE + mix(0.36, 0.045, pow(k, 0.8)) * (0.35 + 0.95 * ridge(x, mix(2.4, 4.6, k), seed));
        vec3 tint = mix(mix(Dawn, Night, 0.42) * vec3(0.95, 0.88, 1.15), Night * vec3(0.55, 0.75, 0.80), pow(k, 0.75));
        float low = (uv.y - LAKE) / max(top - LAKE, 0.01);
        float haze = Mist * mix(0.65, 0.25, k) * exp(-low * 2.2);
        haze *= 0.75 + 0.5 * noise(vec2(uv.x * 3.0 - iTime * 0.02, seed + uv.y * 6.0));
        tint = mix(tint, Dawn * 0.92 + 0.06, clamp(haze, 0.0, 1.0));
        col = mix(col, tint, fill(uv.y - top));
    }

    // The island, with its tower a little to the right of the middle.
    vec2 p = uv - vec2(0.17, LAKE);
    vec3 dark = Night * vec3(0.42, 0.52, 0.58);
    float land = p.y - 0.062 * exp(-pow(abs(p.x) * 6.2, 2.4)) - 0.010 * noise(vec2(p.x * 46.0, 1.0)) * smoothstep(0.24, 0.10, abs(p.x));
    land = max(land, abs(p.x) - 0.26);
    vec2 orb = p - vec2(0.006, 0.505);
    orb.y -= 0.006 * sin(iTime * 0.8);
    float pulse = 0.85 + 0.15 * sin(iTime * 0.9);
    col += Magic * 0.0011 * pulse / (dot(orb, orb) + 0.0011);
    col += Magic * 0.10 * pulse * exp(-length(orb) * 9.0);
    // Rings of light around the orb.
    for (int i = 0; i < 2; i++) {
        float a = iTime * (0.35 + 0.2 * float(i)) + float(i) * 2.0;
        vec2 r = mat2(cos(0.5 - float(i)), -sin(0.5 - float(i)), sin(0.5 - float(i)), cos(0.5 - float(i))) * orb;
        r.y /= 0.32;
        float band = abs(length(r) - 0.042 - 0.014 * float(i));
        col += Magic * 0.55 * smoothstep(0.0035, 0.0, band) * (0.35 + 0.65 * pow(0.5 + 0.5 * cos(atan(r.y, r.x) - a), 2.0));
    }
    float t = tower(p - vec2(0.0, 0.052));
    vec3 wall = mix(dark, mix(Dawn, Night, 0.55), smoothstep(0.012, -0.030, p.x) * 0.55);
    wall += Magic * 0.16 * smoothstep(0.22, 0.42, p.y);
    col = mix(col, wall, fill(t));
    float lamp = lights(p - vec2(0.0, 0.052));
    vec3 warm = vec3(1.0, 0.80, 0.45);
    col = mix(col, warm, fill(lamp));
    col += warm * 0.16 * exp(-max(lamp, 0.0) * 130.0);
    col = mix(col, vec3(1.0), fill(length(orb) - 0.013) * 0.95);
    // Round trees and pines on the island.
    for (int i = 0; i < 9; i++) {
        float m = float(i), h = hash(vec2(m, 6.0));
        float x = mix(-0.185, 0.185, (m + 0.5 * h) / 8.5);
        if (abs(x) < 0.045) continue;
        float foot = 0.062 * exp(-pow(abs(x) * 6.2, 2.4));
        vec2 q = p - vec2(x + 0.0012 * sin(iTime * 0.7 + m), foot - 0.004);
        float high = 0.040 + 0.035 * h;
        land = min(land, max(abs(q.x) - 0.30 * (high - q.y) * (0.85 + 0.15 * cos(q.y * 420.0)) * 0.8, -q.y));
    }
    col = mix(col, mix(dark, dark * 1.5 + Dawn * 0.05, smoothstep(0.02, 0.07, p.y)), fill(land));

    // A few birds, far away.
    for (int i = 0; i < 5; i++) {
        float m = float(i);
        vec2 at = vec2(mod(iTime * 0.012 + m * 0.060 + 0.35 * hash(vec2(m, 1.0)) * 0.2, wide + 0.4) - wide * 0.5 - 0.2, 0.735 + 0.03 * hash(vec2(m, 2.0)) - 0.012 * abs(m - 2.0));
        vec2 q = (uv - at) / 0.019;
        float flap = 0.55 + 0.45 * sin(iTime * 5.0 + m * 1.9);
        float wing = abs(q.y - flap * (abs(q.x) - 0.55 * q.x * q.x)) - 0.10 * (1.0 - abs(q.x));
        col = mix(col, mix(Night, Dawn, 0.12), smoothstep(0.12, -0.05, wing) * step(abs(q.x), 1.0) * 0.85);
    }
    return col;
}

void mainImage(out vec4 color, in vec2 p) {
    vec2 uv = p / iResolution.y;
    float wide = iResolution.x / iResolution.y;
    uv.x -= wide * 0.5;
    vec3 col;
    if (uv.y >= LAKE) {
        col = scene(uv, wide);
    } else {
        float down = LAKE - uv.y;
        // Long, calm ripples that stretch towards the viewer.
        float far = 1.0 / (down + 0.035);
        float wave = noise(vec2(uv.x * 3.0 * far * 0.25, far * 5.0 + iTime * 0.55)) - 0.5;
        wave += 0.5 * (noise(vec2(uv.x * 9.0 * far * 0.22 + 7.0, far * 11.0 - iTime * 0.8)) - 0.5);
        vec2 mirror = vec2(uv.x + wave * 0.030 * smoothstep(0.0, 0.12, down), LAKE + down * 1.25 + wave * 0.035 * smoothstep(0.0, 0.1, down));
        col = scene(mirror, wide);
        col = mix(col, mix(Night, Dawn, 0.18), 0.22 + 0.45 * smoothstep(0.0, LAKE, down)) * 0.94;
        col += Dawn * 0.10 * smoothstep(0.30, 0.52, wave) * smoothstep(0.0, 0.05, down);
        col = mix(col, Dawn * 0.95, 0.5 * Mist * exp(-down * 60.0));
    }
    // Mist that drifts over the water.
    float bank = noise(vec2(uv.x * 2.2 + iTime * 0.02, 4.0)) * noise(vec2(uv.x * 5.0 - iTime * 0.03, 9.0));
    col = mix(col, Dawn * 0.9 + 0.10, clamp(Mist * bank * 0.9 * exp(-pow((uv.y - LAKE - 0.004) * 38.0, 2.0)), 0.0, 1.0));
    // Fireflies above the shore.
    for (int i = 0; i < 12; i++) {
        float n = float(i);
        vec2 at = vec2(0.17 + 0.42 * (hash(vec2(n, 8.0)) - 0.5) + 0.02 * sin(iTime * 0.3 + n), LAKE + 0.02 + 0.13 * hash(vec2(n, 9.0)) + 0.012 * sin(iTime * 0.5 + n * 3.0));
        vec2 d = uv - at;
        col += Magic * 0.0000075 / (dot(d, d) + 0.000012) * (0.5 + 0.5 * sin(iTime * (0.7 + hash(vec2(n, 5.0))) + n * 2.0));
    }
    col += (hash(p + fract(iTime)) - 0.5) / 255.0;
    color = vec4(col, 1.0);
}
