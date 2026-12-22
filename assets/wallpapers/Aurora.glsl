// Aurora over dark hills. Part of Backdrift, MIT licensed.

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
    vec2 u = f * f * (3.0 - 2.0 * f);
    return mix(mix(hash(i), hash(i + vec2(1.0, 0.0)), u.x),
               mix(hash(i + vec2(0.0, 1.0)), hash(i + vec2(1.0, 1.0)), u.x), u.y);
}

float curtain(vec2 p, float seed, float speed) {
    float t = iTime * speed;
    float base = 0.42 + 0.16 * noise(vec2(p.x * 0.9 + t, seed)) + 0.06 * sin(p.x * 1.7 + t * 2.0 + seed);
    float above = p.y - base;
    float rays = 0.55 + 0.45 * noise(vec2(p.x * 14.0 + t * 3.0, seed + t));
    float glow = above > 0.0 ? exp(-above * 5.5) * rays : exp(above * 38.0) * rays;
    return glow * (0.35 + 0.65 * noise(vec2(p.x * 0.8 - t, seed + 7.0)));
}

void mainImage(out vec4 fragColor, in vec2 fragCoord) {
    vec2 uv = fragCoord / iResolution.xy;
    vec2 p = vec2(uv.x * iResolution.x / iResolution.y, uv.y);

    vec3 color = mix(vec3(0.020, 0.045, 0.085), vec3(0.006, 0.010, 0.030), uv.y);

    vec2 cell = floor(fragCoord / iResolution.y * 220.0);
    float star = hash(cell);
    vec2 inside = fract(fragCoord / iResolution.y * 220.0) - 0.5;
    float twinkle = 0.6 + 0.4 * sin(iTime * (0.4 + star) + star * 90.0);
    color += step(0.9965, star) * smoothstep(0.35, 0.0, length(inside)) * twinkle * 0.7;

    float a = curtain(p, 1.0, 0.030);
    float b = curtain(p + vec2(3.0, -0.10), 4.0, 0.022);
    color += a * mix(vec3(0.10, 0.85, 0.50), vec3(0.32, 0.20, 0.75), smoothstep(0.45, 0.95, uv.y));
    color += b * mix(vec3(0.05, 0.50, 0.60), vec3(0.50, 0.15, 0.55), smoothstep(0.35, 0.90, uv.y)) * 0.7;

    float far = 0.17 + 0.10 * noise(vec2(p.x * 1.8, 20.0)) + 0.02 * noise(vec2(p.x * 9.0, 21.0));
    float near = 0.07 + 0.10 * noise(vec2(p.x * 1.2, 30.0)) + 0.012 * noise(vec2(p.x * 16.0, 31.0));
    color = mix(color, vec3(0.012, 0.032, 0.045), smoothstep(0.002, -0.002, uv.y - far));
    color = mix(color, vec3(0.004, 0.010, 0.016), smoothstep(0.002, -0.002, uv.y - near));

    // A little noise hides colour banding in the dark areas.
    color += (hash(fragCoord + fract(iTime)) - 0.5) / 255.0;
    fragColor = vec4(color, 1.0);
}
