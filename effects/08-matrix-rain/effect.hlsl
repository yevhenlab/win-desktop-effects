cbuffer Frame : register(b0)
{
    float2 resolution;
    float time;
    uint reserved;
    float4 reserved_color;
    int4 asset_params;
};

uint matrix_hash(uint seed)
{
    seed ^= seed >> 16;
    seed *= 0x7feb352du;
    seed ^= seed >> 15;
    seed *= 0x846ca68bu;
    return seed ^ (seed >> 16);
}

float matrix_random(uint seed)
{
    return float(matrix_hash(seed) & 65535u) / 65535.0;
}

float matrix_bit(uint2 glyph, int2 cell)
{
    if (any(cell < 0) || cell.x >= 5 || cell.y >= 7)
        return 0.0;
    uint index = uint(cell.y * 5 + cell.x);
    return float(((index < 32 ? glyph.x : glyph.y) >> (index & 31u)) & 1u);
}

float matrix_character(float2 pos, uint index, float2 pixel_size)
{
    // Each bitmap stores seven rows of five pixels in a pair of integers.
    static const uint2 glyphs[32] = {
        uint2(0xb718c76eu, 0x3u),
        uint2(0x884210c4u, 0x3u),
        uint2(0xc444422eu, 0x7u),
        uint2(0xe107420fu, 0x3u),
        uint2(0x11f4a988u, 0x2u),
        uint2(0xa307843fu, 0x3u),
        uint2(0xa317844cu, 0x3u),
        uint2(0x8442221fu, 0x0u),
        uint2(0xa317462eu, 0x3u),
        uint2(0x910f462eu, 0x1u),
        uint2(0x63f8c544u, 0x4u),
        uint2(0xc217843fu, 0x7u),
        uint2(0x52519531u, 0x4u),
        uint2(0x5257c62fu, 0x4u),
        uint2(0x54421151u, 0x4u),
        uint2(0x08422a31u, 0x1u),
        uint2(0x88427d0eu, 0x0u),
        uint2(0x04213842u, 0x7u),
        uint2(0x8886423fu, 0x0u),
        uint2(0x085313e8u, 0x1u),
        uint2(0x88a2a1e0u, 0x0u),
        uint2(0x2a4213e4u, 0x3u),
        uint2(0x09b8d548u, 0x1u),
        uint2(0x284f93e0u, 0x2u),
        uint2(0x888529eau, 0x0u),
        uint2(0x88887c0fu, 0x0u),
        uint2(0x888faaa0u, 0x0u),
        uint2(0x084f9104u, 0x0u),
        uint2(0x09ead7c4u, 0x1u),
        uint2(0xe358fd1fu, 0x7u),
        uint2(0x10afa942u, 0x2u),
        uint2(0x1444c983u, 0x1u)
    };
    uint2 glyph = glyphs[index];
    float2 grid = pos * float2(5, 7) - 0.5;
    int2 cell = int2(floor(grid));
    float2 soft_edge = clamp(pixel_size * float2(5, 7) * 0.5, 0.20, 0.50);
    float2 blend = smoothstep(0.5 - soft_edge, 0.5 + soft_edge, frac(grid));
    float top = lerp(matrix_bit(glyph, cell), matrix_bit(glyph, cell + int2(1, 0)), blend.x);
    float bottom = lerp(matrix_bit(glyph, cell + int2(0, 1)),
                        matrix_bit(glyph, cell + int2(1, 1)), blend.x);
    return lerp(top, bottom, blend.y);
}

float3 matrix_streams(float2 p, float2 pitch, float base_speed, uint salt, float strength)
{
    float lane = p.x / pitch.x;
    float column = floor(lane);
    uint seed = matrix_hash(asuint(int(column)) + salt);
    float phase = matrix_random(seed + 3u) * 6.2831853;

    float speed = base_speed * lerp(0.72, 1.48, matrix_random(seed + 11u));
    float travel = time * speed / pitch.y;
    float slot_size = floor(lerp(15.0, 20.0, matrix_random(seed + 23u)));
    float row = p.y / pitch.y - travel + slot_size * matrix_random(seed + 17u);
    float slot = floor(row / slot_size);
    uint sequence = matrix_hash(seed ^ asuint(int(slot)));
    if (asset_params.x < 100 && matrix_random(sequence + 113u) > asset_params.x * 0.01)
        return 0.0;

    // Bias toward short sequences and keep a gap between neighboring runs.
    const float character_spacing = 0.64;
    float length_random = matrix_random(sequence + 31u);
    float glyph_count = floor(3.0 + 14.0 * length_random * length_random * length_random);
    float run_span = glyph_count * character_spacing;
    float sway = min(1.8, 0.4 * (slot_size - run_span - 4.0));
    float head = lerp(run_span + 2.0 + sway, slot_size - 2.0 - sway,
                      matrix_random(sequence + 29u));
    head += sway * sin(0.145 * travel + 6.2831853 * matrix_random(sequence + 47u));
    float age = (head - (row - slot * slot_size)) / character_spacing;
    float behind = floor(age + 0.5);
    if (behind < 0.0 || behind >= glyph_count)
        return 0.0;

    // The glyphs slide along a gently curved path.
    float center = 0.5 + (matrix_random(seed + 37u) - 0.5) * 0.17
                 + 0.095 * sin(p.y * 10.5 + phase)
                 + 0.038 * sin(p.y * 28.0 + phase * 1.7);
    float x = lane - column - center;
    float y = (behind - age) * character_spacing;
    float tail = 1.0 - smoothstep(0.48 * glyph_count, glyph_count - 0.5, age);
    float halo = (1.0 - smoothstep(0.04, 0.26, abs(x))) * tail * smoothstep(-0.5, 0.1, age);
    float3 color = float3(0.008, 0.074, 0.04) * halo;

    float2 glyph_area = float2(0.47 * max(1.0, asset_params.x * 0.01) * (asset_params.y * 0.01), 0.76 * min(1.0, asset_params.y * 0.01)) * (4.0 / 9.0);
    const float2 glyph_bounds = glyph_area * (0.5 + 0.5 / float2(5, 7));
    if (all(abs(float2(x, y)) < glyph_bounds))
    {
        float2 position = float2(x, y) / glyph_area + 0.5;
        uint row_id = uint(behind);
        uint symbol = matrix_hash(sequence ^ row_id) & 31u;
        float glyph = matrix_character(position, symbol, 1.0 / (resolution.y * pitch * glyph_area));
        float variation = lerp(0.50, 1.0, matrix_random(sequence + 41u + row_id));
        float head_light = exp2(-1.55 * behind);
        float3 green = lerp(float3(0.025, 0.68, 0.34), float3(0.085, 0.88, 0.41), strength);
        float3 pigment = lerp(green * variation, float3(0.72, 1.0, 0.85), head_light);
        color += glyph * pigment * tail;
    }
    return color * strength;
}

float3 matrix_rain(float2 uv)
{
    float2 p = uv * float2(resolution.x / resolution.y, 1.0);
    float2 shade = (uv - float2(0.53, 0.45)) * float2(1.0, 0.72);
    float glow = exp2(-6.5 * dot(shade, shade));
    float3 color = float3(0.006, 0.018, 0.019) + glow * float3(0.007, 0.030, 0.021);

    // Distant streams are smaller, dimmer, and slower.
    float2 foreground_pitch = float2(0.038 / max(1.0, asset_params.x * 0.01), 0.045) * (4.0 / 9.0);
    foreground_pitch.y *= max(1.0, asset_params.y * 0.01);
    const float pace = 16.0 / 81.0;
    color += matrix_streams(p + float2(0.007, 0.0), foreground_pitch * 0.65, 0.032 * pace, 6977u, 0.19);
    color += matrix_streams(p + float2(0.011, 0.0), foreground_pitch * 0.74, 0.052 * pace, 2843u, 0.34);
    color += matrix_streams(p + float2(0.016, 0.0), foreground_pitch * 0.86, 0.087 * pace, 5333u, 0.57);
    color += matrix_streams(p, foreground_pitch, 0.14 * pace, 3371u, 1.0);
    return color;
}

float4 vertex_main(uint id : SV_VertexID) : SV_Position
{
    float2 corner = float2((id << 1) & 2, id & 2);
    return float4(corner * float2(2, -2) + float2(-1, 1), 0, 1);
}

float4 pixel_main(float4 position : SV_Position) : SV_Target
{
    float2 uv = position.xy / resolution;
    return float4(matrix_rain(uv), 1.0);
}
