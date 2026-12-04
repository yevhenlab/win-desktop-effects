cbuffer Frame : register(b0)
{
    float2 resolution;
    float time;
    uint reserved;
    float4 reserved_color;
    int4 asset_params;
};

Texture2D<float4> image : register(t0);
SamplerState linear_clamp : register(s0);

float4 vertex_main(uint id : SV_VertexID) : SV_Position
{
    float2 corner = float2((id << 1) & 2, id & 2);
    return float4(corner * float2(2, -2) + float2(-1, 1), 0, 1);
}

float4 pixel_main(float4 position : SV_Position) : SV_Target
{
    float2 uv = position.xy / resolution;
    float taper = sin(3.14159265 * uv.x);
    uv.x += 0.022 * (asset_params.x * 0.01) * taper * sin(uv.y * 8.0 - time * 0.8);
    return float4(image.Sample(linear_clamp, uv).rgb, 1.0);
}
