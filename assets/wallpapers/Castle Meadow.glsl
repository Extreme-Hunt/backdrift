// A little castle by a river, in the chunky style of old adventure games.
// Part of Backdrift, MIT licensed.
#iUniform color3 Grass = color3(0.33, 0.50, 0.16)
#iUniform color3 Roof = color3(0.62, 0.16, 0.12)
#iUniform float Turn = 1.0 in { 0.0, 4.0 }

// Mixes the bits of both numbers into one between 0 and 1.
float hash(vec2 p) {
    // The half makes sure that 0 and -0 give the same.
    uvec2 bits = floatBitsToUint(p + 0.5);
    uint mixed = bits.x * 2654435769u;
    mixed = ((mixed ^ (mixed >> 16)) + bits.y) * 3242174889u;
    mixed = (mixed ^ (mixed >> 15)) * 2654435769u;
    return float((mixed ^ (mixed >> 14)) >> 8) / 16777216.0;
}

float river(vec2 p) {
    return abs(p.y + 5.2 + 1.3 * sin(p.x * 0.33) + 0.5 * sin(p.x * 0.9));
}

float corner(vec2 i) {
    float flat_ = smoothstep(4.0, 6.5, max(abs(i.x), abs(i.y)));
    float hills = smoothstep(8.0, 20.0, length(i)) * 3.2;
    float bank = 0.75 * smoothstep(2.2, 0.8, river(i));
    return (hash(i) * 0.55 + hash(floor(i / 3.0)) * hills) * flat_ - bank;
}

float ground(vec2 p) {
    vec2 i = floor(p);
    vec2 f = p - i;
    float b = corner(i + vec2(1.0, 0.0));
    float c = corner(i + vec2(0.0, 1.0));
    if (f.x + f.y < 1.0) {
        float a = corner(i);
        return a + (b - a) * f.x + (c - a) * f.y;
    }
    float d = corner(i + vec2(1.0, 1.0));
    return d + (c - d) * (1.0 - f.x) + (b - d) * (1.0 - f.y);
}

float box(vec3 p, vec3 size) {
    vec3 q = abs(p) - size;
    return length(max(q, 0.0)) + min(max(q.x, max(q.y, q.z)), 0.0);
}

float sides(vec2 p, float n) {
    float part = 6.28318 / n;
    float a = mod(atan(p.y, p.x), part) - part * 0.5;
    return length(p) * cos(a);
}

float cone(vec3 p, float r, float h, float n) {
    return max(dot(vec2(sides(p.xz, n) - r, p.y), normalize(vec2(h, r))), -p.y);
}

// Walls with a row of teeth on top.
float wall(vec3 p, vec3 size) {
    float d = box(p, size);
    vec3 q = p - vec3(0.0, size.y + 0.09, 0.0);
    q.x = (fract(p.x / 0.44) - 0.5) * 0.44;
    float teeth = max(box(q, vec3(0.12, 0.10, size.z)), abs(p.x) - size.x);
    return min(d, teeth);
}

// x: distance, y: 1 ground, 2 castle, 3 roofs, 4 leaves, 5 trunks, 6 flag.
vec2 scene(vec3 p) {
    vec2 best = vec2((p.y - ground(p.xz)) * 0.62, 1.0);

    float castle = box(p - vec3(0.0, 1.4, 0.0), vec3(3.1, 3.6, 3.1));
    if (castle > 0.6) {
        if (castle < best.x) best = vec2(castle, 2.0);
    } else {
        // All four sides are the same, apart from the gate.
        vec3 q = vec3(abs(p.x), p.y, abs(p.z));
        vec3 s = q.x > q.z ? vec3(q.z, q.y, q.x) : q;
        float d = wall(s - vec3(0.0, 0.62, 2.1), vec3(2.1, 0.62, 0.16));
        vec3 tower = q - vec3(2.15, 0.0, 2.15);
        d = min(d, max(sides(tower.xz, 8.0) - 0.52, abs(tower.y - 0.95) - 0.95));
        d = min(d, max(sides(tower.xz, 8.0) - 0.62, abs(tower.y - 1.86) - 0.09));
        float keep = box(p - vec3(0.0, 1.1, 0.2), vec3(0.85, 1.1, 0.85));
        keep = min(keep, box(p - vec3(0.0, 2.2, 0.2), vec3(0.95, 0.10, 0.95)));
        d = min(d, keep);
        float gate = max(abs(p.x) - 0.42, p.y - 0.62 - 0.25 * (1.0 - p.x * p.x * 5.0));
        d = max(d, -max(gate, p.z + 1.7));
        d *= 0.9;
        if (d < best.x) best = vec2(d, 2.0);
        float roof = cone(tower - vec3(0.0, 1.93, 0.0), 0.70, 1.05, 8.0);
        roof = min(roof, cone(p - vec3(0.0, 2.28, 0.2), 1.0, 1.25, 4.0));
        if (roof * 0.9 < best.x) best = vec2(roof * 0.9, 3.0);
        vec3 f = p - vec3(0.0, 3.9, 0.2);
        float flag = max(length(f.xz) - 0.02, abs(f.y) - 0.55);
        f.z += 0.06 * sin(f.x * 7.0 - iTime * 5.0) * smoothstep(0.0, 0.5, f.x);
        flag = min(flag, box(f - vec3(0.36, 0.34, 0.0), vec3(0.34, 0.18, 0.012)) * 0.6);
        if (flag < best.x) best = vec2(flag, 6.0);
    }

    // At most one tree in every cell of 2.6, not in the castle or the river.
    vec2 cell = floor(p.xz / 2.6);
    vec2 middle = (cell + 0.35 + 0.3 * vec2(hash(cell + 1.3), hash(cell + 5.9))) * 2.6;
    float some = hash(cell + 20.0);
    if (some < 0.55 && max(abs(middle.x), abs(middle.y)) > 4.2 && river(middle) > 1.7) {
        vec3 q = p - vec3(middle.x, ground(middle), middle.y);
        float size = 0.65 + some;
        float leaves;
        if (some < 0.25) {
            leaves = min(cone(q - vec3(0.0, 0.45, 0.0), 0.62 * size, 1.3 * size, 6.0),
                         cone(q - vec3(0.0, 0.45 + 0.7 * size, 0.0), 0.46 * size, 1.1 * size, 6.0));
        } else {
            vec3 r = q - vec3(0.0, 0.75 + 0.45 * size, 0.0);
            leaves = max(sides(r.xz, 6.0) - 0.62 * size, dot(vec2(sides(r.xz, 6.0), abs(r.y)), vec2(0.66, 0.75)) - 0.56 * size);
        }
        leaves *= 0.85;
        if (leaves < best.x) best = vec2(leaves, 4.0);
        float trunk = max(sides(q.xz, 5.0) - 0.09, abs(q.y - 0.4) - 0.5);
        if (trunk < best.x) best = vec2(trunk, 5.0);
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

const float WATER = -0.32;

void mainImage(out vec4 color, in vec2 p) {
    vec2 uv = (p - 0.5 * iResolution.xy) / iResolution.y;
    float turn = 0.45 + iTime * 0.02 * Turn;
    vec3 eye = vec3(11.0 * sin(turn), 6.2, -11.0 * cos(turn));
    vec3 ahead = normalize(vec3(0.0, 1.0, 0.0) - eye);
    vec3 right = normalize(cross(vec3(0.0, 1.0, 0.0), ahead));
    vec3 ray = normalize(ahead * 1.6 + right * uv.x + cross(ahead, right) * uv.y);

    vec3 sky = mix(vec3(0.74, 0.84, 0.90), vec3(0.36, 0.58, 0.82), clamp(ray.y * 2.5 + 0.2, 0.0, 1.0));
    float t = 3.0;
    vec2 hit = vec2(0.0);
    for (int i = 0; i < 100; i++) {
        hit = scene(eye + ray * t);
        if (hit.x < 0.0025 * t || t > 38.0) break;
        // Not too far at once: the next cell can have a tree.
        t += min(hit.x, 0.9);
    }
    float water = (WATER - eye.y) / min(ray.y, -0.001);
    vec3 sun = normalize(vec3(-0.55, 0.75, -0.35));
    vec3 result = sky;
    if (ray.y < 0.0 && water < t) {
        // Water in blocks, like a small moving texture.
        vec2 at = floor((eye + ray * water).xz * 7.0) / 7.0;
        float wave = sin(at.x * 2.3 + iTime * 0.9 + 2.0 * sin(at.y * 1.7)) * sin(at.y * 3.1 - iTime * 0.6);
        result = mix(vec3(0.16, 0.36, 0.55), vec3(0.42, 0.62, 0.76), smoothstep(0.25, 0.95, wave));
        t = water;
    } else if (t < 38.0) {
        vec3 at = eye + ray * t;
        vec3 n = slope(at);
        vec3 base;
        if (hit.y < 1.5) {
            vec2 cell = floor(at.xz);
            float other = step(1.0, fract(at.x) + fract(at.z));
            base = Grass * (0.82 + 0.36 * hash(cell + other * 0.43));
            // A sandy path from the gate to the river, and sandy banks.
            float sand = max(smoothstep(1.55, 1.35, river(cell + 0.5)),
                             step(abs(cell.x + 0.5), 0.6) * step(cell.y, -2.0));
            base = mix(base, vec3(0.60, 0.50, 0.32) * (0.85 + 0.3 * hash(cell + other)), sand);
        } else if (hit.y < 2.5) {
            vec2 brick = floor(vec2((at.x + at.z) * 2.6 + 0.5 * mod(floor(at.y * 5.0), 2.0), at.y * 5.0));
            base = vec3(0.56, 0.55, 0.52) * (0.86 + 0.2 * hash(brick));
        } else if (hit.y < 3.5) base = Roof;
        else if (hit.y < 4.5) base = mix(vec3(0.16, 0.36, 0.12), vec3(0.34, 0.46, 0.12), hash(floor(at.xz / 2.6)));
        else if (hit.y < 5.5) base = vec3(0.34, 0.22, 0.12);
        else base = vec3(0.90, 0.72, 0.18);
        // One short look towards the sun for shadows.
        float shade = 1.0;
        float s = 0.12;
        for (int i = 0; i < 14; i++) {
            float d = scene(at + n * 0.03 + sun * s).x;
            shade = min(shade, 7.0 * d / s);
            if (shade < 0.02) break;
            s += clamp(d, 0.10, 0.6);
        }
        float light = max(dot(n, sun), 0.0) * clamp(shade, 0.0, 1.0);
        result = base * (vec3(1.05, 0.97, 0.80) * light * 1.05 + vec3(0.42, 0.48, 0.56) * (0.65 + 0.35 * n.y));
    }
    // Shadows of clouds pass over the land.
    vec2 land = (eye + ray * t).xz * 0.13 + iTime * 0.02;
    float cloud = sin(land.x * 1.7 + sin(land.y * 1.3)) * sin(land.y * 1.9 + sin(land.x * 0.8));
    if (t < 38.0) result *= 1.0 - 0.18 * smoothstep(0.1, 0.6, cloud);
    result = mix(result, sky, smoothstep(17.0, 37.0, t));
    color = vec4(result + (hash(p + fract(iTime)) - 0.5) / 255.0, 1.0);
}
