cbuffer Frame : register(b0)
{
    float2 resolution;
    float time;
    uint reserved;
    float4 reserved_color;
    int4 asset_params;
};

// Anchor, shape, width, and strength. Extra ribbons fill gaps without moving the existing ones.
static const float4 ribbons[9] = {
    float4(0.49, 0.70, 0.91, 0.72),
    float4(0.19, 0.24, 0.38, 0.80),
    float4(0.80, 0.85, 0.73, 0.51),
    float4(0.34, 0.59, 0.15, 0.39),
    float4(0.66, 0.33, 0.58, 0.89),
    float4(0.07, 0.76, 0.29, 0.34),
    float4(0.92, 0.17, 0.47, 0.76),
    float4(0.27, 0.46, 0.25, 0.47),
    float4(0.73, 0.91, 0.33, 0.69)
};

float3 color_waves(float2 uv)
{
    int wave_count = clamp(asset_params.x, 1, 9);
    float width_scale = clamp(asset_params.y * 0.01, 0.30, 2.0);
    float t = time * 0.42;
    float3 background = float3(0.047, 0.025, 0.083);
    float3 emission = 0.0;

    [loop]
    for (int wave = 0; wave < wave_count; ++wave)
    {
        float4 ribbon = ribbons[wave];
        float phase = float(wave) * 2.3999632 + 0.38;

        float center = ribbon.x;
        float bend = lerp(0.057, 0.145, ribbon.y);
        float frequency = lerp(3.3, 7.3, ribbon.z);
        float speed = lerp(0.26, 0.54, ribbon.y);
        center += bend * sin(uv.x * frequency + phase + t * speed);
        center += 0.048 * sin(phase - t * 0.23);

        float width = lerp(0.040, 0.100, ribbon.z) * width_scale;
        width *= 0.96 + 0.10 * sin(uv.x * 4.0 + phase - t * 0.19);
        float distance = (uv.y - center) / width;
        float squared = distance * distance;
        float profile = 0.81 * exp2(-1.9 * squared) + 0.19 * exp2(-0.66 * squared);

        float cycle = 0.5 + 0.5 * sin(phase + t * lerp(0.22, 0.40, ribbon.w));
        float fade = lerp(lerp(0.34, 0.57, ribbon.w), 1.0, cycle);
        float strength = lerp(0.28, 0.88, ribbon.w) * fade;
        float blend = 0.5 + 0.5 * sin(uv.x * 3.5 + phase - t * 0.23);
        float3 pigment = lerp(float3(0.46, 0.12, 0.64), float3(0.92, 0.28, 0.14), blend);
        emission += pigment * (1.38 * profile * strength);
    }

    // Compress highlights as ribbons overlap to avoid abrupt changes at the color ceiling.
    float peak = max(emission.r, max(emission.g, emission.b));
    return background + (1.0 - background) * emission / (1.0 + peak);
}

float4 vertex_main(uint id : SV_VertexID) : SV_Position
{
    float2 corner = float2((id << 1) & 2, id & 2);
    return float4(corner * float2(2, -2) + float2(-1, 1), 0, 1);
}

float4 pixel_main(float4 position : SV_Position) : SV_Target
{
    float2 uv = position.xy / resolution;
    return float4(color_waves(uv), 1.0);
}
