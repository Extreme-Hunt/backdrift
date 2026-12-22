// A camp in the woods at night, in the chunky style of old adventure games.
// Part of Backdrift, MIT licensed.
#iUniform float Fire = 1.0 in { 0.3, 1.6 }
#iUniform color3 Night = color3(0.03, 0.05, 0.10)

// Mixes the bits of both numbers into one between 0 and 1.
float hash(vec2 p) {
    // The half makes sure that 0 and -0 give the same.
    uvec2 bits = floatBitsToUint(p + 0.5);
    uint mixed = bits.x * 2654435769u;
    mixed = ((mixed ^ (mixed >> 16)) + bits.y) * 3242174889u;
    mixed = (mixed ^ (mixed >> 15)) * 2654435769u;
    return float((mixed ^ (mixed >> 14)) >> 8) / 16777216.0;
}

// Height of a ground made of flat triangles.
float ground(vec2 p) {
    vec2 i = floor(p);
    vec2 f = p - i;
    float a = hash(i);
    float b = hash(i + vec2(1.0, 0.0));
    float c = hash(i + vec2(0.0, 1.0));
    float d = hash(i + vec2(1.0, 1.0));
    float h = f.x + f.y < 1.0 ? a + (b - a) * f.x + (c - a) * f.y
                              : d + (c - d) * (1.0 - f.x) + (b - d) * (1.0 - f.y);
    return h * 0.22 * smoothstep(1.0, 3.5, length(p));
}

// Distance to the middle of the nearest side of a shape with n sides.
float sides(vec2 p, float n) {
    float part = 6.28318 / n;
    float a = mod(atan(p.y, p.x), part) - part * 0.5;
    return length(p) * cos(a);
}

float cone(vec3 p, float r, float h, float n) {
    float side = dot(vec2(sides(p.xz, n) - r, p.y), normalize(vec2(h, r)));
    return max(side, -p.y);
}

float tree(vec3 p) {
    float d = max(sides(p.xz, 5.0) - 0.16, abs(p.y - 0.5) - 0.6);
    d = min(d, cone(p - vec3(0.0, 0.8, 0.0), 1.05, 1.7, 6.0));
    d = min(d, cone(p - vec3(0.0, 1.7, 0.0), 0.85, 1.5, 6.0));
    return min(d, cone(p - vec3(0.0, 2.5, 0.0), 0.6, 1.4, 6.0));
}

// x: distance, y: what it is. 1 ground, 2 trees, 3 logs, 4 tent, 5 stones, 6 flames.
vec2 scene(vec3 p) {
    vec2 best = vec2((p.y - ground(p.xz)) * 0.8, 1.0);

    // Two rings of trees, each made by turning one of them around.
    for (int ring = 0; ring < 2; ring++) {
        float count = ring == 0 ? 11.0 : 17.0;
        float part = 6.28318 / count;
        float a = atan(p.z, p.x) + float(ring) * 0.2;
        float id = floor(a / part);
        a = (fract(a / part) - 0.5) * part;
        float r = length(p.xz);
        float far = (ring == 0 ? 5.6 : 8.4) + hash(vec2(id, float(ring))) * 0.9;
        float size = 0.85 + 0.45 * hash(vec2(id, 7.0));
        // Leave the side of the viewer open.
        if (ring == 0 && p.z < -1.5) continue;
        vec3 q = vec3(r * cos(a) - far, p.y, r * sin(a)) / size;
        float d = tree(q) * size * 0.8;
        if (d < best.x) best = vec2(d, 2.0);
    }

    float a = atan(p.z, p.x);
    float r = length(p.xz);
    // Logs that lean against each other.
    float part = 6.28318 / 5.0;
    float b = (fract(a / part) - 0.5) * part;
    vec3 q = vec3(r * cos(b), p.y, r * sin(b));
    q = vec3(q.x * 0.64 + (q.y - 0.42) * 0.77, q.x * 0.77 - (q.y - 0.42) * 0.64, q.z);
    float logs = max(sides(q.xz - vec2(0.0), 5.0) - 0.075, abs(q.y - 0.25) - 0.42);
    if (logs < best.x) best = vec2(logs, 3.0);
    // Stones around the fire.
    part = 6.28318 / 9.0;
    b = (fract(a / part) - 0.5) * part;
    q = vec3(r * cos(b) - 0.95, p.y, r * sin(b));
    float stones = dot(abs(q) * vec3(1.0, 1.3, 1.0), vec3(0.577)) - 0.14;
    if (stones < best.x) best = vec2(stones, 5.0);

    // Tent
    q = p - vec3(-3.1, 0.0, 1.6);
    q.xz = mat2(0.8, -0.6, 0.6, 0.8) * q.xz;
    float roof = dot(vec2(abs(q.x), q.y), vec2(0.8, 0.6)) - 0.96;
    float tent = max(roof, abs(q.z) - 1.1);
    float opening = max(dot(vec2(abs(q.x), q.y), vec2(0.86, 0.5)) - 0.62, -q.z - 1.3);
    tent = max(tent, -max(opening, q.z + 0.2));
    if (tent < best.x) best = vec2(tent, 4.0);

    // Flames: cones that stretch and shrink, a few times per second like old animations.
    float step_ = floor(iTime * 9.0);
    for (int i = 0; i < 4; i++) {
        float n = float(i);
        float grow = (0.55 + 0.6 * hash(vec2(n, step_))) * Fire;
        vec2 place = i == 0 ? vec2(0.0) : 0.2 * vec2(cos(n * 2.1), sin(n * 2.1));
        float size = i == 0 ? 1.0 : 0.62;
        float d = cone(p - vec3(place.x, 0.12, place.y), 0.27 * size, 1.45 * grow * size, 5.0) * 0.8;
        if (d < best.x) best = vec2(d, 6.0 + 0.1 * n);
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

void mainImage(out vec4 color, in vec2 p) {
    vec2 uv = (p - 0.5 * iResolution.xy) / iResolution.y;
    float sway = sin(iTime * 0.07) * 0.35;
    vec3 eye = vec3(5.2 * sin(sway), 1.75, -5.2 * cos(sway));
    vec3 ahead = normalize(vec3(0.0, 1.15, 0.0) - eye);
    vec3 right = normalize(cross(vec3(0.0, 1.0, 0.0), ahead));
    vec3 ray = normalize(ahead * 1.25 + right * uv.x + cross(ahead, right) * uv.y);

    // Night sky with a few stars.
    vec3 sky = Night * (1.0 + 2.2 * smoothstep(0.5, -0.1, ray.y));
    vec2 stars = vec2(atan(ray.z, ray.x), ray.y) * 38.0;
    float star = hash(floor(stars));
    float dot_ = smoothstep(0.12, 0.0, length(fract(stars) - 0.5));
    sky += step(0.965, star) * dot_ * (0.5 + 0.4 * sin(iTime * (0.5 + star) + star * 900.0));

    vec3 result = sky;
    float t = 0.5;
    vec2 hit = vec2(0.0);
    for (int i = 0; i < 80; i++) {
        hit = scene(eye + ray * t);
        if (hit.x < 0.003 * t || t > 16.0) break;
        t += hit.x;
    }
    float flicker = 0.85 + 0.15 * sin(iTime * 11.0) * sin(iTime * 7.3) + 0.1 * sin(iTime * 3.1);
    if (t < 16.0) {
        vec3 at = eye + ray * t;
        if (hit.y >= 6.0) {
            float height = clamp(at.y / (1.3 * Fire), 0.0, 1.0);
            result = mix(vec3(1.0, 0.86, 0.30), vec3(0.95, 0.26, 0.05), height);
            result *= 0.95 + 0.12 * fract(hit.y * 40.0);
        } else {
            vec3 n = slope(at);
            vec3 base = vec3(0.17, 0.27, 0.10);
            if (hit.y < 1.5) {
                // Every triangle has its own shade.
                vec2 cell = floor(at.xz);
                float half_ = step(1.0, fract(at.x) + fract(at.z));
                base *= 0.75 + 0.5 * hash(cell + half_ * 0.37);
                base = mix(vec3(0.22, 0.15, 0.09), base, smoothstep(1.2, 2.2, length(at.xz)));
            } else if (hit.y < 2.5) {
                base = at.y < 0.75 ? vec3(0.24, 0.15, 0.08) : vec3(0.09, 0.25, 0.12);
            } else if (hit.y < 3.5) base = vec3(0.30, 0.18, 0.09);
            else if (hit.y < 4.5) base = vec3(0.50, 0.40, 0.24);
            else base = vec3(0.30, 0.29, 0.28);
            vec3 lamp = vec3(0.0, 0.9, 0.0) - at;
            float near = dot(lamp, lamp);
            float glow = (0.25 + max(dot(n, normalize(lamp)), 0.0)) * 7.5 / (1.5 + near);
            float moon = 0.10 + 0.30 * max(dot(n, normalize(vec3(-0.5, 0.8, -0.4))), 0.0);
            result = base * (vec3(1.0, 0.58, 0.25) * glow * flicker * Fire * 1.5
                             + vec3(0.42, 0.55, 0.95) * moon);
            result = mix(result, sky, smoothstep(7.0, 15.0, t));
        }
    }
    // Light in the air around the fire, and sparks.
    vec3 fire = vec3(0.0, 0.6, 0.0) - eye;
    float miss = length(fire - ray * dot(fire, ray));
    result += vec3(0.9, 0.38, 0.10) * 0.10 * Fire * flicker / (0.25 + miss * miss * 1.6);
    for (int i = 0; i < 10; i++) {
        float n = float(i);
        float age = fract(iTime * (0.16 + 0.1 * hash(vec2(n, 1.0))) + hash(vec2(n, 2.0)));
        vec3 spark = vec3(0.25 * sin(n * 2.4 + age * 5.0), 0.6 + age * 3.2, 0.25 * cos(n * 3.1 + age * 4.0));
        vec3 to = spark - eye;
        float far = length(to - ray * dot(to, ray));
        result += vec3(1.0, 0.5, 0.15) * smoothstep(0.022, 0.0, far) * (1.0 - age);
    }
    color = vec4(pow(result, vec3(0.85)) + (hash(p + fract(iTime)) - 0.5) / 255.0, 1.0);
}
