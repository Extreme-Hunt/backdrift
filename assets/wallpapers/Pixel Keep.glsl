// A castle town by the water at dusk, drawn in pixels.
// Part of Backdrift, MIT licensed.
#iUniform color3 Sky_top = color3(0.10, 0.08, 0.24)
#iUniform color3 Sky_low = color3(0.96, 0.47, 0.36)
#iUniform color3 Lights = color3(1.0, 0.78, 0.35)
#iUniform float Pixel_rows = 180.0 in { 90.0, 270.0 }

const float SHORE = 0.30;

// Mixes the bits of both numbers into one between 0 and 1.
float hash(vec2 p) {
    // The half makes sure that 0 and -0 give the same.
    uvec2 bits = floatBitsToUint(p + 0.5);
    uint mixed = bits.x * 2654435769u;
    mixed = ((mixed ^ (mixed >> 16)) + bits.y) * 3242174889u;
    mixed = (mixed ^ (mixed >> 15)) * 2654435769u;
    return float((mixed ^ (mixed >> 14)) >> 8) / 16777216.0;
}

float noise(float x) {
    float i = floor(x), f = fract(x);
    return mix(hash(vec2(i, 7.0)), hash(vec2(i + 1.0, 7.0)), f * f * (3.0 - 2.0 * f));
}

// The classic 4 by 4 pattern that pixel art uses to blend two colours.
float dither(vec2 q) {
    vec2 a = mod(q, 2.0), b = mod(floor(q / 2.0), 2.0);
    float fine = mod(a.x * 2.0 + a.y * 3.0, 4.0), wide = mod(b.x * 2.0 + b.y * 3.0, 4.0);
    return (fine * 4.0 + wide + 0.5) / 16.0;
}

bool box(vec2 q, float left, float low, float right, float top) {
    return q.x >= left && q.x < right && q.y >= low && q.y < top;
}

// 0 nothing, 1 wall in light, 2 wall in shade, 3 roof, 4 roof in shade, 5 lit window, 6 dark window.
int tower(vec2 q, float wide, float high, float roof, float id) {
    float x = q.x + wide;
    if (box(q, -wide, 0.0, wide, high)) {
        vec2 w = vec2(abs(q.x + 0.5), mod(q.y, 14.0));
        if (w.x < 1.5 && w.y > 6.0 && w.y < 11.0 && q.y < high - 2.0) {
            return hash(vec2(floor(q.y / 14.0), id)) > 0.35 ? 5 : 6;
        }
        return q.x > wide * 0.2 ? 2 : 1;
    }
    if (box(q, -wide - 1.0, high, wide + 1.0, high + 3.0)) return q.x > wide * 0.2 ? 2 : 1;
    if (roof < 1.0) {
        return box(q, -wide - 1.0, high, wide + 1.0, high + 6.0) && mod(x, 4.0) < 2.0 ? 1 : 0;
    }
    float up = q.y - high - 3.0;
    float half_width = (wide + 2.0) * (1.0 - up / roof);
    if (up >= 0.0 && abs(q.x) < half_width) return q.x > 0.0 ? 4 : 3;
    return 0;
}

int house(vec2 q, float cell) {
    float id = floor(q.x / cell);
    float wide = 7.0 + floor(4.0 * hash(vec2(id, 3.0)));
    float high = 7.0 + floor(8.0 * hash(vec2(id, 4.0)));
    vec2 p = vec2(mod(q.x, cell) - cell * 0.5, q.y);
    if (box(p, -wide, 0.0, wide, high)) {
        vec2 w = vec2(mod(p.x + wide, 7.0), mod(p.y, 8.0));
        if (box(w, 2.0, 3.0, 5.0, 6.0)) return hash(vec2(id, floor((p.x + wide) / 7.0) + 5.0)) > 0.3 ? 5 : 6;
        return p.x > wide * 0.4 ? 2 : 1;
    }
    float up = p.y - high;
    if (up >= 0.0 && up < wide * 0.9 && abs(p.x) < wide + 1.0 - up * 1.1) return p.x > 0.0 ? 4 : 3;
    if (box(p, wide * 0.4, high, wide * 0.4 + 2.0, high + wide * 0.9)) return 2;
    return 0;
}

vec3 paint(int kind, vec3 wall, vec3 roof, vec2 q) {
    if (kind == 1) return wall;
    if (kind == 2) return wall * 0.68;
    if (kind == 3) return roof;
    if (kind == 4) return roof * 0.66;
    if (kind == 6) return wall * 0.4;
    // Candles: now and then one of them dims for a moment.
    float beat = floor(iTime * 5.0);
    return Lights * (hash(vec2(floor(q.x / 7.0), beat)) > 0.9 ? 0.78 : 1.0);
}

vec3 scene(vec2 q, float rows, float wide) {
    float shore = floor(rows * SHORE);
    float up = (q.y - shore) / (rows - shore);
    float shade = floor(clamp(1.0 - up, 0.0, 1.0) * 9.0 + dither(q)) / 9.0;
    vec3 middle = mix(Sky_top, Sky_low, 0.45) * vec3(1.0, 0.8, 1.25);
    vec3 col = shade < 0.5 ? mix(Sky_top, middle, shade * 2.0) : mix(middle, Sky_low, shade * 2.0 - 1.0);

    float star = hash(q);
    if (star > 0.9975 && up > 0.45) {
        col = mix(col, vec3(1.0, 0.95, 0.85), step(0.35, fract(star * 9731.0 + iTime * 0.12)) * 0.8);
    }
    vec2 moon = q - vec2(floor(wide * 0.24), floor(rows * 0.80));
    if (length(moon) < 13.5) {
        col = vec3(1.0, 0.93, 0.78);
        if (length(moon - vec2(-4.0, 3.0)) < 3.0 || length(moon - vec2(5.0, -4.0)) < 2.2) col *= 0.88;
    } else if (length(moon) < 13.5 + 9.0 * dither(q)) {
        col += vec3(0.10, 0.07, 0.05);
    }
    // Flat clouds that move one pixel at a time.
    for (int i = 0; i < 3; i++) {
        float n = float(i);
        float x = q.x + floor(iTime * (1.0 + n * 0.8)) + n * 311.0;
        float base = floor(rows * (0.58 + 0.12 * n));
        float height = floor(max(noise(x / 26.0) - 0.45, 0.0) * 22.0 * (0.6 + 0.4 * noise(x / 6.0)));
        if (q.y >= base && q.y < base + height) {
            col = mix(col, q.y > base + height - 2.0 ? Sky_low * 1.12 : mix(Sky_low, Sky_top, 0.45), 0.75);
        }
    }

    vec3 far = mix(Sky_top, Sky_low, 0.52) * vec3(0.72, 0.68, 0.95);
    float ridge = shore + floor(rows * (0.12 + 0.24 * noise(q.x / 58.0 + 3.0) + 0.04 * noise(q.x / 9.0)));
    if (q.y < ridge) col = q.y > ridge - 3.0 - 4.0 * dither(q) ? far * 1.2 : far;

    // The hill under the castle.
    float hill = shore + floor(26.0 * smoothstep(110.0, 34.0, abs(q.x)) + 8.0 + 3.0 * noise(q.x / 7.0));
    vec3 grass = mix(Sky_top, vec3(0.12, 0.30, 0.26), 0.7);
    vec3 stone = vec3(0.47, 0.42, 0.56), red = vec3(0.62, 0.20, 0.30);
    vec2 c = vec2(q.x, q.y - shore - 30.0);
    int kind = tower(c, 10.0, 46.0, 22.0, 1.0);
    if (kind == 0) kind = tower(c - vec2(-24.0, 0.0), 6.0, 35.0, 16.0, 2.0);
    if (kind == 0) kind = tower(c - vec2(25.0, 0.0), 7.0, 34.0, 18.0, 3.0);
    if (kind == 0) kind = tower(c - vec2(-47.0, -4.0), 7.0, 27.0, 0.0, 4.0);
    if (kind == 0) kind = tower(c - vec2(48.0, -4.0), 6.0, 30.0, 15.0, 5.0);
    if (kind == 0 && box(c, -44.0, -6.0, 46.0, 15.0)) kind = 1;
    if (kind == 0 && box(c, -44.0, 15.0, 46.0, 18.0) && mod(c.x, 5.0) < 3.0) kind = 1;
    if (kind != 0) {
        col = paint(kind, stone, red, q);
        vec2 brick = vec2(q.x + 3.0 * mod(floor(q.y / 3.0), 2.0), q.y);
        if (kind < 3 && mod(brick.y, 3.0) < 1.0 && hash(floor(brick / vec2(6.0, 3.0))) > 0.7) col *= 0.88;
    }
    // Its gate, and a flag on the highest tower.
    vec2 gate = c - vec2(0.0, -6.0);
    if (abs(gate.x) < 6.0 && gate.y < 12.0 && gate.y > 0.0 && length(vec2(gate.x, max(gate.y - 7.0, 0.0))) < 6.0) {
        col = mod(gate.x, 3.0) < 1.0 || mod(gate.y, 4.0) < 1.0 ? vec3(0.20, 0.13, 0.17) : Lights * 0.75;
    }
    vec2 flag = c - vec2(0.0, 70.0);
    if (box(flag, -1.0, 0.0, 0.0, 14.0)) col = vec3(0.25, 0.18, 0.25);
    float wave = floor(1.6 * sin(flag.x * 0.6 - iTime * 4.0) * min(flag.x / 5.0, 1.0));
    if (box(flag - vec2(0.0, wave), 0.0, 7.0, 13.0, 13.0)) col = flag.y - wave < 9.0 ? red : red * 1.45;

    if (q.y < hill && !(kind != 0 && q.y > shore + 27.0)) {
        col = q.y > hill - 2.0 - 3.0 * dither(q) ? grass * 1.5 : grass;
    }
    // Two rows of houses along the shore.
    kind = house(vec2(q.x + 9.0, q.y - shore - 9.0), 27.0);
    if (kind != 0) col = paint(kind, vec3(0.42, 0.33, 0.42), vec3(0.35, 0.18, 0.32), q);
    kind = house(vec2(q.x + 500.0, q.y - shore - 3.0), 31.0);
    if (kind != 0) col = paint(kind, vec3(0.60, 0.46, 0.45), vec3(0.50, 0.22, 0.28), q + 40.0);
    // The quay, with lanterns.
    if (q.y < shore + 3.0) col = mod(q.x, 9.0) < 1.0 ? vec3(0.17, 0.13, 0.22) : vec3(0.29, 0.23, 0.33);
    vec2 post = vec2(mod(q.x, 62.0) - 31.0, q.y - shore - 3.0);
    if (box(post, -1.0, 0.0, 0.0, 9.0)) col = vec3(0.13, 0.10, 0.17);
    if (box(post, -2.0, 9.0, 1.0, 12.0)) col = Lights * 1.1;
    else if (length(post - vec2(-0.5, 10.5)) < 3.0 + 6.0 * dither(q)) col += Lights * 0.13;
    return col;
}

void mainImage(out vec4 color, in vec2 p) {
    float size = max(floor(iResolution.y / Pixel_rows + 0.5), 1.0);
    vec2 q = floor(p / size);
    float rows = floor(iResolution.y / size), wide = floor(iResolution.x / size);
    q.x -= floor(wide * 0.5);
    float shore = floor(rows * SHORE);
    vec3 col;
    if (q.y >= shore) {
        col = scene(q, rows, wide);
    } else {
        // The water mirrors the town, in strips that shift more the closer they are.
        float down = shore - q.y;
        float strip = floor(down / 2.0);
        float shift = floor((0.8 + down * 0.07) * sin(strip * 1.7 + iTime * 1.6) + 0.5);
        col = scene(vec2(q.x + shift, shore + down * 1.35), rows, wide);
        col = mix(col, Sky_top * 1.1, 0.34 + 0.35 * down / shore) * vec3(0.86, 0.92, 1.08);
        float glint = hash(vec2(floor((q.x + strip * 13.0) / 7.0), strip + floor(iTime * 0.8 + hash(vec2(strip, 1.0)) * 5.0)));
        if (glint > 0.955 && mod(down, 2.0) < 1.0) col += Sky_low * 0.22;
        // A small boat that takes its time.
        vec2 boat = vec2(mod(q.x + iTime * 3.0 + wide * 0.8, wide + 60.0) - 30.0, q.y - floor(shore * 0.45));
        boat = floor(boat);
        boat.y -= floor(0.5 + 0.5 * sin(iTime * 1.2));
        if (box(boat, -9.0 + (3.0 - boat.y), 0.0, 10.0 - (3.0 - boat.y), 4.0)) col = boat.y > 2.0 ? vec3(0.52, 0.30, 0.27) : vec3(0.32, 0.18, 0.22);
        if (box(boat, 0.0, 4.0, 1.0, 22.0)) col = vec3(0.24, 0.15, 0.20);
        if (boat.x < 0.0 && boat.y > 5.0 && boat.y < 21.0 && -boat.x < (21.0 - boat.y) * 0.62) col = vec3(0.93, 0.83, 0.74);
        if (boat.x > 0.0 && boat.y > 6.0 && boat.y < 18.0 && boat.x < (18.0 - boat.y) * 0.55) col = vec3(0.80, 0.68, 0.66);
        if (box(boat, 6.0, 4.0, 8.0, 7.0)) col = Lights;
    }
    color = vec4(col, 1.0);
}
