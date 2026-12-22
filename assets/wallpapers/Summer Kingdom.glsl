// Tall clouds over a green kingdom, in the style of a painted animated film.
// Part of Backdrift, MIT licensed.
#iUniform color3 Sky = color3(0.13, 0.42, 0.86)
#iUniform color3 Meadow = color3(0.40, 0.66, 0.27)
#iUniform color3 Roofs = color3(0.20, 0.36, 0.72)
#iUniform float Wind = 1.0 in { 0.0, 3.0 }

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
    f = f * f * (3.0 - 2.0 * f);
    return mix(mix(hash(i), hash(i + vec2(1, 0)), f.x), mix(hash(i + vec2(0, 1)), hash(i + vec2(1, 1)), f.x), f.y);
}

float fbm(vec2 p) {
    float sum = 0.0, part = 0.5;
    for (int i = 0; i < 4; i++) {
        sum += part * noise(p);
        p = mat2(1.6, 1.2, -1.2, 1.6) * p + 3.1;
        part *= 0.5;
    }
    return sum;
}

float soft() { return 1.5 / iResolution.y; }
float fill(float d) { return smoothstep(soft(), -soft(), d); }
float box(vec2 p, vec2 size) { vec2 d = abs(p) - size; return max(d.x, d.y); }
float cone(vec2 p, float wide, float high) { return max(abs(p.x) - wide * (1.0 - p.y / high), -p.y) * 0.9; }

// Piles of round puffs. Returns how far inside, and how much light falls there.
vec2 puffs(vec2 p, float seed, float size) {
    float best = -1.0, light = 0.0, sum = 0.0;
    float cell = floor(p.x / size);
    for (int i = -2; i <= 2; i++) {
        float id = cell + float(i);
        float pile = smoothstep(0.30, 0.80, noise(vec2(id * 0.21 + seed, seed)));
        if (pile < 0.05) continue;
        for (int k = 0; k < 4; k++) {
            float level = float(k);
            float n = hash(vec2(id + seed, level + 0.7)), m = hash(vec2(id - seed, level + 4.3));
            float r = size * (0.92 - 0.13 * level) * (0.65 + 0.35 * n) * (0.45 + 0.55 * pile);
            vec2 at = vec2((id + 0.5 + 0.8 * (m - 0.5)) * size, size * 0.42 * level * pile * (0.9 + 0.2 * n));
            vec2 d = (p - at) / r;
            float inside = 1.0 - length(d);
            best = max(best, inside);
            // Puffs flow into each other instead of ending at a hard line.
            float weight = exp(inside * 4.5);
            light += weight * dot(d, vec2(-0.42, 0.90));
            sum += weight;
        }
    }
    return vec2(best, light / max(sum, 0.0001));
}

// Round bumps, like the edge of a cauliflower.
vec2 bumps(vec2 p) {
    vec2 i = floor(p), push = vec2(0.0);
    float near = 1.0;
    for (int y = -1; y <= 1; y++) {
        for (int x = -1; x <= 1; x++) {
            vec2 c = i + vec2(x, y);
            vec2 d = p - c - 0.5 - 0.6 * (vec2(hash(c), hash(c + 5.0)) - 0.5);
            if (dot(d, d) < near) { near = dot(d, d); push = d; }
        }
    }
    return vec2(1.0 - near, dot(push, vec2(-0.42, 0.90)));
}

vec3 clouds(vec3 col, vec2 uv, float base, float size, float seed, float speed, float haze) {
    vec2 p = vec2(uv.x + iTime * 0.0022 * speed * (0.4 + 0.6 * Wind), uv.y - base);
    if (p.y < -size || p.y > size * 3.4) return col;
    p += (vec2(noise(p * 1.4 / size + seed), noise(p * 1.4 / size + seed + 9.0)) - 0.5) * size * 0.55;
    vec2 c = puffs(p, seed, size);
    if (c.x < -0.4) return col;
    vec2 large = bumps(p * 3.4 / size), small = bumps(p * 8.0 / size + 3.0);
    float inside = c.x + 0.26 * (large.x - 0.72) + 0.12 * (small.x - 0.72);
    // Three flat tones with soft, painted edges.
    float light = c.y + 0.16 * large.y + 0.12 * p.y / size;
    vec3 tone = mix(vec3(0.60, 0.72, 0.91), vec3(0.80, 0.88, 0.98), smoothstep(-0.26, -0.18, light));
    tone = mix(tone, vec3(1.0, 0.99, 0.96), smoothstep(0.00, 0.07, light));
    tone = mix(tone, vec3(0.74, 0.87, 0.98), haze + 0.5 * smoothstep(size * 0.6, -size * 0.3, p.y));
    return mix(col, tone, smoothstep(0.0, 0.05, inside) * smoothstep(-size * 0.7, size * 0.15, p.y));
}

float ground(float x, float base, float high, float size, float seed) {
    return base + high * (0.55 * sin(x * size + seed) + 0.45 * sin(x * size * 0.43 + seed * 2.7));
}

// Light that runs over the grass with the wind.
vec3 grass(vec3 tint, vec2 uv, float top, float scale, float seed) {
    float depth = (top - uv.y) * scale;
    vec2 p = vec2(uv.x * scale, depth * 2.6);
    float gust = fbm(p * 0.9 - vec2(iTime * 0.16 * Wind, iTime * 0.03) + seed);
    float blade = noise(vec2(uv.x * 190.0 + 3.0 * sin(uv.y * 30.0), uv.y * 42.0) * sqrt(scale) * 0.6);
    vec3 col = mix(tint * vec3(0.62, 0.78, 0.78), tint, smoothstep(0.30, 0.42, gust + 0.10 * blade));
    col = mix(col, tint * 1.10 + vec3(0.09, 0.05, 0.0), smoothstep(0.55, 0.62, gust + 0.14 * blade));
    return mix(col, tint * 1.12 + 0.08, smoothstep(0.03, 0.0, top - uv.y) * 0.55);
}

vec3 castle(vec3 col, vec2 p) {
    vec3 wall = vec3(0.98, 0.96, 0.92), shade = vec3(0.70, 0.76, 0.90);
    vec4 towers[7] = vec4[7](
        vec4(0.00, 0.155, 0.0170, 0.070), vec4(-0.040, 0.105, 0.0120, 0.050), vec4(0.043, 0.118, 0.0125, 0.054),
        vec4(-0.085, 0.070, 0.0140, 0.042), vec4(0.090, 0.075, 0.0130, 0.044), vec4(-0.020, 0.200, 0.0075, 0.045),
        vec4(0.128, 0.045, 0.0120, 0.034));
    float keep = box(p - vec2(0.005, 0.030), vec2(0.105, 0.034));
    float teeth = box(vec2(mod(p.x, 0.012) - 0.006, p.y - 0.067), vec2(0.0035, 0.005));
    keep = min(keep, max(teeth, abs(p.x - 0.005) - 0.105));
    for (int i = 0; i < 7; i++) {
        vec4 t = towers[i];
        vec2 q = p - vec2(t.x, 0.0);
        float body = min(box(q - vec2(0.0, t.y * 0.5), vec2(t.z, t.y * 0.5)), box(q - vec2(0.0, t.y), vec2(t.z * 1.22, 0.006)));
        col = mix(col, q.x > t.z * 0.25 ? shade : wall, fill(body));
        float window = min(box(q - vec2(-t.z * 0.2, t.y - 0.022), vec2(0.0018, 0.005)), box(q - vec2(-t.z * 0.2, t.y - 0.05), vec2(0.0018, 0.005)));
        col = mix(col, vec3(0.32, 0.40, 0.58), fill(window));
        vec2 r = q - vec2(0.0, t.y + 0.005);
        col = mix(col, q.x > t.z * 0.2 ? Roofs * 0.72 : Roofs * 1.12 + 0.05, fill(cone(r, t.z * 1.4, t.w)));
        vec2 f = r - vec2(0.0, t.w);
        col = mix(col, vec3(0.4, 0.4, 0.5), fill(box(f - vec2(0.0, 0.006), vec2(0.0007, 0.010))));
        float wave = 0.0022 * sin(f.x * 260.0 - iTime * 5.0 * Wind + t.x * 90.0);
        float flag = max(box(f - vec2(0.012, 0.011 + wave), vec2(0.012, 0.0045)), 0.0);
        col = mix(col, vec3(0.94, 0.32, 0.28), step(flag, 0.0) * step(0.0, f.x) * step(float(i), 2.5));
    }
    col = mix(col, p.x > 0.05 ? shade : wall * 0.96, fill(keep));
    float gate = max(length((p - vec2(0.0, 0.014)) * vec2(1.0, 0.8)) - 0.011, -p.y);
    return mix(col, vec3(0.36, 0.28, 0.30), fill(gate));
}

vec3 mill(vec3 col, vec2 p) {
    float body = max(abs(p.x) - 0.040 + p.y * 0.095, max(-p.y - 0.02, p.y - 0.150));
    col = mix(col, p.x > 0.006 ? vec3(0.72, 0.70, 0.78) : vec3(0.99, 0.95, 0.87), fill(body));
    col = mix(col, vec3(0.45, 0.30, 0.25), fill(max(box(p - vec2(-0.004, 0.012), vec2(0.009, 0.020)), 0.0)));
    col = mix(col, vec3(0.35, 0.42, 0.55), fill(box(p - vec2(-0.006, 0.075), vec2(0.006, 0.008))));
    col = mix(col, p.x > 0.006 ? vec3(0.62, 0.25, 0.20) : vec3(0.86, 0.38, 0.28), fill(cone(p - vec2(0.0, 0.148), 0.034, 0.045)));
    vec2 s = p - vec2(0.0, 0.142);
    float a = iTime * 0.35 * Wind + 0.4;
    s = mat2(cos(a), -sin(a), sin(a), cos(a)) * s;
    if (abs(s.x) > abs(s.y)) s = vec2(-s.y, s.x);
    s *= sign(s.y);
    float sail = box(s - vec2(0.0095, 0.072), vec2(0.0085, 0.046));
    col = mix(col, vec3(1.0, 0.97, 0.90), fill(sail) * 0.9);
    col = mix(col, vec3(0.42, 0.29, 0.24), fill(abs(sail) - 0.0009));
    return mix(col, vec3(0.42, 0.29, 0.24), fill(min(box(s - vec2(0.0, 0.06), vec2(0.0014, 0.06)), length(s) - 0.005)));
}

vec3 trees(vec3 col, vec2 uv, float base, float size, float seed, vec3 tint) {
    for (int i = -1; i <= 1; i++) {
        float id = floor(uv.x / size) + float(i);
        float n = hash(vec2(id, seed));
        if (n < 0.45) continue;
        vec2 at = vec2((id + 0.3 + 0.4 * hash(vec2(id, seed + 1.0))) * size, 0.0);
        at.y = base + size * 0.16;
        vec2 p = (uv - at) / size;
        p.x += 0.02 * sin(iTime * 1.1 * Wind + id) * max(p.y + 0.2, 0.0);
        float bumps = 0.10 * (noise(p * 9.0 + id) - 0.5);
        float d = min(length(p * vec2(1.0, 1.15)) - 0.24 * n - 0.05, length((p - vec2(0.13, -0.04)) * vec2(1.0, 1.2)) - 0.18 * n) + bumps;
        float light = dot(p, vec2(-0.6, 0.8)) + 0.22 * (noise(p * 10.0 + id) - 0.5);
        vec3 leaf = mix(tint * vec3(0.32, 0.48, 0.55), tint * vec3(0.55, 0.72, 0.55), smoothstep(-0.09, -0.05, light));
        leaf = mix(leaf, tint * 0.98, smoothstep(0.07, 0.11, light));
        col = mix(col, leaf, smoothstep(0.012, -0.012, d));
    }
    return col;
}

void mainImage(out vec4 color, in vec2 p) {
    vec2 uv = p / iResolution.y;
    float wide = iResolution.x / iResolution.y;
    uv.x -= wide * 0.5;
    vec3 col = mix(vec3(0.70, 0.90, 0.98), Sky, smoothstep(0.30, 1.0, uv.y));
    col = mix(col, Sky * vec3(0.62, 0.72, 0.86), smoothstep(0.8, 1.35, uv.y) * 0.6);
    float wisp = fbm(vec2(uv.x * 1.3 + iTime * 0.004 * Wind, uv.y * 7.0) + 20.0);
    col = mix(col, vec3(1.0), smoothstep(0.52, 0.75, wisp) * 0.35 * smoothstep(0.6, 0.9, uv.y));
    col = clouds(col, uv, 0.44, 0.150, 2.0, 1.0, 0.10);
    col = clouds(col, uv, 0.385, 0.075, 17.0, 1.7, 0.30);

    float far = ground(uv.x, 0.405, 0.022, 4.6, 1.0) + 0.012 * fbm(uv.xx * 9.0);
    vec3 blue = vec3(0.46, 0.66, 0.84);
    col = mix(col, mix(vec3(0.66, 0.84, 0.90), blue, smoothstep(0.33, 0.44, uv.y)), fill(uv.y - far));

    float hill = 0.355 + 0.085 * exp(-pow((uv.x - 0.20) * 3.6, 2.0)) + 0.012 * sin(uv.x * 7.0);
    col = castle(col, (uv - vec2(0.20, 0.425)) * 0.92);
    vec3 pale = mix(Meadow, vec3(0.60, 0.80, 0.80), 0.42);
    if (uv.y < hill + 0.01) col = mix(col, grass(pale, uv, hill, 2.6, 3.0), fill(uv.y - hill));
    col = trees(col, uv, hill - 0.022, 0.085, 8.0, pale);

    float mid = ground(uv.x, 0.255, 0.040, 2.3, 4.2);
    col = mill(col, (uv - vec2(-0.52, ground(-0.52, 0.255, 0.040, 2.3, 4.2))) * 0.95);
    vec3 fresh = mix(Meadow, vec3(0.60, 0.80, 0.75), 0.14);
    if (uv.y < mid + 0.01) col = mix(col, grass(fresh, uv, mid, 1.7, 7.0), fill(uv.y - mid));
    col = trees(col, uv, mid - 0.050, 0.26, 21.0, fresh);

    float near = ground(uv.x, 0.105, 0.035, 1.7, 0.6);
    if (uv.y < near + 0.01) {
        vec3 lawn = grass(Meadow, uv, near, 1.0, 11.0);
        // Flowers.
        vec2 g = uv * vec2(34.0, 52.0);
        vec2 id = floor(g);
        vec2 f = fract(g) - 0.5 - 0.3 * (vec2(hash(id), hash(id + 7.0)) - 0.5);
        float kind = hash(id + 3.0);
        float bloom = smoothstep(0.17, 0.12, length(f * vec2(1.0, 0.9))) * step(0.86, kind) * smoothstep(0.0, 0.03, near - uv.y);
        vec3 petal = kind > 0.95 ? vec3(1.0, 0.86, 0.35) : vec3(1.0, 0.97, 0.98);
        col = mix(col, mix(lawn, petal, bloom), fill(uv.y - near));
    }
    // Petals on the wind.
    for (int i = 0; i < 14; i++) {
        float n = float(i), speed = 0.035 + 0.03 * hash(vec2(n, 1.0));
        vec2 at = vec2(fract(hash(vec2(n, 2.0)) + iTime * speed * Wind / wide) * (wide + 0.1) - wide * 0.5 - 0.05,
                       0.12 + 0.62 * hash(vec2(n, 3.0)) + 0.035 * sin(iTime * 0.7 + n * 2.0));
        float turn = iTime * (0.6 + hash(vec2(n, 4.0))) + n;
        vec2 d = mat2(cos(turn), -sin(turn), sin(turn), cos(turn)) * (uv - at);
        d.y /= 0.35 + 0.3 * abs(sin(turn * 1.3));
        col = mix(col, vec3(1.0, 0.86, 0.90), smoothstep(0.0062, 0.0045, length(d)));
    }
    color = vec4(col, 1.0);
}
