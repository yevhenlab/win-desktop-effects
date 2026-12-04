cbuffer Frame : register(b0)
{
    float2 resolution;
    float time;
    uint reserved;
    float4 reserved_color;
    int4 asset_params;
};

float3 ripples(float2 uv)
{
    float2 p = (uv - 0.5) * float2(resolution.x / resolution.y, 1);
    float a = cos(44 * (asset_params.x * 0.01) * length(p + float2(0.28, 0.04)) - time * 2.3);
    float b = cos(38 * (asset_params.x * 0.01) * length(p - float2(0.27, 0.16)) - time * 1.7);
    float light = smoothstep(0.12, 0.95, (a + b) * 0.5);
    return float3(0.025, 0.045, 0.095) + float3(0.05, 0.38, 0.45) * light;
}

float4 vertex_main(uint id : SV_VertexID) : SV_Position
{
    float2 corner = float2((id << 1) & 2, id & 2);
    return float4(corner * float2(2, -2) + float2(-1, 1), 0, 1);
}

float4 pixel_main(float4 position : SV_Position) : SV_Target
{
    float2 uv = position.xy / resolution;
    return float4(ripples(uv), 1.0);
}
