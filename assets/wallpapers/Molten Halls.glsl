// A slow walk through a cave of dark pillars and lava, in the chunky style of old adventure games.
// Part of Backdrift, MIT licensed.
#iUniform color3 Lava = color3(1.0, 0.42, 0.08)
#iUniform float Walk = 0.5 in { 0.0, 2.0 }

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
    vec2 i = floor(p);
    vec2 f = fract(p);
    f = f * f * (3.0 - 2.0 * f);
    return mix(mix(hash(i), hash(i + vec2(1.0, 0.0)), f.x),
               mix(hash(i + vec2(0.0, 1.0)), hash(i + vec2(1.0, 1.0)), f.x), f.y);
}

float facets(vec2 p) {
    vec2 i = floor(p);
    vec2 f = p - i;
    float a = hash(i);
    float b = hash(i + vec2(1.0, 0.0));
    float c = hash(i + vec2(0.0, 1.0));
    float d = hash(i + vec2(1.0, 1.0));
    return f.x + f.y < 1.0 ? a + (b - a) * f.x + (c - a) * f.y
                           : d + (c - d) * (1.0 - f.x) + (b - d) * (1.0 - f.y);
}

float sides(vec2 p, float n) {
    float part = 6.28318 / n;
    float a = mod(atan(p.y, p.x), part) - part * 0.5;
    return length(p) * cos(a);
}

// How far the path is from the middle at this depth.
float path(float z) {
    return sin(z * 0.16) * 1.6 + sin(z * 0.07) * 1.2;
}

// x: distance, y: 1 rock, 2 lava, 3 pillar.
vec2 scene(vec3 p) {
    float away = abs(p.x - path(p.z));
    // A path of rock with lava on both sides, and islands further away.
    float bank = 0.35 * facets(p.xz * 0.9) + 0.45 - smoothstep(0.9, 1.9, away) * 1.1;
    bank += smoothstep(2.8, 5.5, away) * 1.2 * facets(p.xz * 0.45 + 9.0);
    vec2 best = vec2((p.y - bank) * 0.6, 1.0);
    if (p.y < best.x) best = vec2(p.y, 2.0);

    float ceiling = (5.2 - 1.9 * facets(p.xz * 0.55 + 40.0) - p.y) * 0.7;
    if (ceiling < best.x) best = vec2(ceiling, 1.0);

    // One pillar in every cell of 4.6, unless it stands on the path.
    vec2 cell = floor(p.xz / 4.6);
    vec2 middle = (cell + 0.3 + 0.4 * vec2(hash(cell), hash(cell + 3.7))) * 4.6;
    if (abs(middle.x - path(middle.y)) > 2.3) {
        vec3 q = vec3(p.x - middle.x, p.y, p.z - middle.y);
        float thick = 0.42 + 0.30 * hash(cell + 8.1) + 0.05 * (q.y - 2.4) * (q.y - 2.4);
        float pillar = (sides(q.xz, 6.0) - thick) * 0.75;
        if (pillar < best.x) best = vec2(pillar, 3.0);
    }
    return best;
}

vec3 slope(vec3 p) {
    vec3 sum = vec3(0.0);
    // Starting at iFrame keeps the compiler from writing the scene out four times.
    for (int i = min(iFrame, 0); i < 4; i++) {
        vec3 e = vec3(i == 0 || i == 3 ? 1.0 : -1.0, i == 2 || i == 3 ? 1.0 : -1.0, i == 1 || i == 3 ? 1.0 : -1.0);
        sum += e * scene(p + e * 0.003).x;
    }
    return normalize(sum);
}

vec3 lava(vec2 p) {
    // Blocks, like a small texture seen from close by.
    p = floor(p * 14.0) / 14.0;
    float flow = noise(p * 0.8 + vec2(iTime * 0.10, 0.0)) * 0.6
               + noise(p * 2.1 - vec2(0.0, iTime * 0.16)) * 0.4;
    float crust = smoothstep(0.36, 0.54, flow);
    vec3 hot = mix(Lava * 0.30, Lava, crust);
    return mix(hot, vec3(1.0, 0.86, 0.42), smoothstep(0.60, 0.78, flow));
}

void mainImage(out vec4 color, in vec2 p) {
    vec2 uv = (p - 0.5 * iResolution.xy) / iResolution.y;
    float z = iTime * Walk;
    float bob = sin(z * 3.2) * 0.03;
    vec3 eye = vec3(path(z), 1.95 + bob, z);
    vec3 ahead = normalize(vec3(path(z + 5.0), 1.55, z + 5.0) - eye);
    vec3 right = normalize(cross(vec3(0.0, 1.0, 0.0), ahead));
    vec3 ray = normalize(ahead * 1.05 + right * uv.x + cross(ahead, right) * uv.y);

    vec3 haze = Lava * vec3(0.16, 0.10, 0.09);
    float t = 0.3;
    vec2 hit = vec2(0.0);
    for (int i = 0; i < 90; i++) {
        hit = scene(eye + ray * t);
        if (hit.x < 0.003 * t || t > 24.0) break;
        // Not too far at once: the next cell can have a pillar.
        t += min(hit.x, 1.1);
    }
    vec3 result = haze;
    if (t < 24.0) {
        vec3 at = eye + ray * t;
        if (hit.y > 1.5 && hit.y < 2.5) {
            result = lava(at.xz);
        } else {
            vec3 n = slope(at);
            vec3 rock = hit.y > 2.5 ? vec3(0.20, 0.15, 0.15) : vec3(0.25, 0.19, 0.17);
            vec2 cell = floor(at.xz * 0.9);
            rock *= 0.8 + 0.4 * hash(cell + step(1.0, fract(at.x * 0.9) + fract(at.z * 0.9)));
            // Lava lights everything from below; the walker carries a small lamp.
            float below = (0.40 - 0.60 * n.y) * exp(-at.y * 0.45) * 2.0;
            float lamp = max(dot(n, -ray), 0.0) * 1.6 / (1.0 + 0.10 * t * t);
            float pulse = 0.9 + 0.1 * sin(iTime * 0.9 + at.z * 0.5);
            result = rock * (Lava * max(below, 0.12) * 2.4 * pulse + vec3(1.0, 0.85, 0.7) * lamp);
        }
        result = mix(result, haze, smoothstep(6.0, 23.0, t));
    }
    // Embers drift upwards.
    for (int i = 0; i < 14; i++) {
        float n = float(i);
        float age = fract(iTime * 0.09 + hash(vec2(n, 4.0)));
        vec2 place = vec2((hash(vec2(n, 1.0)) - 0.5) * iResolution.x / iResolution.y * 1.1
                          + 0.04 * sin(iTime * 0.8 + n), age * 1.2 - 0.6);
        float size = 0.0025 + 0.003 * hash(vec2(n, 2.0));
        result += Lava * smoothstep(size, size * 0.3, length(uv - place)) * (1.0 - age);
    }
    color = vec4(pow(result, vec3(0.88)) + (hash(p + fract(iTime)) - 0.5) / 255.0, 1.0);
}
