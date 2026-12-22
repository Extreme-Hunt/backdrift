// Warm drops that rise, sink and melt together.
// Part of Backdrift, MIT licensed.
#iUniform color3 Glass = color3(0.16, 0.05, 0.20)
#iUniform color3 Wax = color3(1.0, 0.42, 0.30)
#iUniform color3 Glow = color3(1.0, 0.78, 0.38)

// Mixes the bits of both numbers into one between 0 and 1.
float hash(vec2 p) {
    // The half makes sure that 0 and -0 give the same.
    uvec2 bits = floatBitsToUint(p + 0.5);
    uint mixed = bits.x * 2654435769u;
    mixed = ((mixed ^ (mixed >> 16)) + bits.y) * 3242174889u;
    mixed = (mixed ^ (mixed >> 15)) * 2654435769u;
    return float((mixed ^ (mixed >> 14)) >> 8) / 16777216.0;
}

void mainImage(out vec4 color, in vec2 p) {
    vec2 uv = p / iResolution.y;
    float wide = iResolution.x / iResolution.y;
    float t = iTime * 0.12;
    float field = 0.0;
    vec2 slope = vec2(0.0);
    for (int i = 0; i < 16; i++) {
        float n = float(i);
        float size = 0.045 + 0.075 * hash(vec2(n, 1.0));
        vec2 at = vec2((n + 0.5) / 16.0 * wide + 0.12 * sin(t * 1.3 + n * 2.0),
                       0.5 + 0.55 * sin(t * (0.6 + 0.6 * hash(vec2(n, 2.0))) + n * 1.9));
        vec2 d = uv - at;
        d.y *= 0.85;
        float far = dot(d, d) + 0.0004;
        field += size * size / far;
        slope -= 2.0 * d * size * size / (far * far);
    }
    // Wax that rests at the bottom and the top.
    field += 0.010 / (uv.y * uv.y + 0.004) + 0.006 / ((1.0 - uv.y) * (1.0 - uv.y) + 0.004);
    vec3 back = Glass * (0.55 + 1.1 * (1.0 - uv.y)) + Glow * 0.16 * smoothstep(0.7, 0.0, uv.y);
    back += Wax * 0.10 * smoothstep(0.2, 1.0, field);
    float edge = fwidth(field);
    float inside = smoothstep(1.0 - edge, 1.0 + edge, field);
    // Round drops: the surface rises steeply at the edge and is flat in the middle.
    vec3 n = normalize(vec3(-slope / (field * field) * 0.06, 1.0));
    float light = 0.62 + 0.38 * dot(n, normalize(vec3(-0.3, -0.6, 0.6)));
    vec3 wax = mix(Wax, Glow, clamp(0.75 - uv.y, 0.0, 1.0) * 0.8) * light;
    wax += 0.22 * pow(max(dot(n, normalize(vec3(-0.35, 0.55, 0.75))), 0.0), 24.0);
    color = vec4(mix(back, wax, inside) + (hash(p + fract(iTime)) - 0.5) / 255.0, 1.0);
}
