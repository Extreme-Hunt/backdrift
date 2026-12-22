// The lines of a map of hills that never stay the same.
// Part of Backdrift, MIT licensed.
#iUniform color3 Paper = color3(0.07, 0.09, 0.12)
#iUniform color3 Ink = color3(0.95, 0.62, 0.36)
#iUniform float Lines = 12.0 in { 4.0, 24.0 }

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
    f = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
    return mix(mix(hash(i), hash(i + vec2(1.0, 0.0)), f.x),
               mix(hash(i + vec2(0.0, 1.0)), hash(i + vec2(1.0, 1.0)), f.x), f.y);
}

void mainImage(out vec4 color, in vec2 p) {
    vec2 uv = p / iResolution.y * 1.5;
    float t = iTime * 0.03;
    vec2 bend = vec2(noise(uv * 1.1 + t), noise(uv * 1.1 + 40.0 - t));
    float height = 0.65 * noise(uv * 1.3 + bend + vec2(t, 0.0)) + 0.35 * noise(uv * 2.7 - bend - vec2(0.0, t));
    float level = height * Lines;
    float width = fwidth(level);
    float thin = smoothstep(1.4, 0.4, abs(fract(level + 0.5) - 0.5) / width);
    // Every fourth line is stronger, as on real maps.
    float quarter = level / 4.0;
    float thick = smoothstep(2.2, 0.8, abs(fract(quarter + 0.5) - 0.5) / fwidth(quarter));
    vec3 result = mix(Paper, Ink, 0.10 * floor(level) / Lines);
    result = mix(result, Ink, max(thin * 0.38, thick * 0.85) * (0.35 + 0.65 * height));
    color = vec4(result + (hash(p + fract(iTime)) - 0.5) / 255.0, 1.0);
}
