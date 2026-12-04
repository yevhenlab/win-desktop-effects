cbuffer Frame : register(b0)
{
    float2 resolution;
    float time;
    uint effect;
    float4 reserved_color;
    int4 asset_params;
};

// Match the fixed-length chains and subdivisions in aurora.rs.
static const uint links = 36;
static const uint curtain_count = 5;
static const uint nodes_per_curtain = links + 1;
static const uint vertical_rows = 5;
static const uint surface_subdivisions = 2;
static const uint glow_subdivisions = 3;
static const uint surface_cells = links * surface_subdivisions * vertical_rows;
cbuffer AuroraGeometry : register(b1)
{
    float4 nodes[curtain_count * nodes_per_curtain];
    float4 curtains[curtain_count];
};

struct CurtainVertex
{
    float4 position : SV_Position;
    float near_clip : SV_ClipDistance;
    float3 surface : TEXCOORD0;
    float3 world : TEXCOORD1;
    float3 normal : TEXCOORD2;
    nointerpolation float4 appearance : TEXCOORD3;
};

float random_cell(float cell, float seed)
{
    float3 p = frac(float3(cell, seed, cell) * 0.1031);
    p += dot(p, p.yzx + 33.33);
    return frac((p.x + p.y) * p.z);
}

float glow_noise(float x, float seed)
{
    float f = frac(x);
    return lerp(random_cell(floor(x), seed), random_cell(floor(x) + 1.0, seed), f * f * (3.0 - 2.0 * f));
}

CurtainVertex aurora_vertex(uint id : SV_VertexID, uint instance : SV_InstanceID)
{
    CurtainVertex vertex = (CurtainVertex)0;
    vertex.appearance = curtains[instance];
    if (vertex.appearance.x <= 0.0)
    {
        vertex.position = float4(2, 2, 0.5, 1);
        vertex.near_clip = -1.0;
        return vertex;
    }

    uint cell = id / 6;
    uint corner = id % 6;
    bool glow = cell >= surface_cells;
    uint strip = (glow ? cell - surface_cells : cell) / vertical_rows;
    uint row = cell % vertical_rows;
    uint right = (corner == 2 || corner == 3 || corner == 5) ? 1 : 0;
    uint top = (corner == 1 || corner == 4 || corner == 5) ? 1 : 0;
    float index = glow ? float(strip) / float(glow_subdivisions)
                       : float(strip + right) / float(surface_subdivisions);
    uint knot = min(uint(index), links - 1);
    float t = index - float(knot);
    uint base = instance * nodes_per_curtain;
    float4 p0 = nodes[base + max(int(knot) - 1, 0)];
    float4 p1 = nodes[base + knot];
    float4 p2 = nodes[base + knot + 1];
    float4 p3 = nodes[base + min(knot + 2, links)];
    // A smooth spline through the links rounds the silhouette and the fold normals.
    float4 a = 0.5 * (p2 - p0);
    float4 b = p0 - 2.5 * p1 + 2.0 * p2 - 0.5 * p3;
    float4 c = 0.5 * (p3 - p0 + 3.0 * (p1 - p2));
    float4 node = p1 + t * (a + t * (b + t * c));
    float3 tangent = (a + t * (2.0 * b + 3.0 * t * c)).xyz;
    float3 normal = normalize(float3(-tangent.z, 0.0, tangent.x));
    float height = float(row + top) / float(vertical_rows);
    float along = index / float(links);

    // The lower edge follows the chain while traveling gusts billow the higher fabric.
    float3 world = node.xyz;
    float travel = vertex.appearance.z;
    float seed = vertex.appearance.w;
    float gust = glow_noise((along - travel * 0.76) * 4.3 + time * 0.10, seed * 37.0 + 5.0);
    float lean = (0.09 + gust * 0.16) * sin((along - travel) * 12.0 + seed * 6.28);
    float flutter = (0.02 + gust * 0.08) * sin((along - travel * 1.37) * 25.0 + height * 1.9 + seed * 17.0);
    float loose_edge = smoothstep(0.10, 0.95, height);
    world += normal * (loose_edge * (lean + flutter));
    world.y += (height - 0.11) * node.w;
    float across = 2.0;
    if (glow)
    {
        // Sample between the links so the overlapping glow has no visible segment spacing.
        across = 2.0 * float(right) - 1.0;
        float3 view_right = normalize(float3(world.z, 0.0, -world.x));
        float thickness = lerp(0.145, 0.112, height);
        world += view_right * across * thickness;
    }
    world.y -= 0.18;
    float aspect = resolution.x / resolution.y;
    vertex.position = float4(world.x * 2.85 / aspect, world.y * 2.85 - world.z * 0.69,
                             world.z * 0.5, world.z);
    vertex.near_clip = world.z - 0.49;
    vertex.surface = float3(along, height, across);
    vertex.world = world;
    vertex.normal = normal;
    return vertex;
}

float4 aurora_pixel(CurtainVertex vertex) : SV_Target
{
    float along = vertex.surface.x;
    float height = vertex.surface.y;
    float seed = vertex.appearance.y;
    float travel = vertex.appearance.z;
    float wave = (along - travel) * 3.55;
    float material = along * 3.55;
    float group = glow_noise(material * 1.85 + 0.67 * height, seed * 39.0 + 12.0);
    float activity = 0.28 + 0.72 * smoothstep(0.04, 0.66,
        glow_noise(wave * 1.7 + 0.43 * height, seed * 24.0 + 5.0));
    float ends = smoothstep(0.0, 0.13, along) * (1.0 - smoothstep(0.85, 1.0, along));
    float distance_fade = smoothstep(0.49, 0.92, vertex.world.z)
                        * lerp(1.10, 0.68, smoothstep(1.2, 4.0, vertex.world.z));
    float facing = abs(dot(normalize(vertex.normal), normalize(vertex.world)));

    float bottom = smoothstep(0.015, 0.125, height);
    float veil = bottom * (1.0 - smoothstep(0.24 + 0.20 * group, 1.0, height));
    float hembase = height - 0.118;
    float lip = exp2(-780.0 * hembase * hembase);
    float tint = 0.64 * sin(material * 3.2 + seed * 6.28)
               + 0.36 * sin(wave * 6.1 - time * 0.07);
    float violet = smoothstep(0.18, 0.92, tint);
    float teal = smoothstep(-0.7, 0.33, tint);
    float3 green = lerp(float3(0.24, 0.90, 0.34), float3(0.09, 0.80, 0.78), teal);
    float3 color = lerp(green, float3(0.57, 0.32, 0.99), 0.88 * violet);
    float weight = activity * ends * distance_fade * vertex.appearance.x;
    float shimmer = glow_noise((along - travel * 1.37) * 6.3 - 0.87 * height, seed * 33.0 + 19.0);
    weight *= lerp(0.86, 1.14, shimmer);
    if (vertex.surface.z < 1.5)
    {
        float profile = saturate(1.0 - vertex.surface.z * vertex.surface.z);
        float falloff = profile * profile * profile;
        float halo = (0.70 * veil + 0.30 * lip) * falloff;
        float intensity = lerp(0.059, 0.032, smoothstep(0.11, 0.77, facing)) / float(glow_subdivisions);
        return float4(color * (halo * intensity * weight * (asset_params.y * 0.01)), 0.0);
    }

    float sheet = lerp(0.47, 0.68, group);
    float core = lerp(0.08, 0.86, smoothstep(0.06, 0.44, facing));
    float red_cap = smoothstep(0.36, 0.66, height) * (1.0 - smoothstep(0.66, 1.0, height));
    float pink = exp2(-1420.0 * (height - 0.081) * (height - 0.081)) * smoothstep(0.12, 0.91, tint);
    float3 light = color * (0.74 * veil * sheet + 0.16 * lip)
                 + float3(0.65, 0.13, 0.28) * red_cap * (1.0 - teal) * 0.21
                 + float3(0.78, 0.24, 0.60) * pink * 0.18;
    return float4(light * (weight * core * (asset_params.y * 0.01)), 0.0);
}
