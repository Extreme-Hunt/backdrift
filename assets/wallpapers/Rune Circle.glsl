// Standing stones around an altar in the mist. The signs on them are made up.
// Part of Backdrift, MIT licensed.
#iUniform color3 Magic = color3(0.35, 0.78, 1.0)
#iUniform float Mist = 0.6 in { 0.0, 1.0 }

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

float box(vec3 p, vec3 size) {
    vec3 q = abs(p) - size;
    return length(max(q, 0.0)) + min(max(q.x, max(q.y, q.z)), 0.0);
}

float sides(vec2 p, float n) {
    float part = 6.28318 / n;
    float a = mod(atan(p.y, p.x), part) - part * 0.5;
    return length(p) * cos(a);
}

const float STONES = 9.0;

// Turns the space so that the nearest stone stands at the origin. w is its number.
vec4 stone(vec3 p) {
    float part = 6.28318 / STONES;
    float a = atan(p.z, p.x) / part;
    float id = floor(a);
    a = (fract(a) - 0.5) * part;
    float r = length(p.xz);
    return vec4(r * cos(a) - 3.6, p.y, r * sin(a), mod(id, STONES));
}

// x: distance, y: 1 grass, 2 stone, 3 altar, 4 crystal.
vec2 scene(vec3 p) {
    float hills = 0.16 * facets(p.xz * 0.8) + smoothstep(6.0, 14.0, length(p.xz)) * 1.8 * facets(p.xz * 0.3);
    vec2 best = vec2((p.y - hills) * 0.75, 1.0);

    vec4 q = stone(p);
    float tall = 1.15 + 0.35 * hash(vec2(q.w, 1.0));
    float lean = (hash(vec2(q.w, 2.0)) - 0.5) * 0.16;
    vec3 s = vec3(q.x - lean * q.y, q.y - tall, q.z + lean * q.y);
    float narrow = 1.0 - 0.13 * (s.y + tall);
    float rock = box(s, vec3(0.23 * narrow, tall, 0.52 * narrow)) * 0.85;
    // A piece is missing from the top.
    rock = max(rock, dot(s - vec3(0.0, tall, 0.0), normalize(vec3(0.2, 1.0, (hash(vec2(q.w, 3.0)) - 0.5) * 1.6))) + 0.12);
    if (rock < best.x) best = vec2(rock, 2.0);

    float round_ = sides(p.xz, 8.0);
    float altar = max(round_ - 1.25, p.y - 0.28);
    altar = min(altar, max(round_ - 0.62 + 0.25 * smoothstep(0.2, 0.7, p.y) - 0.22 * step(0.86, p.y), p.y - 1.02));
    if (altar < best.x) best = vec2(altar * 0.8, 3.0);

    vec3 c = p - vec3(0.0, 1.95 + 0.10 * sin(iTime * 0.8), 0.0);
    float turn = iTime * 0.4;
    c.xz = mat2(cos(turn), -sin(turn), sin(turn), cos(turn)) * c.xz;
    float crystal = (dot(vec2(sides(c.xz, 5.0), abs(c.y)), vec2(0.88, 0.47)) - 0.25) * 0.9;
    if (crystal < best.x) best = vec2(crystal, 4.0);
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

float line(vec2 p, vec2 a, vec2 b) {
    vec2 q = p - a;
    vec2 d = b - a;
    return length(q - d * clamp(dot(q, d) / dot(d, d), 0.0, 1.0));
}

// A sign of four strokes between points of a small grid.
float sign_(vec2 p, float id) {
    float d = line(p, vec2(0.0, -0.36), vec2(0.0, 0.36));
    for (int i = 0; i < 3; i++) {
        float n = float(i);
        float left = hash(vec2(id, n + 5.0)) < 0.5 ? -0.22 : 0.22;
        float from = floor(hash(vec2(id, n + 9.0)) * 4.0) * 0.24 - 0.36;
        float to = from + (floor(hash(vec2(id, n + 13.0)) * 3.0) - 1.0) * 0.24;
        d = min(d, line(p, vec2(0.0, from), vec2(left, clamp(to, -0.36, 0.36))));
    }
    return d;
}

void mainImage(out vec4 color, in vec2 p) {
    vec2 uv = (p - 0.5 * iResolution.xy) / iResolution.y;
    float turn = iTime * 0.035;
    vec3 eye = vec3(7.4 * sin(turn), 2.3, -7.4 * cos(turn));
    vec3 ahead = normalize(vec3(0.0, 1.35, 0.0) - eye);
    vec3 right = normalize(cross(vec3(0.0, 1.0, 0.0), ahead));
    vec3 ray = normalize(ahead * 1.35 + right * uv.x + cross(ahead, right) * uv.y);

    float up = clamp(ray.y * 1.6 + 0.15, 0.0, 1.0);
    vec3 sky = mix(vec3(0.26, 0.30, 0.36), vec3(0.06, 0.08, 0.16), sqrt(up));
    float t = 0.5;
    vec2 hit = vec2(0.0);
    float glow = 0.0;
    for (int i = 0; i < 90; i++) {
        vec3 at = eye + ray * t;
        hit = scene(at);
        if (hit.x < 0.002 * t || t > 24.0) break;
        t += hit.x;
    }
    vec3 result = sky;
    float pulse = 0.75 + 0.25 * sin(iTime * 0.9);
    if (t < 24.0) {
        vec3 at = eye + ray * t;
        vec3 n = slope(at);
        vec3 base = vec3(0.36, 0.37, 0.38);
        float light = 0.0;
        if (hit.y < 1.5) {
            vec2 cell = floor(at.xz * 0.8);
            float other = step(1.0, fract(at.x * 0.8) + fract(at.z * 0.8));
            base = vec3(0.20, 0.27, 0.16) * (0.75 + 0.5 * hash(cell + other * 0.41));
        } else if (hit.y < 2.5) {
            vec4 q = stone(at);
            base *= 0.8 + 0.3 * hash(floor(vec2(q.z * 5.0, q.y * 5.0)) + q.w);
            // The sides that face the altar carry a sign; they light up one after another.
            if (q.x < 0.0) {
                float wave = pow(0.5 + 0.5 * cos(iTime * 0.7 - q.w * 6.28318 / STONES), 6.0);
                float d = sign_(vec2(q.z, q.y - 1.35), q.w);
                light = (smoothstep(0.045, 0.030, d) + 0.25 * exp(-d * 9.0)) * (0.35 + 1.1 * wave);
            } else {
                float d = sign_(vec2(-q.z, q.y - 1.35), q.w);
                light = smoothstep(0.045, 0.030, d) * 0.45;
            }
        } else if (hit.y < 3.5) {
            base = vec3(0.40, 0.38, 0.36);
            float ring = abs(sides(at.xz, 8.0) - 0.98);
            light = at.y > 0.26 && at.y < 0.4 ? smoothstep(0.05, 0.03, ring) * pulse : 0.0;
        } else {
            base = Magic;
            light = 0.35 + 0.5 * max(dot(n, normalize(vec3(-0.4, 0.7, -0.5))), 0.0);
        }
        vec3 lamp = vec3(0.0, 1.95, 0.0) - at;
        float near = max(dot(n, normalize(lamp)), 0.0) * 3.2 / (1.0 + dot(lamp, lamp));
        float moon = max(dot(n, normalize(vec3(-0.5, 0.7, 0.4))), 0.0);
        result = base * (vec3(0.30, 0.34, 0.44) + vec3(0.42, 0.46, 0.55) * moon + Magic * near * pulse);
        result += Magic * light;
        result = mix(result, sky, smoothstep(8.0, 23.0, t));
    }
    // Low mist that drifts, thickest near the ground.
    float reach = min(t, 20.0);
    for (int i = 0; i < 4; i++) {
        float height = 0.12 + 0.24 * float(i);
        float at = (height - eye.y) / min(ray.y, -0.001);
        if (ray.y < 0.0 && at < reach) {
            vec2 place = (eye + ray * at).xz;
            float fog = noise(place * 0.55 + vec2(iTime * 0.10, float(i) * 7.0))
                      * noise(place * 1.3 - vec2(iTime * 0.06, 0.0)) * 1.7;
            result = mix(result, vec3(0.42, 0.48, 0.56), clamp(fog * Mist * 0.5, 0.0, 0.8));
        }
    }
    vec3 to = vec3(0.0, 1.95, 0.0) - eye;
    float miss = length(to - ray * dot(to, ray));
    result += Magic * 0.035 * pulse / (0.06 + miss * miss);
    color = vec4(result + (hash(p + fract(iTime)) - 0.5) / 255.0, 1.0);
}
