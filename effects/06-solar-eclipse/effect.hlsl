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

float prominence(float angle, float radius, float direction, float width, float height)
{
    float arc = sin(0.5 * (angle - direction)) / width;
    float span = saturate(1.0 - arc * arc);
    float gap = radius - 0.012 - height * span;
    return span * exp2(-2600.0 * gap * gap);
}

float3 solar_eclipse(float2 uv)
{
    float aspect = resolution.x / resolution.y;
    float fit = min(1.0, aspect * 1.45) * (asset_params.x * 0.01);
    float slow = time * 0.075;
    float2 p = (uv - float2(0.55 + 0.020 * sin(slow * 0.51),
                           0.465 + 0.024 * sin(slow * 0.41))) * float2(aspect, 1.0) / fit;
    float radius = length(p) / 0.169;
    float2 star_position = uv * float2(aspect, 1.0);
    float small = stars(star_position * 62.0 + float2(12.0, 41.0), time * 0.23);
    float large = stars(star_position * 31.0 + float2(30.0, 7.0), time * 0.13);
    float3 sky = float3(0.009, 0.010, 0.026)
               + float3(0.027, 0.016, 0.033) * exp2(-0.40 * radius * radius)
               + float3(0.37, 0.49, 0.74) * (0.29 * small + 0.46 * large);
    float3 light = sky;
    float pixel = 0.75 / (resolution.y * fit * 0.169);
    if (radius < 3.12)
    {
        float angle = atan2(p.y, p.x);
        float air = max(0.0, radius - 1.0);
        float twist = angle + air * (0.29 * sin(3.0 * angle + slow) + 0.12);
        float groups = 0.5 + 0.5 * sin(3.0 * twist - slow * 0.81 + 0.89 * sin(5.0 * angle + slow));
        float strands = 0.55 + 0.45 * cos(32.0 * twist + 2.45 * sin(9.0 * angle - slow * 0.84));
        float filaments = 0.5 + 0.5 * sin(64.0 * twist - 2.0 * sin(angle * 13.0 + slow));
        float corona = exp2(-air * lerp(11.8, 3.2, groups))
                     * (0.22 + 0.47 * groups + 0.27 * strands + 0.13 * filaments)
                     * (1.0 - smoothstep(1.40, 2.12, air));
        float3 solar_gold = float3(1.0, 0.56, 0.22);
        float3 corona_color = lerp(solar_gold, float3(0.51, 0.16, 0.14), smoothstep(0.03, 0.88, air));
        light += corona_color * (0.68 * corona * (asset_params.y * 0.01));
        light += float3(1.0, 0.82, 0.52) * (0.48 * exp2(-47.0 * air));
        float flares = prominence(angle, air, -2.48 + 0.18 * sin(slow), 0.112, 0.245)
                     + 0.82 * prominence(angle, air, 0.53 + 0.10 * cos(slow), 0.084, 0.178)
                     + 0.74 * prominence(angle, air, 1.76 + 0.20 * sin(slow * 0.83), 0.071, 0.146);
        light += float3(1.0, 0.24, 0.105) * flares * 0.43 * smoothstep(0.0, 0.025, air);
        float sun = 1.0 - smoothstep(1.0 - pixel, 1.0 + pixel, radius);
        float grain = 0.88 + 0.12 * sin(p.x * 146.0 + sin(p.y * 183.0 + slow) * 2.3);
        light = lerp(light, grain * float3(1.0, 0.77, 0.41), sun);
    }

    // The small offset gives a bright crescent that gradually changes side.
    float2 moon = p / 0.169 - float2(0.085 * cos(slow * 0.57), 0.057 * sin(slow * 0.67 + 0.4));
    float lunar_radius = length(moon);
    float shadow = 1.0 - smoothstep(1.014 - pixel, 1.014 + pixel, lunar_radius);
    float earthshine = saturate(0.55 - moon.x * 0.28 - moon.y * 0.18);
    float3 surface = float3(0.008, 0.010, 0.019) + float3(0.018, 0.020, 0.029) * earthshine;
    return lerp(light, surface, shadow);
}

float4 vertex_main(uint id : SV_VertexID) : SV_Position
{
    float2 corner = float2((id << 1) & 2, id & 2);
    return float4(corner * float2(2, -2) + float2(-1, 1), 0, 1);
}

float4 pixel_main(float4 position : SV_Position) : SV_Target
{
    float2 uv = position.xy / resolution;
    return float4(solar_eclipse(uv), 1.0);
}
