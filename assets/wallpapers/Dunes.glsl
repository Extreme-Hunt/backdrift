// Layers of sand at dusk. Part of Backdrift, MIT licensed.

// Mixes the bits of both numbers into one between 0 and 1.
float hash(vec2 p) {
    // The half makes sure that 0 and -0 give the same.
    uvec2 bits = floatBitsToUint(p + 0.5);
    uint mixed = bits.x * 2654435769u;
    mixed = ((mixed ^ (mixed >> 16)) + bits.y) * 3242174889u;
    mixed = (mixed ^ (mixed >> 15)) * 2654435769u;
    return float((mixed ^ (mixed >> 14)) >> 8) / 16777216.0;
}

float ridge(float x, float seed) {
    return 0.5 * sin(x + seed) + 0.3 * sin(x * 2.1 + seed * 1.7) + 0.2 * sin(x * 0.53 - seed * 2.3);
}

void mainImage(out vec4 fragColor, in vec2 fragCoord) {
    vec2 uv = fragCoord / iResolution.xy;
    float aspect = iResolution.x / iResolution.y;
    vec2 p = vec2(uv.x * aspect, uv.y);

    vec3 color = mix(vec3(0.93, 0.55, 0.36), vec3(0.20, 0.22, 0.42), smoothstep(0.35, 1.0, uv.y));
    float sun = length(p - vec2(aspect * 0.68, 0.62));
    color += vec3(1.0, 0.62, 0.35) * 0.35 * exp(-sun * 3.5);
    color = mix(color, vec3(1.0, 0.86, 0.68), smoothstep(0.082, 0.079, sun));

    for (int i = 0; i < 6; i++) {
        float depth = float(i) / 5.0;
        float x = p.x * mix(2.6, 1.0, depth) + iTime * mix(0.008, 0.045, depth);
        float height = mix(0.54, 0.10, depth) + mix(0.035, 0.085, depth) * ridge(x, float(i) * 2.4);
        float below = height - uv.y;
        vec3 sand = mix(vec3(0.80, 0.45, 0.36), vec3(0.13, 0.08, 0.16), depth);
        sand += vec3(0.16, 0.08, 0.03) * exp(-max(below, 0.0) * 26.0) * (1.0 - 0.6 * depth);
        color = mix(color, sand, smoothstep(-0.0015, 0.0015, below));
    }

    color += (hash(fragCoord + fract(iTime)) - 0.5) / 255.0;
    fragColor = vec4(color, 1.0);
}
