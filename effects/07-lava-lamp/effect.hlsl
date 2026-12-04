cbuffer Frame : register(b0)
{
    float2 resolution;
    float time;
    uint reserved;
    float4 reserved_color;
    int4 asset_params;
};

static const uint blob_count = 7;

struct WallpaperVertex
{
    float4 position : SV_Position;
    nointerpolation float3 blobs[blob_count] : TEXCOORD0;
};

WallpaperVertex vertex_main(uint id : SV_VertexID)
{
    float2 corner = float2((id << 1) & 2, id & 2);
    WallpaperVertex vertex = (WallpaperVertex)0;
    vertex.position = float4(corner * float2(2, -2) + float2(-1, 1), 0, 1);
    // Compute each trajectory once per triangle vertex and share it across the pixels.
    static const float3 homes[blob_count] = {
        float3(-0.28, -0.13, 0.137), float3(-0.19, 0.12, 0.113),
        float3(-0.055, -0.17, 0.152), float3(0.060, 0.15, 0.128),
        float3(0.22, -0.12, 0.115), float3(0.24, 0.18, 0.154),
        float3(0.345, 0.025, 0.094)
    };
    float aspect = resolution.x / resolution.y;
    [unroll]
    for (uint i = 0; i < blob_count; ++i)
    {
        float phase = time * (0.20 + float(i) * 0.024) + float(i) * 2.399;
        float2 center = homes[i].xy + float2(0.094 * sin(phase + 0.38 * sin(phase * 0.67)),
                                             0.131 * cos(phase * 0.87 + 0.62 * float(i)));
        float radius = homes[i].z * (asset_params.x * 0.01) * lerp(0.71, 1.0, saturate(aspect)) * (0.92 + 0.09 * cos(phase));
        vertex.blobs[i] = float3(center * float2(aspect, 1.0), radius * radius);
    }
    return vertex;
}

float3 lava_lamp(float2 uv, WallpaperVertex vertex)
{
    static const float3 pigments[blob_count] = {
        float3(0.12, 0.74, 0.99), float3(0.70, 0.16, 0.95),
        float3(0.25, 0.29, 1.0), float3(1.0, 0.19, 0.60),
        float3(0.043, 0.91, 0.84), float3(0.68, 0.17, 1.0),
        float3(0.19, 0.52, 1.0)
    };
    float2 p = (uv - 0.5) * float2(resolution.x / resolution.y, 1.0);
    float total = 0.0;
    float2 slope = 0.0;
    float3 mixture = 0.0;
    [unroll]
    for (uint i = 0; i < blob_count; ++i)
    {
        if (i >= uint(asset_params.y))
            continue;
        float3 blob = vertex.blobs[i];
        float2 offset = p - blob.xy;
        float inverse = rcp(dot(offset, offset) + 0.36 * blob.z);
        float field = blob.z * inverse;
        float weight = field * field;
        total += weight;
        slope -= 4.0 * offset * inverse * weight;
        mixture += pigments[i] * weight;
    }
    float3 ink = mixture / max(total, 0.0001);
    float edge = max(0.001, 0.53 * fwidth(total));
    float liquid = smoothstep(1.0 - edge, 1.0 + edge, total);
    float halo = smoothstep(0.035, 0.94, total);
    float sheen = smoothstep(0.88, 1.03, total) * (1.0 - smoothstep(1.03, 1.42, total));
    float z = sqrt(saturate((total - 0.81) * 0.73));
    float3 normal = normalize(float3(-slope * (0.125 / (1.0 + total)), 0.28 + z));
    float light = saturate(dot(normal, float3(-0.38, -0.47, 0.797)));
    float shine = pow(saturate(dot(normal, float3(-0.28, -0.36, 0.890))), 33.0);
    float bounce = pow(saturate(dot(normal, float3(0.47, 0.62, 0.625))), 5.0);
    float3 sky = lerp(float3(0.012, 0.009, 0.028), float3(0.042, 0.024, 0.078),
                     exp2(-4.2 * dot(uv - 0.53, uv - 0.53)));
    sky += 0.19 * ink * halo;
    float3 glass = ink * (0.42 + 0.44 * light + 0.16 * z) + 0.36 * sheen * ink;
    glass += float3(0.75, 0.85, 1.0) * (0.36 * shine);
    glass += lerp(ink, float3(0.53, 0.32, 0.89), 0.35) * (0.29 * bounce);
    return lerp(sky, glass, liquid);
}

float4 pixel_main(WallpaperVertex vertex) : SV_Target
{
    return float4(lava_lamp(vertex.position.xy / resolution, vertex), 1.0);
}
