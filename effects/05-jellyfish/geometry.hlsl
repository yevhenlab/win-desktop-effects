cbuffer Frame : register(b0)
{
    float2 resolution;
    float time;
    uint effect;
    float4 reserved_color;
    int4 asset_params;
};

// Match the mesh and buffer layout in jellyfish.rs.
static const uint far_count = 9;
static const uint near_count = 3;
static const uint far_strands = 12;
static const uint near_strands = 22;
static const uint far_segments = 14;
static const uint near_segments = 32;
static const uint far_slices = 28;
static const uint near_slices = 48;
static const uint far_rings = 10;
static const uint near_rings = 16;
static const uint curve_subdivisions = 2;
static const uint far_vertices = 6 * (1 + far_strands * far_segments * curve_subdivisions + far_slices * far_rings);
static const uint near_vertices = 6 * (1 + near_strands * near_segments * curve_subdivisions + near_slices * near_rings);
static const uint far_knots = far_count * far_strands * (far_segments + 1);
static const float tau = 6.2831853;
static const float focal_length = 1.95;

cbuffer JellyGeometry : register(b1)
{
    float4 knots[far_knots + near_count * near_strands * (near_segments + 1)];
    float4 poses[(far_count + near_count) * 4];
};

struct JellyVertex
{
    float4 position : SV_Position;
    float3 view_position : TEXCOORD0;
    float3 normal : TEXCOORD1;
    float3 surface : TEXCOORD2;
    nointerpolation uint material : TEXCOORD3;
    nointerpolation uint fish : TEXCOORD4;
    nointerpolation float strand : TEXCOORD5;
    nointerpolation uint form : TEXCOORD6;
};

float bell_squeeze(float cycle)
{
    return smoothstep(0.01, 0.27, cycle) * (1.0 - smoothstep(0.29, 0.83, cycle));
}

float3 orient_jelly(float3 value, float2 tilt)
{
    float2 s = sin(tilt);
    float2 c = cos(tilt);
    value.yz = float2(value.y * c.x - value.z * s.x, value.y * s.x + value.z * c.x);
    value.xy = float2(value.x * c.y - value.y * s.y, value.x * s.y + value.y * c.y);
    return value;
}

float3 bell_point(float4 pose, float4 profile, float r, float angle)
{
    float latitude = r * 1.5707963;
    float rim = r * r * r * r;
    float contraction = bell_squeeze(frac(pose.x - 0.062 * rim + 0.031 * cos(angle + 0.42)));
    float radial = profile.x * sin(latitude) * (1.0 - profile.z * contraction * r);
    radial *= 1.0 + 0.022 * rim * sin(angle * 8.0);
    float y = (profile.y + (0.15 + 0.18 * profile.z / 0.34) * pose.y) * cos(latitude)
            - rim * (0.035 + profile.w * contraction);
    return float3(cos(angle) * radial, y, sin(angle) * radial);
}

float2 quad_corner(uint corner)
{
    return float2(corner == 2 || corner == 3 || corner == 5,
                  corner == 1 || corner == 4 || corner == 5);
}

JellyVertex jelly_vertex(uint id : SV_VertexID)
{
    // The batch starts at the back of the scene, where the silhouettes need fewer vertices.
    bool distant = id < far_count * far_vertices;
    uint batch_vertex = distant ? id : id - far_count * far_vertices;
    uint vertices_per_fish = distant ? far_vertices : near_vertices;
    uint fish = batch_vertex / vertices_per_fish;
    id = batch_vertex % vertices_per_fish;
    uint pose_index = distant ? fish : fish + far_count;
    float4 body = poses[pose_index * 4];
    float4 pose = poses[pose_index * 4 + 1];
    float4 profile = poses[pose_index * 4 + 2];
    uint form = uint(poses[pose_index * 4 + 3].x);
    uint strand_count = distant ? far_strands : near_strands;
    uint strand_segments = distant ? far_segments : near_segments;
    uint curve_segments = strand_segments * curve_subdivisions;
    uint strand_vertices = strand_count * curve_segments * 6;
    JellyVertex vertex;
    float2 corner = quad_corner(id % 6);
    float3 world_pos;
    vertex.strand = 0.0;
    if (id < 6)
    {
        // A soft light halo sits behind the transparent skin.
        float2 halo = corner * 2.0 - 1.0;
        world_pos = body.xyz + float3(halo.x * 1.64, 0.23 + halo.y * 1.18, 0.14) * body.w;
        vertex.surface = float3(halo, 1.0);
        vertex.normal = float3(0.0, 0.0, 1.0);
        vertex.material = 3;
    }
    else if (id < 6 + strand_vertices)
    {
        uint cell = (id - 6) / 6;
        uint strand = cell / curve_segments;
        uint sample_index = cell % curve_segments + uint(corner.y);
        uint root = (distant ? 0 : far_knots) + (fish * strand_count + strand) * (strand_segments + 1);
        float along = float(sample_index) / curve_segments;
        bool oral_arm = strand >= (distant ? 9 : 18);
        uint link = min(sample_index / curve_subdivisions, strand_segments - 1);
        float t = float(sample_index - link * curve_subdivisions) / curve_subdivisions;
        float3 a = knots[root + max(int(link) - 1, 0)].xyz;
        float3 b = knots[root + link].xyz;
        float3 c = knots[root + link + 1].xyz;
        float3 d = knots[root + min(link + 2, strand_segments)].xyz;
        float3 tangent_start = 0.5 * (c - a);
        float3 tangent_end = 0.5 * (d - b);
        float3 quadratic = 3.0 * (c - b) - 2.0 * tangent_start - tangent_end;
        float3 cubic = 2.0 * (b - c) + tangent_start + tangent_end;
        world_pos = b + t * (tangent_start + t * (quadratic + t * cubic));
        float3 tangent = tangent_start + t * (2.0 * quadratic + 3.0 * t * cubic);
        tangent *= rsqrt(max(dot(tangent, tangent), 0.000001));
        float3 side = cross(-world_pos, tangent);
        side *= rsqrt(max(dot(side, side), 0.0001));
        float strand_phase = float(strand) * 2.399 + float(fish) * 1.67;
        float frill = 0.49 + 0.32 * sin(along * 54.0 + strand_phase)
                           + 0.19 * sin(along * 73.0 + strand_phase * 0.7);
        float width = (0.015 + 0.009 * (0.5 + 0.5 * sin(strand_phase))) * (1.0 - 0.66 * along);
        if (oral_arm)
        {
            float twist = 0.62 * sin(along * 9.0 + strand_phase);
            side = side * cos(twist) + cross(tangent, side) * sin(twist);
            width = lerp(0.049, 0.125, frill) * (1.0 - 0.64 * along);
            if (form == 3)
                width = (0.11 + 0.076 * sin(along * 3.1) + 0.055 * frill)
                        * (1.0 - smoothstep(0.68, 1.0, along));
        }
        else if (form == 3)
            width = 0.0;
        width *= distant && !oral_arm ? 1.27 : 1.0;
        float physical_width = width * body.w;
        // Give fine threads enough screen coverage to stay continuous at a distance.
        float min_width = 2.35 * world_pos.z / (focal_length * resolution.y);
        float render_width = physical_width > 0.0 ? max(physical_width, min_width) : 0.0;
        world_pos += side * (corner.x * 2.0 - 1.0) * render_width;
        vertex.surface = float3(corner.x, along, physical_width / max(render_width, 0.00001));
        vertex.normal = -normalize(world_pos);
        vertex.material = oral_arm ? 2 : 1;
        vertex.strand = strand_phase;
    }
    else
    {
        uint cell = (id - 6 - strand_vertices) / 6;
        uint bell_slices = distant ? far_slices : near_slices;
        uint bell_rings = distant ? far_rings : near_rings;
        float r = (float(cell / bell_slices) + corner.y) / float(bell_rings);
        float angle = (float(cell % bell_slices) + corner.x) * (tau / float(bell_slices));
        world_pos = body.xyz + orient_jelly(bell_point(pose, profile, r, angle), pose.zw) * body.w;
        float latitude = r * 1.5707963;
        float crown = profile.y + 0.22 * pose.y;
        float3 normal = float3(cos(angle) * sin(latitude), (profile.x / crown) * cos(latitude),
                               sin(angle) * sin(latitude));
        vertex.normal = orient_jelly(normalize(normal), pose.zw);
        vertex.surface = float3(r, angle, 1.0);
        vertex.material = 0;
    }

    float aspect = resolution.x / resolution.y;
    vertex.position = float4(world_pos.x * focal_length / aspect, world_pos.y * focal_length,
                             world_pos.z * 0.5, world_pos.z);
    vertex.view_position = world_pos;
    vertex.fish = pose_index;
    vertex.form = form;
    return vertex;
}

float4 jelly_pixel(JellyVertex vertex) : SV_Target
{
    float glow_gain = asset_params.x * 0.01;
    bool distant = vertex.fish < far_count;
    float depth = vertex.view_position.z;
    float fog = distant ? lerp(0.85, 0.41, smoothstep(10.0, 24.0, depth))
                        : saturate(1.52 - depth * 0.087);
    uint palette = distant ? (vertex.fish + 2) % 5 : vertex.fish - far_count;
    float3 inner;
    float3 middle;
    float3 rim;
    float3 accent;
    if (palette == 0)
    {
        inner = float3(0.25, 0.035, 0.94);
        middle = float3(0.94, 0.055, 0.70);
        rim = float3(1.0, 0.15, 0.43);
        accent = float3(1.0, 0.46, 0.09);
    }
    else if (palette == 1)
    {
        inner = float3(0.96, 0.088, 0.24);
        middle = float3(1.0, 0.36, 0.040);
        rim = float3(1.0, 0.85, 0.16);
        accent = float3(0.95, 0.15, 0.62);
    }
    else if (palette == 2)
    {
        inner = float3(0.075, 0.19, 1.0);
        middle = float3(0.048, 0.90, 1.0);
        rim = float3(0.43, 1.0, 0.33);
        accent = float3(0.63, 0.17, 1.0);
    }
    else if (palette == 3)
    {
        inner = float3(0.11, 0.22, 0.86);
        middle = float3(0.15, 0.90, 0.38);
        rim = float3(0.77, 1.0, 0.21);
        accent = float3(0.05, 0.72, 1.0);
    }
    else
    {
        inner = float3(0.14, 0.12, 0.87);
        middle = float3(0.49, 0.27, 0.96);
        rim = float3(0.47, 0.80, 1.0);
        accent = float3(0.94, 0.25, 0.94);
    }
    if (vertex.form == 3)
    {
        inner = float3(0.14, 0.22, 0.86);
        middle = float3(0.24, 0.67, 1.0);
        rim = float3(0.57, 0.76, 1.0);
        accent = float3(0.72, 0.36, 1.0);
    }
    if (distant)
    {
        const float3 water = float3(0.16, 0.42, 0.68);
        inner = lerp(inner, water, 0.27);
        middle = lerp(middle, water, 0.23);
        rim = lerp(rim, water, 0.19);
        accent = lerp(accent, water, 0.25);
    }

    if (vertex.material == 3)
    {
        float dist = dot(vertex.surface.xy, vertex.surface.xy);
        float glow = exp2(-5.2 * dist) * (1.0 - smoothstep(0.32, 1.0, dist));
        return float4(lerp(middle, rim, 0.25) * (0.14 * glow * fog * glow_gain), 0.046 * glow * fog);
    }

    float3 color;
    float alpha;
    if (vertex.material == 0)
    {
        float r = vertex.surface.x;
        float angle = vertex.surface.y;
        float3 normal = normalize(vertex.normal);
        float3 eye = normalize(-vertex.view_position);
        float rim_view = 1.0 - abs(dot(eye, normal));
        float fresnel = rim_view * rim_view;
        float light = saturate(dot(normal, normalize(float3(-0.42, 0.82, -0.38))));
        float gloss = pow(saturate(dot(normal, normalize(float3(-0.32, 0.69, -0.65)))), 17.0);
        float lip = exp2(-450.0 * (r - 0.976) * (r - 0.976));
        float veins = pow(0.5 + 0.5 * cos(angle * 10.0 + sin(r * 7.6) * 0.63), 7.0)
                    * smoothstep(0.19, 0.62, r);
        float ring = exp2(-36.0 * abs(r - 0.77));
        float cloudy = 0.68 + 0.32 * sin(angle * 4.0 + r * 13.0 + 0.74 * sin(r * 8.1 - time * 0.42));
        float glow_shift = 0.5 + 0.5 * sin(angle * 3.0 + r * 9.0 - time * 0.52);
        float3 pigment = lerp(inner, middle, smoothstep(0.10, 0.88, r));
        pigment = lerp(pigment, accent, 0.50 * glow_shift * smoothstep(0.17, 0.91, r));
        pigment = lerp(pigment, rim, 0.48 * lip + 0.23 * fresnel);
        alpha = saturate((0.19 + 0.13 * cloudy + 0.31 * fresnel + 0.22 * lip + 0.08 * veins) * fog);
        color = pigment * (0.64 + 0.49 * light) * alpha
              + rim * (0.42 * lip + 0.27 * fresnel + 0.16 * veins + 0.083 * ring) * fog
              + lerp(rim, float3(1.0, 0.94, 0.92), 0.57) * (0.29 * gloss * fog)
              + accent * (0.13 * glow_shift * cloudy + 0.07 * ring) * fog;
        if (vertex.form == 3)
        {
            float2 spot_grid = float2(angle * 16.0 / tau + 0.47 * floor(r * 5.6), r * 5.6);
            float2 cell = floor(spot_grid);
            float offset = frac(sin(dot(cell, float2(15.93, 41.61))) * 1131.73);
            float2 delta = frac(spot_grid) - float2(0.27 + 0.45 * offset, 0.32 + 0.30 * frac(offset * 3.19));
            float spots = (1.0 - smoothstep(0.064, 0.18, length(delta)))
                        * smoothstep(0.17, 0.30, r) * (1.0 - smoothstep(0.94, 1.0, r));
            color += float3(0.56, 0.82, 1.0) * (0.68 * spots * fog);
        }
        return float4(color * glow_gain, alpha);
    }

    float across = abs(vertex.surface.x * 2.0 - 1.0);
    float along = vertex.surface.y;
    float core = 1.0 - smoothstep(0.06, 1.0, across);
    float inner_line = exp2(-5.3 * across * across);
    float fade = (1.0 - smoothstep(0.87, 1.0, along)) * fog * vertex.surface.z;
    float flare = 0.5 + 0.5 * sin(along * 15.0 + vertex.strand);
    float shimmer = 0.5 + 0.5 * sin(along * 11.0 - time * 0.76 + vertex.strand * 0.38);
    float color_shift = smoothstep(0.12, 0.89, along) * (0.61 + 0.39 * shimmer);
    if (vertex.material == 2)
    {
        float lace = 0.52 + 0.48 * sin(along * 77.0 + vertex.surface.x * 7.0 + vertex.strand);
        color = lerp(inner, middle, 0.58 + 0.29 * lace);
        color = lerp(color, rim, 0.30 * flare + 0.22 * lace);
        color = lerp(color, accent, 0.20 * shimmer + 0.57 * color_shift);
        alpha = core * fade * (0.40 + 0.25 * lace);
        color = color * alpha + lerp(rim, accent, color_shift) * (0.27 * core * fade * lace);
    }
    else
    {
        color = lerp(lerp(inner, middle, 0.60), rim, 0.29 + 0.45 * flare);
        color = lerp(color, accent, 0.18 * shimmer + 0.68 * color_shift);
        alpha = core * fade * (0.52 + 0.28 * flare);
        color *= alpha + 0.37 * inner_line * core * fade;
    }
    return float4(color * glow_gain, saturate(alpha));
}
