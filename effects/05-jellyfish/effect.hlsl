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

float3 jellyfish_water(float2 uv)
{
    float depth = pow(saturate(1.0 - uv.y), 2.8);
    float overhead = exp2(-4.3 * (uv.x - 0.55) * (uv.x - 0.55));
    float rays = 0.5 + 0.5 * sin((uv.x - 0.51) * (15.0 + 20.0 * depth)
                                + 0.7 * sin(uv.x * 19.0 - time * 0.13));
    float3 water = float3(0.006, 0.020, 0.045)
                 + float3(0.025, 0.088, 0.125) * depth * overhead * (0.69 + 0.31 * rays * (asset_params.y * 0.01));
    float2 mote_space = uv * float2(resolution.x / resolution.y, 1.0) * 36.0;
    float motes = stars(mote_space + float2(-time * 0.22, time * 0.14), time * 0.17);
    return water + float3(0.18, 0.42, 0.52) * motes * 0.13;
}

float4 vertex_main(uint id : SV_VertexID) : SV_Position
{
    float2 corner = float2((id << 1) & 2, id & 2);
    return float4(corner * float2(2, -2) + float2(-1, 1), 0, 1);
}

float4 pixel_main(float4 position : SV_Position) : SV_Target
{
    float2 uv = position.xy / resolution;
    return float4(jellyfish_water(uv), 1.0);
}
