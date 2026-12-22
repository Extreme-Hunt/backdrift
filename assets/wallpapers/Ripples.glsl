// Ripples: rain on dark water. The water itself is simulated in Ripples.water.glsl.
#iChannel0 "file://Ripples.water.glsl"
#iUniform color3 Water = color3(0.04, 0.16, 0.24)
#iUniform color3 Light = color3(0.62, 0.88, 0.86)
#iUniform float Shine = 0.7 in { 0.0, 1.5 }

float height(vec2 p) {
    return texture(iChannel0, p / iResolution.xy).x;
}

void mainImage(out vec4 color, in vec2 p) {
    vec2 slope = vec2(
        height(p + vec2(1.5, 0.0)) - height(p - vec2(1.5, 0.0)),
        height(p + vec2(0.0, 1.5)) - height(p - vec2(0.0, 1.5))
    );
    vec3 normal = normalize(vec3(-slope * 7.0, 1.0));
    vec3 sun = normalize(vec3(0.5, 0.7, 0.55));
    float glint = pow(max(dot(reflect(-sun, normal), vec3(0.0, 0.0, 1.0)), 0.0), 24.0);
    float shade = clamp(dot(normal, sun) - 0.2, 0.0, 1.0);

    vec2 uv = p / iResolution.xy;
    vec3 water = Water * (0.45 + 0.75 * uv.y);
    color = vec4(water + Light * (shade * 0.22 + glint * Shine), 1.0);
}
