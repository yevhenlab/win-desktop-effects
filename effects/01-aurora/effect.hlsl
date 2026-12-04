cbuffer Frame : register(b0)
{
    float2 resolution;
    float time;
    uint reserved;
    float4 reserved_color;
    int4 asset_params;
};

float hash21(float2 p)
{
    return frac(sin(dot(p, float2(127.1, 311.7))) * 43758.5453);
}

float stars(float2 p, float t)
{
    float2 id = floor(p);
    float random = hash21(id);
    float2 center = 0.24 + 0.52 * float2(random, hash21(id + 17.0));
    float shape = 1.0 - smoothstep(0.012, 0.102 + random * 0.046, length(frac(p) - center));
    return shape * step(0.68, random) * (0.65 + 0.35 * sin(t + random * 25.0));
}

float3 aurora_sky(float2 uv)
{
    float2 sky_position = float2((uv.x - 0.5) * (resolution.x / resolution.y), uv.y);
    float3 sky = lerp(float3(0.008, 0.013, 0.034), float3(0.022, 0.045, 0.069), uv.y * uv.y);
    float starlight = stars(sky_position * 51.0 + float2(31.0, 17.0), time * 0.19);
    return sky + float3(0.54, 0.69, 0.87) * starlight * float(asset_params.x) * (0.27 - 0.16 * uv.y);
}

float4 vertex_main(uint id : SV_VertexID) : SV_Position
{
    float2 corner = float2((id << 1) & 2, id & 2);
    return float4(corner * float2(2, -2) + float2(-1, 1), 0, 1);
}

float4 pixel_main(float4 position : SV_Position) : SV_Target
{
    float2 uv = position.xy / resolution;
    return float4(aurora_sky(uv), 1.0);
}
