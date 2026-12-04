cbuffer Frame : register(b0)
{
    float2 resolution;
    float time;
    uint effect;
    float4 reserved_color;
    int4 asset_params;
};

Texture2D<float4> log_bed : register(t0);
Texture2D<float4> flame_atlas : register(t1);
SamplerState artwork_sampler : register(s0);
static const float fire_aspect = 1672.0 / 941.0;
static const float tau = 6.2831853;

float2 image_scale()
{
    float ratio = (resolution.x / resolution.y) / fire_aspect;
    return min(float2(ratio, 1.0 / ratio), 1.0);
}

float2 image_origin(float2 scale)
{
    return (1.0 - scale) * float2(0.50, 0.56);
}

float random(float2 p)
{
    float3 q = frac(float3(p.xyx) * float3(0.1031, 0.1030, 0.0973));
    q += dot(q, q.yzx + 33.33);
    return frac((q.x + q.y) * q.z);
}

float noise(float2 p)
{
    float2 cell = floor(p);
    float2 f = frac(p);
    f *= f * (3.0 - 2.0 * f);
    return lerp(lerp(random(cell), random(cell + float2(1, 0)), f.x),
                lerp(random(cell + float2(0, 1)), random(cell + 1.0), f.x), f.y);
}

float3 fire(float2 uv, float4 painting)
{
    float2 p = float2((uv.x - 0.5) * fire_aspect, 0.81 - uv.y);
    float t = time;
    float flicker = 0.64 + 0.22 * sin(2.0 * t + 0.6 * sin(3.31 * t)) + 0.13 * sin(5.3 * t);
    float lighting = exp2(-8.5 * p.x * p.x - 27.0 * p.y * p.y);
    float hot_coals = smoothstep(0.045, 0.42, painting.r - painting.g);
    float3 color = painting.rgb * (1.0 + lighting * float3(0.46, 0.27, 0.08) * flicker);
    color += lighting * float3(0.05, 0.014, 0.003) * (0.57 + flicker);
    color += hot_coals * lighting * float3(0.16, 0.055, 0.005) * flicker;
    if (abs(p.x) > 0.48 || p.y < -0.015 || p.y > 0.74)
        return color;

    float wisp = noise(p * float2(10.3, 9.4) - float2(0.11, 0.29) * t);
    float2 smoke = p - float2(0.032 + 0.17 * p.y + 0.075 * (wisp - 0.5), 0.24);
    float mist = exp2(-19.0 * smoke.x * smoke.x - 4.2 * smoke.y * smoke.y)
               * smoothstep(0.12, 0.34, p.y) * (1.0 - smoothstep(0.50, 0.74, p.y));
    color += float3(0.076, 0.056, 0.045) * mist * (0.14 + 0.86 * wisp * wisp);

    // Bend and stretch photographic flame folds as turbulent air rises from the coals.
    static const float4 roots[6] = {
        float4(-0.262, 0.004, 0.091, 0.186), float4(-0.176, 0.032, 0.127, 0.285),
        float4(-0.078, 0.048, 0.140, 0.441), float4(0.025, 0.046, 0.128, 0.355),
        float4(0.127, 0.036, 0.133, 0.312), float4(0.223, 0.008, 0.106, 0.215)
    };
    static const float elements[6] = { 0.0, 2.0, 1.0, 3.0, 0.0, 2.0 };
    // All tongues share the same upward airflow in scene units, regardless of their height.
    float rising = p.y - 0.21 * t;
    float2 flow = float2(14.0 * p.x - 0.28 * t, 11.0 * rising);
    float curl = noise(flow);
    float billow = noise(flow * 1.79 + float2(3.1, -1.7));
    float filament = noise(flow * float2(3.32, 1.64) + float2(-3.3, 7.2));
    float3 emission = 0.0;
    [unroll]
    for (int i = 0; i < 6; ++i)
    {
        float4 root = roots[i];
        float flick = sin(2.61 * t - i * 1.93);
        float height = 0.84 * root.w + 0.052 * flick + 0.024 * sin(4.39 * t + 1.18 * i);
        float y = (p.y - root.y) / (height * (asset_params.x * 0.01));
        float rise = saturate(y);
        float bend = rise * (0.14 * (curl - 0.43) + 0.070 * (billow - 0.5)
                            + 0.038 * sin(-11.0 * rising + 1.31 * i));
        float x = (p.x - root.x - bend - 0.017 * (filament - 0.5)) / root.z;
        if (abs(x) < 1.0 && y > 0.0 && y < 1.14)
        {
            float atlas_x = 0.25 * elements[i] + 0.125 + 0.118 * x;
            float stretch = 0.13 * rise * (billow - 0.5) + 0.048 * (filament - 0.5);
            float atlas_y = 0.863 - 0.777 * saturate(y + stretch);
            float3 folds = max(0.0, flame_atlas.SampleLevel(artwork_sampler, float2(atlas_x, atlas_y), 0.0).rgb - 0.012);
            float fade = smoothstep(0.0, 0.10, y) * (1.0 - smoothstep(0.95, 1.14, y));
            float strength = fade * (0.73 + 0.25 * flick + 0.35 * filament);
            emission += folds * folds * strength;
        }
    }

    // A mask keeps the foreground timber solid while light escapes through warm seams.
    float clear = 1.0 - painting.a * (0.99 - 0.86 * hot_coals);
    float halo = exp2(-14.0 * p.x * p.x - 23.0 * (p.y - 0.13) * (p.y - 0.13));
    color += float3(0.118, 0.031, 0.005) * halo * (0.78 + 0.31 * flicker);
    return sqrt(color * color + emission * clear * clear);
}

float4 fire_vertex(uint vertex : SV_VertexID) : SV_Position
{
    float2 corner = float2((vertex << 1) & 2, vertex & 2);
    return float4(corner * float2(2, -2) + float2(-1, 1), 0, 1);
}

float4 fire_pixel(float4 position : SV_Position) : SV_Target
{
    float2 scale = image_scale();
    float2 uv = position.xy / resolution * scale + image_origin(scale);
    float4 painting = log_bed.Sample(artwork_sampler, uv);
    return float4(saturate(fire(uv, painting)), 1.0);
}

static const float2 quad_corners[6] = {
    float2(0, 0), float2(1, 0), float2(0, 1),
    float2(0, 1), float2(1, 0), float2(1, 1)
};

struct Spark
{
    float4 position : SV_Position;
    float2 local : TEXCOORD0;
    float4 tint : COLOR0;
};

Spark spark_vertex(uint vertex : SV_VertexID, uint id : SV_InstanceID)
{
    float2 seed = float2(id * 7.13, 43.1);
    float a = random(seed);
    float b = random(seed + 9.7);
    float c = random(seed + 19.9);
    float d = random(seed + 51.3);
    float age = frac(time * (0.09 + 0.16 * c) + b);
    float lift = 0.48 * age - 0.16 * age * age;
    float2 center = float2(0.5 + 0.23 * (a - 0.5) + (b - 0.35) * 0.19 * age
                                + 0.033 * sin(7.0 * age + tau * d) * age,
                           0.763 - lift * (0.65 + 0.8 * d));
    float2 size = (0.0010 + 0.0016 * c * c) * float2(1.0, 1.7 + b);
    float angle = -0.29 + 0.58 * a;
    float flicker = sin(21.0 * age + 5.0 * a);
    float alpha = smoothstep(0.0, 0.10, age) * (1.0 - smoothstep(0.33, 0.98, age))
                * (0.57 + 0.43 * flicker * flicker);

    float2 local = quad_corners[vertex] * 2.0 - 1.0;
    float2 offset = local * size;
    float2 rotated = float2(cos(angle) * offset.x - sin(angle) * offset.y,
                            sin(angle) * offset.x + cos(angle) * offset.y);
    float2 scale = image_scale();
    float2 screen = (center + rotated * float2(1.0 / fire_aspect, 1.0)
                     - image_origin(scale)) / scale;

    Spark result;
    result.position = float4(screen * float2(2, -2) + float2(-1, 1), 0, 1);
    result.local = local;
    result.tint = float4(1.0, 0.35 + 0.36 * c, 0.06 + 0.18 * c, alpha);
    return result;
}

float4 spark_pixel(Spark spark) : SV_Target
{
    float radius = dot(spark.local, spark.local);
    float alpha = float(asset_params.y) * exp2(-5.6 * radius) * (1.0 - smoothstep(0.48, 0.98, radius)) * spark.tint.a;
    float3 color = lerp(spark.tint.rgb, float3(1.0, 0.94, 0.61), 0.60 * exp2(-14.0 * radius));
    return float4(color * alpha, alpha);
}
