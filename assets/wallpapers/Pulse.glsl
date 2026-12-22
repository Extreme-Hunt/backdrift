// Pulse: soft bars that follow whatever the PC is playing.
#iChannel0 "audio"
#iUniform color3 Low = color3(0.10, 0.36, 0.52)
#iUniform color3 High = color3(0.42, 0.85, 0.68)
#iUniform int Bars = 64 in { 16, 160 }
#iUniform float Height = 0.6 in { 0.2, 1.0 }

void mainImage(out vec4 color, in vec2 p) {
    vec2 uv = p / iResolution.xy;
    float count = float(Bars);
    float bar = floor(uv.x * count);
    // Low notes in the middle, spread so that every octave gets its share.
    float place = abs((bar + 0.5) / count * 2.0 - 1.0);
    float level = texture(iChannel0, vec2(0.004 + 0.55 * place * place, 0.25)).x;
    float top = 0.015 + level * Height;

    float inside = abs(fract(uv.x * count) - 0.5) * 2.0;
    float edge = 1.0 - smoothstep(0.62, 0.72, inside);
    float distance = abs(uv.y - 0.5) * 2.0;
    float lit = edge * (1.0 - smoothstep(top - 0.006, top + 0.006, distance));
    float glow = 0.22 * level * exp(-4.0 * max(distance - top, 0.0));

    vec3 back = mix(vec3(0.030, 0.042, 0.085), vec3(0.045, 0.075, 0.125), uv.y);
    vec3 tint = mix(Low, High, clamp(distance / max(Height, 0.01) + 0.25 * place, 0.0, 1.0));
    color = vec4(back + tint * (lit + glow), 1.0);
}
