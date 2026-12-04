cbuffer Frame : register(b0)
{
    float2 resolution;
    float time;
    uint reserved;
    float4 reserved_color;
    int4 asset_params;
};

float3 rings(float2 uv)
{
    // Correct for the monitor aspect so the rings are round.
    float2 centered = (uv - 0.5) * float2(resolution.x / resolution.y, 1.0);
    float wave = 0.5 + 0.5 * cos(length(centered) * asset_params.x - time * 2.2);
    return lerp(float3(0.02, 0.04, 0.11), float3(0.14, 0.67, 0.78), wave * wave);
}

float4 vertex_main(uint id : SV_VertexID) : SV_Position
{
    float2 corner = float2((id << 1) & 2, id & 2);
    return float4(corner * float2(2, -2) + float2(-1, 1), 0, 1);
}

float4 pixel_main(float4 position : SV_Position) : SV_Target
{
    float2 uv = position.xy / resolution;
    return float4(rings(uv), 1.0);
}
