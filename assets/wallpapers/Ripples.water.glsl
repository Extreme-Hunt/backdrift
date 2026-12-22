// The water of Ripples.glsl: x is the height now, y the height one frame earlier.
#iChannel0 "self"
#iUniform float Rain = 0.5 in { 0.0, 1.0 }

float random(float seed) {
    return fract(sin(seed * 78.233) * 43758.5453);
}

void mainImage(out vec4 state, in vec2 p) {
    ivec2 at = ivec2(p);
    ivec2 last = ivec2(iResolution.xy) - 1;
    float around = texelFetch(iChannel0, clamp(at + ivec2(1, 0), ivec2(0), last), 0).x
        + texelFetch(iChannel0, clamp(at - ivec2(1, 0), ivec2(0), last), 0).x
        + texelFetch(iChannel0, clamp(at + ivec2(0, 1), ivec2(0), last), 0).x
        + texelFetch(iChannel0, clamp(at - ivec2(0, 1), ivec2(0), last), 0).x;
    vec4 before = texelFetch(iChannel0, at, 0);
    float height = (around * 0.5 - before.y) * 0.992;

    float drop = float(iFrame);
    if (iFrame > 0 && random(drop) < Rain * 0.35) {
        vec2 place = vec2(random(drop + 0.31), random(drop + 0.67)) * iResolution.xy;
        height += 0.9 * exp(-dot(p - place, p - place) / 18.0);
    }
    state = iFrame == 0 ? vec4(0.0) : vec4(height, before.x, 0.0, 1.0);
}
