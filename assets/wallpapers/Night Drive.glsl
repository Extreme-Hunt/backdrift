// An endless road towards a setting sun.
// Part of Backdrift, MIT licensed.
#iUniform color3 Sky = color3(0.10, 0.04, 0.22)
#iUniform color3 Neon = color3(0.98, 0.28, 0.66)
#iUniform color3 Sun = color3(1.0, 0.72, 0.30)
#iUniform float Pace = 1.0 in { 0.0, 3.0 }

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
    float i = floor(x);
    return mix(hash(vec2(i, seed)), hash(vec2(i + 1.0, seed)), fract(x));
}

void mainImage(out vec4 color, in vec2 p) {
    vec2 uv = (p - 0.5 * iResolution.xy) / iResolution.y;
    float horizon = -0.08;
    float up = uv.y - horizon;
    vec3 result;
    if (up > 0.0) {
        result = mix(Neon * 0.55, Sky, smoothstep(0.0, 0.42, up));
        vec2 cell = floor(p / iResolution.y * 90.0);
        float star = hash(cell);
        result += step(0.988, star) * smoothstep(0.4, 0.0, length(fract(p / iResolution.y * 90.0) - 0.5))
                * smoothstep(0.12, 0.4, up) * (0.6 + 0.4 * sin(iTime + star * 700.0));
        // The sun, with bands that sink.
        vec2 s = uv - vec2(0.0, 0.10);
        float bands = smoothstep(0.0, 0.10, sin((s.y * 46.0) + iTime * 0.5) * 0.5 + 0.5 - 0.62 * smoothstep(0.10, -0.2, s.y));
        float disc = smoothstep(0.2015, 0.1985, length(s));
        result += Neon * 0.35 * exp(-max(length(s) - 0.2, 0.0) * 7.0);
        result = mix(result, mix(Neon, Sun, smoothstep(-0.15, 0.17, s.y)), disc * bands);
        float hill = 0.02 + 0.17 * ridge(uv.x * 5.0 + 20.0, 1.0) * smoothstep(0.12, 0.75, abs(uv.x))
                   + 0.03 * ridge(uv.x * 17.0, 2.0) * smoothstep(0.1, 0.5, abs(uv.x));
        float edge = fwidth(up - hill);
        result = mix(result, Sky * 0.35, smoothstep(edge, -edge, up - hill));
        result += Neon * 0.8 * smoothstep(3.0, 0.0, abs(up - hill) / edge) * smoothstep(0.1, 0.3, abs(uv.x));
    } else {
        float depth = 0.10 / max(-up, 0.0005);
        vec2 at = vec2(uv.x * depth * 7.0, depth * 5.0 + iTime * Pace);
        vec2 width = fwidth(vec2(uv.x * depth * 7.0, depth * 5.0));
        vec2 lines = smoothstep(width * 1.6, width * 0.3, abs(fract(at + 0.5) - 0.5));
        // Lines that are closer together than a pixel would flicker.
        lines *= clamp(0.5 - width, 0.0, 0.35) / 0.35;
        float road = smoothstep(1.55, 1.45, abs(at.x));
        result = mix(Sky * 0.45, Neon * 0.25, exp(up * 14.0));
        result += Neon * max(lines.x, lines.y) * (1.0 - road) * 0.85;
        result = mix(result, Sky * 0.22, road * 0.85);
        float side = smoothstep(0.05 + width.x, 0.05, abs(abs(at.x) - 1.5));
        float dash = smoothstep(0.045 + width.x, 0.045, abs(at.x)) * step(0.5, fract(at.y * 0.25)) * clamp(1.0 - width.y, 0.0, 1.0);
        result += Sun * (side * 0.8 + dash * 0.9) * smoothstep(0.0, -0.05, up);
        result += Sun * 0.16 * exp(-abs(uv.x) * 9.0) * exp(up * 7.0);
    }
    color = vec4(result + (hash(p + fract(iTime)) - 0.5) / 255.0, 1.0);
}
