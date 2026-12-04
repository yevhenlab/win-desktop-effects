cbuffer Widget : register(b2)
{
    float2 widget_size;
    uint2 reserved;
    uint4 local_time; // Hours, minutes, seconds, milliseconds.
    int4 asset_params;
};

struct Vertex
{
    float4 position : SV_Position;
    float2 uv : TEXCOORD0;
};

Vertex widget_vertex(uint id : SV_VertexID)
{
    float2 corner = float2((id << 1) & 2, id & 2);
    Vertex vertex;
    vertex.position = float4(corner * float2(2, -2) + float2(-1, 1), 0, 1);
    vertex.uv = corner;
    return vertex;
}

float line_distance(float2 p, float2 a, float2 b)
{
    float2 ab = b - a;
    return length(p - a - ab * saturate(dot(p - a, ab) / dot(ab, ab)));
}

float digit_distance(float2 p, uint digit)
{
    // Segment order is top, upper right, lower right, bottom, lower left, upper left, middle.
    static const uint masks[10] = {63, 6, 91, 79, 102, 109, 125, 7, 127, 111};
    static const float4 segments[7] = {
        float4(-8, -22, 8, -22), float4(11, -19, 11, -3), float4(11, 3, 11, 19),
        float4(-8, 22, 8, 22), float4(-11, 3, -11, 19), float4(-11, -19, -11, -3),
        float4(-8, 0, 8, 0)
    };
    uint mask = masks[digit];
    float closest = 100.0;
    [unroll]
    for (uint i = 0; i < 7; ++i)
    {
        if (mask & (1u << i))
            closest = min(closest, line_distance(p, segments[i].xy, segments[i].zw));
    }
    return closest - 1.9;
}

float meridiem_distance(float2 p, bool pm)
{
    float stem = line_distance(p, float2(-12, 7), float2(-12, -7));
    float first = pm ? min(stem, min(line_distance(p, float2(-12, -7), float2(-5, -7)),
        min(line_distance(p, float2(-5, -7), float2(-5, 0)), line_distance(p, float2(-5, 0), float2(-12, 0)))))
        : min(line_distance(p, float2(-13, 7), float2(-8, -7)), min(line_distance(p, float2(-8, -7), float2(-3, 7)),
              line_distance(p, float2(-11, 2), float2(-5, 2))));
    float m = min(line_distance(p, float2(1, 7), float2(1, -7)), line_distance(p, float2(13, -7), float2(13, 7)));
    m = min(m, min(line_distance(p, float2(1, -7), float2(7, 0)), line_distance(p, float2(7, 0), float2(13, -7))));
    return min(first, m) - 1.05;
}

float4 widget_pixel(Vertex vertex) : SV_Target
{
    const float2 design = float2(320, 108);
    float2 p = vertex.uv * design;
    float antialias = max(0.5, 0.65 * max(design.x / widget_size.x, design.y / widget_size.y));
    float2 edge = abs(p - design * 0.5) - float2(139, 33);
    float card = length(max(edge, 0.0)) + min(max(edge.x, edge.y), 0.0) - 18.0;
    float silhouette = 1.0 - smoothstep(-antialias, antialias, card);
    float rim = 1.0 - smoothstep(0.0, 1.7, abs(card));

    float4 plaque = float4(0.042, 0.063, 0.092, 0.79);
    plaque.rgb += (0.018 * (1.0 - vertex.uv.y) + 0.11 * rim) * float3(0.68, 0.83, 1.0);

    bool twelve_hour = asset_params.x != 0;
    uint count = asset_params.y != 0 ? 8u : 5u;
    float pitch = twelve_hour ? 31.0 : 34.0;
    float left = (design.x - pitch * count - (twelve_hour ? 37.0 : 0.0)) * 0.5;
    float cell = (p.x - left) / pitch;
    float glyph = 0.0;
    uint slot = uint(clamp(floor(cell), 0.0, 7.0));
    if (cell >= 0.0 && cell < float(count))
    {
        float2 local = float2(pitch * (frac(cell) - 0.5), p.y - 54.0);
        float distance_to_ink;
        if (slot == 2 || slot == 5)
        {
            distance_to_ink = length(float2(local.x, abs(local.y) - 7.0)) - 2.05;
        }
        else
        {
            uint unit = slot / 3;
            uint value = local_time[unit];
            if (unit == 0u && twelve_hour)
                value = (value + 11u) % 12u + 1u;
            uint digit = (slot % 3 == 0) ? value / 10 : value % 10;
            distance_to_ink = digit_distance(local, digit);
        }
        glyph = 1.0 - smoothstep(-antialias, antialias, distance_to_ink);
    }

    if (twelve_hour && cell >= float(count))
    {
        float2 local = p - float2(left + pitch * count + 19.0, 64.0);
        glyph = 1.0 - smoothstep(-antialias, antialias, meridiem_distance(local, local_time.x >= 12u));
    }

    float3 ink = (slot >= 6) ? float3(0.58, 0.87, 0.94) : float3(0.93, 0.97, 1.0);
    float4 base = float4(plaque.rgb * plaque.a, plaque.a);
    return silhouette * lerp(base, float4(ink, 1.0), glyph);
}
