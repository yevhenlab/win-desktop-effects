cbuffer Frame : register(b0)
{
    float2 resolution;
    float time;
    uint reserved;
    float4 color_options;
};

Texture2D source : register(t0);

float4 vertex_main(uint vertex : SV_VertexID) : SV_Position
{
    float2 corner = float2((vertex << 1) & 2, vertex & 2);
    return float4(corner * float2(2.0, -2.0) + float2(-1.0, 1.0), 0.0, 1.0);
}

float4 pixel_main(float4 position : SV_Position) : SV_Target
{
    float4 pixel = source.Load(int3(int2(position.xy), 0));
    float gray = dot(pixel.rgb, float3(0.2126, 0.7152, 0.0722));
    pixel.rgb = clamp(lerp(gray.xxx, pixel.rgb, color_options.y) * color_options.x, 0.0, pixel.a);
    return pixel;
}
