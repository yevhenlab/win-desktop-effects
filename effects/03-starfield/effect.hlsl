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
    return shape * step(1.0 - 0.32 * (asset_params.x * 0.01), random) * (0.65 + 0.35 * sin(t + random * 25.0));
}

float3 starfield(float2 uv)
{
    float2 p = uv * float2(resolution.x / resolution.y, 1);
    float small = stars(p * 92 + float2(time * 0.75, 0), time * 0.75);
    float large = stars(p * 47 + float2(time * 1.5, 0.7), time);
    return float3(0.013, 0.02, 0.058) + (small * float3(0.3, 0.45, 0.66) + large * float3(0.84, 0.76, 0.64)) * (asset_params.y * 0.01);
}

float4 vertex_main(uint id : SV_VertexID) : SV_Position
{
    float2 corner = float2((id << 1) & 2, id & 2);
    return float4(corner * float2(2, -2) + float2(-1, 1), 0, 1);
}

float4 pixel_main(float4 position : SV_Position) : SV_Target
{
    float2 uv = position.xy / resolution;
    return float4(starfield(uv), 1.0);
}
