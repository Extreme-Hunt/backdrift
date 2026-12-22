// Slow clouds of gas and stars at different distances.
// Part of Backdrift, MIT licensed.
#iUniform color3 Cold = color3(0.10, 0.30, 0.55)
#iUniform color3 Warm = color3(0.80, 0.30, 0.38)
#iUniform float Stars = 0.6 in { 0.1, 1.0 }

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

float clouds(vec2 p) {
    float sum = 0.0;
    float weight = 0.5;
    for (int i = 0; i < 5; i++) {
        sum += weight * noise(p);
        p = mat2(0.8, -0.6, 0.6, 0.8) * p * 2.03 + 11.7;
        weight *= 0.5;
    }
    return sum;
}

void mainImage(out vec4 color, in vec2 p) {
    vec2 uv = (p - 0.5 * iResolution.xy) / iResolution.y;
    float t = iTime * 0.012;
    vec2 at = uv * 1.5 + vec2(t, -t * 0.4);
    float bend = clouds(at + vec2(0.0, t));
    float gas = clouds(at * 1.3 + bend * 1.8 + 5.0);
    float dust = clouds(at * 2.2 - bend * 1.2 + 31.0);
    vec3 result = vec3(0.010, 0.012, 0.028);
    result += Cold * pow(smoothstep(0.30, 0.90, gas), 1.5) * 1.1;
    result += Warm * pow(smoothstep(0.42, 0.85, bend * 0.5 + gas * 0.6), 2.0) * 0.9;
    result *= 1.0 - 0.75 * smoothstep(0.45, 0.75, dust);
    for (int layer = 0; layer < 4; layer++) {
        float n = float(layer);
        float scale = 11.0 + 9.0 * n;
        vec2 q = uv * scale + vec2(iTime * (0.05 - 0.01 * n), n * 17.0);
        vec2 cell = floor(q);
        float seed = hash(cell + n * 3.1);
        if (seed < Stars * 0.45) {
            vec2 place = 0.25 + 0.5 * vec2(hash(cell + 1.7), hash(cell + 9.2));
            float far = length(fract(q) - place);
            float size = 0.035 + 0.05 * hash(cell + 4.4);
            float shine = 0.75 + 0.25 * sin(iTime * (0.4 + seed * 2.0) + seed * 90.0);
            vec3 tint = mix(vec3(1.0, 0.85, 0.70), vec3(0.70, 0.84, 1.0), hash(cell + 6.6));
            result += tint * shine * (smoothstep(size, 0.0, far) + 0.10 * exp(-far * 16.0)) / (1.0 + 0.4 * n);
        }
    }
    color = vec4(result + (hash(p + fract(iTime)) - 0.5) / 255.0, 1.0);
}
