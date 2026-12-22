// Slow folds of dark cloth that lean towards the pointer. Part of Backdrift, MIT licensed.

// Mixes the bits of both numbers into one between 0 and 1.
float hash(vec2 p) {
    // The half makes sure that 0 and -0 give the same.
    uvec2 bits = floatBitsToUint(p + 0.5);
    uint mixed = bits.x * 2654435769u;
    mixed = ((mixed ^ (mixed >> 16)) + bits.y) * 3242174889u;
    mixed = (mixed ^ (mixed >> 15)) * 2654435769u;
    return float((mixed ^ (mixed >> 14)) >> 8) / 16777216.0;
}

float cloth(vec2 p) {
    float t = iTime * 0.10;
    for (int i = 1; i < 5; i++) {
        float n = float(i);
        p += vec2(0.55 / n * sin(n * p.y * 1.4 + t + n * 1.3), 0.40 / n * cos(n * p.x * 1.2 - t + n * 2.1));
    }
    return 0.5 + 0.5 * sin(p.x * 1.6 + p.y * 2.2);
}

void mainImage(out vec4 fragColor, in vec2 fragCoord) {
    vec2 p = (2.0 * fragCoord - iResolution.xy) / iResolution.y;
    vec2 pointer = (2.0 * iMouse.xy - iResolution.xy) / iResolution.y;

    float e = 0.02;
    float h = cloth(p);
    vec3 normal = normalize(vec3(h - cloth(p + vec2(e, 0.0)), h - cloth(p + vec2(0.0, e)), e * 2.2));
    vec3 light = normalize(vec3((pointer - p) * 0.35 + vec2(-0.3, 0.5), 1.0));

    float diffuse = max(dot(normal, light), 0.0);
    float shine = pow(max(reflect(-light, normal).z, 0.0), 14.0);
    vec3 color = mix(vec3(0.05, 0.07, 0.16), vec3(0.42, 0.12, 0.26), h) * (0.18 + 0.95 * diffuse);
    color += vec3(0.95, 0.70, 0.62) * shine * 0.16;

    color += (hash(fragCoord + fract(iTime)) - 0.5) / 255.0;
    fragColor = vec4(color, 1.0);
}
