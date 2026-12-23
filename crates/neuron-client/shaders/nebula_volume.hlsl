// The volumetric nebula's ray march (work package P6.4, decision O7). The
// C++ client's own shader is not in the data (fact F12); this one is
// written for the registers `nebula_volume.cpp` fills, which
// `render::volume` keeps by number. Shader model 6.1, HLSL 2021.
//
// One nebula, one full-screen pass into the low-resolution target. The
// output is the light scattered to the camera (rgb) and what the medium
// lets through (a); `nebula_composite.hlsl` puts it over the scene.
//
// Positions are relative to the camera. The zone's unit space is the one
// where its surface is |q| = 1. A distance along a ray is in metres from
// the camera.

#define MAX_STEPS 128
#define SHADOW_STEPS 6
#define SHADOW_STEPS_HALF 3
#define MAX_EXCLUSIONS 8
#define MAX_LIGHTS 4
#define MAX_SPHERES 4
#define MAX_GLOWS 3
// The light the clouds scatter, of what the haze gets: in the open medium
// and about a clearing the camera is in.
#define CLOUD_LIGHT 1.5
#define CLEARING_LIGHT 4.5
// The strikes' light, of what the registers give.
#define STRIKE 1.0
// The large shapes seen from outside: the key light on them, of its light
// inside, and the density between them and in them, of the haze's inside.
#define FAR_KEY 10.0
#define FAR_GAP 0.02
#define FAR_BODY 5.0
// The star's glow in the haze: how bright, and 1 over the angle in radians
// it falls off over.
#define SUN_GLOW 4.4
#define SUN_FALLOFF 9.7

cbuffer PixelRegisters : register(b0)
{
    float4 ProjZ;                              // c0   depth = (x z + y) / (z z + w)
    float4 ViewRect;                           // c1   the camera's viewport in uv: left, top, width, height
    float4 InvScale;                           // c2   1 / projection scale x, y; half a scene texel x, y
    float4 ViewRow[3];                         // c3   world to view
    float4 ZoneCentre;                         // c6
    float4 ZoneRow[3];                         // c7   to the zone's unit space
    float4 March;                              // c10  steps, longest march, step distribution, jitter
    float4 Medium;                             // c11  haze and cloud extinction, clear radius, debug view
    float4 NoiseUp;                            // c12  the zone's up axis, layer stretch - 1
    float4 TileOffset[3];                      // c13  base, detail, warp: offset, 1 / tile
    float4 Shape;                              // c16  cloud threshold, 1 / ramp, erosion, wispiness
    float4 Warp;                               // c17  warp amplitude, cloud near fade start and end, haze tail
    float4 HazeAlbedo;                         // c18
    float4 HazeGlow;                           // c19  w: 1 / clear radius
    float4 CloudGlow;                          // c20  w: powder strength
    float4 PuffColourA;                        // c21  w: powder optical depth of a full cloud
    float4 PuffColourB;                        // c22  w: 1 / cloud near fade width
    float4 Ambient;                            // c23  w: occlusion optical depth
    float4 OcclusionProbe;                     // c24  in noise space
    float4 KeyDir;                             // c25  toward the key light; w: forward g
    float4 KeyColour;                          // c26  w: backward g
    float4 KeyNoise;                           // c27  the key direction in noise space; w: backward weight
    float4 Scatter;                            // c28  octave strength, extinction, phase; extinction^2
    float4 ShadowStep[SHADOW_STEPS];           // c29  distance, optical depth of a full cloud
    float4 Counts;                             // c35  exclusions, lights, tonemap here, exposure
    float4 TargetSize;                         // c36  width, height, Reinhard white
    float4 ExclusionCentre[MAX_EXCLUSIONS];    // c37  w: 1 / edge fraction
    float4 ExclusionRow0[MAX_EXCLUSIONS];      // c45  w: haze scale inside - 1
    float4 ExclusionRow1[MAX_EXCLUSIONS];      // c53  w: bounding radius
    float4 ExclusionRow2[MAX_EXCLUSIONS];      // c61
    float4 LightPos[MAX_LIGHTS];               // c69  w: cloud amount at the light
    float4 LightColour[MAX_LIGHTS];            // c73  w: squared distance to the camera
    float4 Lod;                                // c77  start, 1 / range, step fraction, shadow switch
    float4 Exterior;                           // c78  strength, pixel angle, 1 / detail texel, no scene depth
    float4 Budget;                             // c79  not read
    float4 MacroShadow;                        // c80  x: extinction of the large-scale haze shadow
    float4 ShadowStepHalf[SHADOW_STEPS_HALF];  // c81
    float4 LightShape;                         // c84  core^2, 1 / radius^2, 1 - g^2, shadow density
    float4 LightMore;                          // c85  1 / core glow^2, haze scale, core emission, midpoint sample
    float4 LightExtra;                         // c86  cores through everything, radius^2, 1 + g^2, 2 g
    float4 PuffColourDelta;                    // c87  b - a
    float4 Shell;                              // c88  1 / width, displacement, displacement start, coverage rise
    float4 Halo;                               // c89  end, 1 / extent, density, drawn bound^2
    float4 ShellNoise;                         // c90  offset, frequency
    float4 ShellMore;                          // c91  exterior term, far softening, far detail fade, ramp middle
    float4 KeyLocal;                           // c92  the key direction in the zone's unit space, its length^2
    float4 FarSphere[MAX_SPHERES];             // c93  w: |centre|^2 - radius^2
    float4 StarGlow[MAX_GLOWS];                // c97  w: 1 / glow radius
    float4 StarDistance;                       // c100
    float4 StarWeight;                         // c101
    float4 AsteroidFade;                       // c102 fade end, 1 / band, last depth of a fading rock
};

Texture2D<float4> SceneDepth : register(t0);
Texture3D<float4> Noise : register(t1);
SamplerState NoiseSampler : register(s1);

struct VsIn
{
    float3 position : POSITION;
    float2 uv : TEXCOORD0;
};

struct VsOut
{
    float4 position : SV_Position;
    float2 uv : TEXCOORD0;
};

VsOut vs_main(VsIn i)
{
    VsOut o;
    o.position = float4(i.position, 1.0);
    o.uv = i.uv;
    return o;
}

float4 noise(float3 at)
{
    return Noise.SampleLevel(NoiseSampler, at, 0.0);
}

float3 to_zone(float3 p)
{
    return float3(dot(ZoneRow[0].xyz, p), dot(ZoneRow[1].xyz, p), dot(ZoneRow[2].xyz, p));
}

float3 to_noise(float3 p)
{
    return p + NoiseUp.xyz * (dot(NoiseUp.xyz, p) * NoiseUp.w);
}

// Henyey-Greenstein, 1 for an isotropic medium.
float phase(float g, float cosine)
{
    float base = max(1.0 + g * g - 2.0 * g * cosine, 1.0e-4);
    return (1.0 - g * g) / (base * sqrt(base));
}

// The two lobes of the key light, their asymmetry scaled by `spread`.
float key_phase(float cosine, float spread)
{
    return lerp(phase(KeyDir.w * spread, cosine), phase(-KeyColour.w * spread, cosine), KeyNoise.w);
}

// Interleaved gradient noise.
float dither(float2 pixel)
{
    return frac(52.9829189 * frac(dot(pixel, float2(0.06711056, 0.00583715))));
}

// The brightest channel is mapped and the others keep their share of it, so
// that the nebula's own hue stays.
float3 tonemap(float3 colour)
{
    float p = max(max(colour.r, colour.g), max(colour.b, 1.0e-6));
    if (Counts.z > 1.5)
        return colour * (saturate(p * (2.51 * p + 0.03) / (p * (2.43 * p + 0.59) + 0.14)) / p);
    if (Counts.z > 0.5)
        return colour * (saturate(p * (1.0 + p / (TargetSize.z * TargetSize.z)) / (1.0 + p)) / p);
    return colour;
}

// The large shapes, seen from outside: the medium's density in the zone's
// unit space, FAR_GAP to FAR_BODY. Three lookups turned against each other,
// so that no tile is seen again.
float shapes(float3 q)
{
    float3 a = float3(q.x * 0.8 - q.z * 0.6, q.y, q.x * 0.6 + q.z * 0.8);
    float3 b = float3(q.x * 0.36 + q.y * 0.93, q.x * 0.93 - q.y * 0.36, q.z);
    float value = 0.45 * noise(q * 0.47 + ShellNoise.xyz).a + 0.35 * noise(a * 0.71 + ShellNoise.zxy).r
        + 0.2 * noise(b * 1.87 + ShellNoise.yzx).r;
    float body = smoothstep(0.42, 0.66, value);
    return lerp(FAR_GAP, FAR_BODY, body * body);
}

// The coverage cut of a ray's clouds: the threshold's middle and the ramp,
// widened with the distance.
struct Ramp
{
    float middle;
    float slope;
};

// The base shape's cloud amount at a warped point in noise space.
float base_cloud(float3 at, Ramp ramp)
{
    float value = noise(at * TileOffset[0].w + TileOffset[0].xyz).r;
    return saturate((value - ramp.middle) * ramp.slope + 0.5);
}

// What the medium is at a point.
struct Sample
{
    float haze;    // density, 1 in the open core
    float cloud;   // density after erosion
    float mask;    // what the zone, the exclusions and the near fade leave of a cloud
    float3 warped; // the point in noise space, warped
    Ramp ramp;     // the coverage cut there
    float blend;   // the puff colours' blend
};

// How far a point is in an exclusion zone: 0 at its surface, 1 past its edge.
float in_exclusion(float3 p, int i)
{
    float3 e = p - ExclusionCentre[i].xyz;
    float3 l = float3(dot(ExclusionRow0[i].xyz, e), dot(ExclusionRow1[i].xyz, e),
                      dot(ExclusionRow2[i].xyz, e));
    float inside = saturate((1.0 - length(l)) * ExclusionCentre[i].w);
    return inside * inside * (3.0 - 2.0 * inside);
}

Sample medium(float3 p, float distance, float lod, float far, int exclusions)
{
    Sample s;
    s.haze = 0.0;
    s.cloud = 0.0;
    s.mask = 0.0;
    s.warped = 0.0;
    s.ramp.middle = 1000.0;
    s.ramp.slope = 1.0;
    s.blend = 0.0;

    // The outer shell: the medium thins out over its width, its radius
    // displaced; past the surface a thin halo.
    float3 q = to_zone(p - ZoneCentre.xyz);
    float r = length(q);
    if (r > Shell.z)
        r += Shell.y * (2.0 * noise(q * ShellNoise.w + ShellNoise.xyz).a - 1.0);
    float outer = saturate((r - 1.0) * Shell.x + 1.0);
    float body = (1.0 - outer * outer * outer * outer) * (1.0 + ShellMore.x * outer);
    float halo = saturate(1.0 - max(r - 1.0, 0.0) * Halo.y) * Halo.z * outer;
    // Near the zone the halo is thicker, so that the haze comes gradually.
    float haze = body + halo * halo / max(Halo.z, 1.0e-4) * (3.0 - 2.0 * far);
    if (haze <= 0.0)
        return s;

    float open = 1.0;
    float thin = 1.0;
    for (int i = 0; i < exclusions; ++i)
    {
        float inside = in_exclusion(p, i);
        thin = min(thin, 1.0 + ExclusionRow0[i].w * inside);
        open *= 1.0 - inside;
    }

    // From outside the shapes stand out, and carry the clouds.
    float shape = far > 0.0 ? lerp(1.0, shapes(q), far) : 1.0;
    float clear = HazeGlow.w > 0.0 ? smoothstep(0.0, 1.0, saturate(distance * HazeGlow.w)) : 1.0;
    s.haze = haze * thin * clear * shape;

    float near = saturate((distance - Warp.y) * PuffColourB.w);
    s.mask = saturate(body) * open * near * shape;
    if (s.mask <= 0.0 || ShellMore.w > 100.0)
        return s;

    // The clouds: a warped base shape cut at the coverage, which rises
    // toward the surface, its edges eroded by the detail lookup.
    float rise = outer * outer * Shell.w;
    float soften = 1.0 + ShellMore.y * lod;
    s.ramp.slope = Shape.y / soften;
    s.ramp.middle = ShellMore.w + rise * (1.0 - Shape.x);
    float3 at = to_noise(p);
    at += (noise(at * TileOffset[2].w + TileOffset[2].xyz).rgb - 0.5) * Warp.x;
    s.warped = at;
    float4 base = noise(at * TileOffset[0].w + TileOffset[0].xyz);
    float cloud = saturate((base.r - s.ramp.middle) * s.ramp.slope + 0.5);
    s.blend = smoothstep(0.3, 0.7, base.a);
    if (cloud > 0.0)
    {
        float detail_left = 1.0 - ShellMore.z * lod;
        if (Exterior.z > 0.0)
            detail_left *= saturate(2.0 - distance * Exterior.y * Exterior.z);
        float edge = 0.5;
        if (detail_left > 0.0)
        {
            float2 cells = noise(at * TileOffset[1].w + TileOffset[1].xyz).gb;
            float billows = dot(cells, float2(0.65, 0.35));
            edge = lerp(0.5, lerp(1.0 - billows, billows, Shape.w), detail_left);
        }
        float cut = edge * Shape.z;
        cloud = saturate((cloud - cut) / max(1.0 - cut, 0.05));
    }
    s.cloud = cloud * s.mask * (1.0 - 0.8 * far);
    return s;
}

// The optical depth of the clouds between a point and the key light.
float key_depth(Sample s, bool coarse)
{
    float depth = 0.0;
    if (coarse)
    {
        for (int i = 0; i < SHADOW_STEPS_HALF; ++i)
        {
            if (ShadowStepHalf[i].y > 0.0)
                depth += base_cloud(s.warped + KeyNoise.xyz * ShadowStepHalf[i].x, s.ramp)
                    * ShadowStepHalf[i].y;
        }
    }
    else
    {
        for (int j = 0; j < SHADOW_STEPS; ++j)
        {
            if (ShadowStep[j].y > 0.0)
                depth += base_cloud(s.warped + KeyNoise.xyz * ShadowStep[j].x, s.ramp) * ShadowStep[j].y;
        }
    }
    return depth * s.mask;
}

// The light that reaches the haze from outside: the key light's part in x,
// the rest's in y.
float2 outside_light(float3 p, float far)
{
    if (MacroShadow.x * far <= 0.0)
        return float2(1.0, 1.0);
    float3 q = to_zone(p - ZoneCentre.xyz);
    float metres = 1.0 / sqrt(KeyLocal.w);
    float3 toward = KeyLocal.xyz * metres;
    // The haze's own depth in three steps toward the light, each longer.
    float depth = 0.0;
    float at = 0.0;
    float size = 0.035;
    for (int i = 0; i < 3; ++i)
    {
        float3 there = q + toward * (at + 0.5 * size);
        depth += shapes(there) * saturate((1.1 - length(there)) * 3.0) * size;
        at += size;
        size *= 2.0;
    }
    float over = shapes(q * 1.1) * max(1.05 - length(q), 0.0);
    float density = MacroShadow.x * metres;
    // Light scattered on the way falls off more slowly than what is left
    // of the beam.
    float2 light = float2(FAR_KEY, 1.0) / (1.0 + density * float2(3.0 * depth, 0.7 * over));
    return lerp(1.0, light, far);
}

// What lightning lights: half way from the medium's colour to white.
float3 whitened(float3 albedo)
{
    return lerp(albedo, max(max(albedo.r, albedo.g), albedo.b), 0.5);
}

// The lightning's light at a point: to the clouds (rgb of the first) and
// to the haze.
void strikes(float3 p, float3 dir, Sample s, int lights, out float3 to_cloud, out float3 to_haze)
{
    to_cloud = 0.0;
    to_haze = 0.0;
    for (int i = 0; i < lights; ++i)
    {
        float3 to = LightPos[i].xyz - p;
        float square = dot(to, to);
        if (square >= LightExtra.y)
            continue;
        float window = 1.0 - square * LightShape.y;
        float fall = window * window * LightShape.x / (LightShape.x + square);
        float away = sqrt(max(square, 1.0e-4));
        float between = 1.0;
        if (LightShape.w > 0.0)
        {
            float cloud = 0.5 * (s.cloud + LightPos[i].w);
            if (LightMore.w > 0.5)
            {
                float middle = base_cloud(s.warped + to_noise(to) * 0.5, s.ramp);
                cloud = (s.cloud + LightPos[i].w + 2.0 * middle) * 0.25;
            }
            between = 1.0 / (1.0 + cloud * Medium.y * away * LightShape.w);
        }
        float cosine = dot(dir, to) / away;
        float base = max(LightExtra.z - LightExtra.w * cosine, 1.0e-4);
        float lobe = LightShape.z * STRIKE / (base * sqrt(base));
        float3 light = LightColour[i].rgb * (fall * between * lobe);
        to_cloud += light;
        to_haze += light * LightMore.y;
    }
}

float4 ps_raymarch(VsOut i) : SV_Target
{
    // The ray through the pixel. Outside the camera's viewport nothing is
    // drawn.
    float2 view_uv = (i.uv - ViewRect.xy) / ViewRect.zw;
    if (any(view_uv < 0.0) || any(view_uv > 1.0))
        return float4(0.0, 0.0, 0.0, 1.0);
    float2 plane = float2(view_uv.x * 2.0 - 1.0, 1.0 - view_uv.y * 2.0) * InvScale.xy;
    float3 ray = ViewRow[0].xyz * plane.x + ViewRow[1].xyz * plane.y - ViewRow[2].xyz;
    float stretch = length(ray);
    float3 dir = ray / stretch;

    // Where the scene ends the ray: its depth, or a far planet drawn
    // without one.
    const float FAR_AWAY = 1.0e9;
    float scene = FAR_AWAY;
    float scene_z = FAR_AWAY;
    if (Exterior.w < 0.5)
    {
        int2 texel = int2(i.uv * (0.5 / InvScale.zw));
        float depth = SceneDepth.Load(int3(texel, 0)).r;
        if (depth < 1.0)
        {
            scene_z = (ProjZ.y - depth * ProjZ.w) / (depth * ProjZ.z - ProjZ.x);
            scene = scene_z * stretch;
        }
    }
    for (int f = 0; f < MAX_SPHERES; ++f)
    {
        float along = dot(FarSphere[f].xyz, dir);
        float root = along * along - FarSphere[f].w;
        if (FarSphere[f].w > 0.0 && along > 0.0 && root > 0.0)
            scene = min(scene, along - sqrt(root));
    }

    // The ray's span through the drawn bound.
    float3 q0 = to_zone(-ZoneCentre.xyz);
    float3 qd = to_zone(dir);
    float qa = max(dot(qd, qd), 1.0e-20);
    float qb = dot(q0, qd);
    float qroot = qb * qb - qa * (dot(q0, q0) - Halo.w);
    if (qroot <= 0.0)
        return float4(0.0, 0.0, 0.0, 1.0);
    qroot = sqrt(qroot);
    float enter = max((-qb - qroot) / qa, 0.0);
    float leave = (-qb + qroot) / qa;
    float last = min(leave, scene);
    if (last <= enter)
        return float4(0.0, 0.0, 0.0, 1.0);

    // The longest march counts from the open core. The outer shell before
    // it, or all of it on a ray that misses the core, comes on top, and
    // its steps are even.
    float core = 1.0 - 1.0 / Shell.x;
    float croot = qb * qb - qa * (dot(q0, q0) - core * core);
    float shell = leave - enter;
    if (core > 0.0 && croot > 0.0 && qb < sqrt(croot))
        shell = max((-qb - sqrt(croot)) / qa - enter, 0.0);
    float extent = min(shell + March.y, leave - enter);
    float spread = lerp(March.z, 1.0, shell / (shell + March.y));
    float march_end = min(last, enter + extent);

    float lod = saturate((enter - Lod.x) * Lod.y);
    float steps = clamp(March.x * lerp(1.0, Lod.z, lod), 1.0, float(MAX_STEPS));
    bool coarse = lod >= Lod.w;
    // The camera from the zone's surface (0) to a third of its size away.
    float far = smoothstep(1.0, 1.35, length(q0));

    // The exclusion zones the ray crosses are among the first of these.
    int exclusions = 0;
    float clearing = 0.0;
    int zones = int(Counts.x + 0.5);
    for (int z = 0; z < zones; ++z)
    {
        float along = clamp(dot(ExclusionCentre[z].xyz, dir), enter, march_end);
        float3 off = dir * along - ExclusionCentre[z].xyz;
        float bound = ExclusionRow1[z].w;
        if (dot(off, off) < bound * bound)
            exclusions = z + 1;
        clearing = max(clearing, in_exclusion(float3(0.0, 0.0, 0.0), z));
    }

    float cloud_light = lerp(CLOUD_LIGHT, CLEARING_LIGHT, clearing);

    int lights = int(Counts.y + 0.5);
    float cosine = dot(dir, KeyDir.xyz);
    float3 lobes = float3(key_phase(cosine, 1.0), key_phase(cosine, Scatter.z) * Scatter.x,
                          key_phase(cosine, Scatter.z * Scatter.z) * Scatter.x * Scatter.x);

    // The haze is lit by light already scattered. About a star it glows in
    // the star's colour.
    float wide = lerp(key_phase(cosine, Scatter.z), 1.0, far);
    float ambient = 0.5 * max(max(Ambient.r, Ambient.g), Ambient.b);
    float3 sun = StarDistance.x > 0.0
        ? KeyColour.rgb * (SUN_GLOW * exp(-SUN_FALLOFF * acos(clamp(cosine, -1.0, 1.0))))
        : float3(0.0, 0.0, 0.0);

    float3 light = 0.0;
    float through = 1.0;
    float4 through_light = 1.0;
    float3 through_star = 1.0;
    float shadow_view = 0.0;

    // The steps are laid over the longest march, so a ray that something
    // ends early keeps its neighbours' samples.
    float offset = lerp(0.5, dither(i.position.xy), March.w);
    float start = enter;
    for (int n = 0; n < MAX_STEPS; ++n)
    {
        if (start >= march_end || float(n) >= steps)
            break;
        float end = min(enter + extent * pow(saturate((float(n) + 1.0) / steps), spread), march_end);
        float size = end - start;
        float distance = start + size * offset;
        float3 p = dir * distance;
        Sample s = medium(p, distance, lod, far, exclusions);
        float haze = Medium.x * s.haze;
        float cloud = Medium.y * s.cloud;
        float extinction = haze + cloud;
        float left = through;
        if (extinction > 0.0)
        {
            float2 shade = outside_light(p, far);
            float3 to_cloud = 0.0;
            float3 to_haze = 0.0;
            if (lights > 0)
                strikes(p, dir, s, lights, to_cloud, to_haze);
            float3 source = haze
                * (HazeGlow.rgb * shade.y + sun * min(shade.x, 1.0)
                    + HazeAlbedo.rgb * (ambient * shade.y + KeyColour.rgb * (wide * shade.x))
                    + whitened(HazeAlbedo.rgb) * to_haze);
            if (cloud > 0.0)
            {
                float depth = key_depth(s, coarse);
                float lit = dot(lobes, exp(-depth * float3(1.0, Scatter.y, Scatter.w)));
                float powder = lerp(1.0, 1.0 - exp(-s.cloud * PuffColourA.w), CloudGlow.w);
                float above = base_cloud(s.warped + OcclusionProbe.xyz, s.ramp) * s.mask;
                // Of both puff colours everywhere, more of the one here and
                // of the other there.
                float3 albedo = PuffColourA.rgb + PuffColourDelta.rgb * lerp(0.5, s.blend, 0.4);
                source += cloud
                    * (CloudGlow.rgb * shade.y + sun * min(shade.x, 1.0)
                        + albedo
                            * cloud_light
                            * (ambient * shade.y * exp(-above * Ambient.w)
                                + KeyColour.rgb * (lit * powder * shade.x))
                        + whitened(albedo) * to_cloud);
                shadow_view += left * (1.0 - exp(-cloud * size)) * exp(-depth);
            }
            float kept = exp(-extinction * size);
            light += source * (left * (1.0 - kept) / extinction);
            through = left * kept;
        }
        for (int l = 0; l < lights; ++l)
        {
            if (LightColour[l].w > distance * distance)
                through_light[l] = through;
        }
        for (int g = 0; g < MAX_GLOWS; ++g)
        {
            if (StarDistance[g] > distance)
                through_star[g] = through;
        }
        start = end;
        if (through < 0.003)
        {
            through = 0.0;
            break;
        }
    }
    // What ends past the march lies behind all of it.
    for (int l2 = 0; l2 < lights; ++l2)
    {
        if (LightColour[l2].w > march_end * march_end)
            through_light[l2] = through;
    }

    if (Medium.w > 1.5)
        return float4(shadow_view.xxx, through);
    if (Medium.w > 0.5)
        return float4((1.0 - through).xxx, 0.0);

    // The haze past the longest march, taken as even between there and the
    // middle of the outer shell; and behind the fading rocks, for the part
    // they let through.
    float3 tail_light = HazeGlow.rgb + sun + HazeAlbedo.rgb * (ambient + KeyColour.rgb * wide);
    float middle = 1.0 - 0.5 / Shell.x;
    float troot = qb * qb - qa * (dot(q0, q0) - middle * middle);
    float core_end = troot > 0.0 ? (-qb + sqrt(troot)) / qa : enter;
    if (Warp.w > 0.5 && through > 0.0)
    {
        float tail = min(core_end, last) - march_end;
        if (tail > 0.0)
        {
            float kept = exp(-Medium.x * tail);
            light += tail_light * (through * (1.0 - kept));
            through *= kept;
        }
    }
    if (AsteroidFade.y > 0.0 && scene_z < AsteroidFade.z && through > 0.0)
    {
        float solid = saturate((AsteroidFade.x - scene_z) * AsteroidFade.y);
        float tail = core_end - last;
        if (solid < 1.0 && tail > 0.0)
        {
            float gone = (1.0 - exp(-Medium.x * tail)) * (1.0 - solid);
            light += tail_light * (through * gone);
            through *= 1.0 - gone;
        }
    }

    // The lightning's cores.
    for (int c = 0; c < lights; ++c)
    {
        float along = dot(LightPos[c].xyz, dir);
        if (along <= 0.0 || (LightExtra.x < 0.5 && LightColour[c].w > last * last))
            continue;
        float square = max(LightColour[c].w - along * along, 0.0);
        float seen = LightExtra.x > 0.5 ? 1.0 : through_light[c];
        light += LightColour[c].rgb * (STRIKE * LightMore.z * exp(-square * LightMore.x) * seen);
    }

    // A star's glow has no depth: where it is most of the scene the medium
    // up to the star counts, not all of it.
    for (int w = 0; w < MAX_GLOWS; ++w)
    {
        if (StarWeight[w] <= 0.0 || StarDistance[w] > scene)
            continue;
        float3 off = StarGlow[w].xyz - dir * dot(StarGlow[w].xyz, dir);
        float glow = saturate(1.0 - length(off) * StarGlow[w].w);
        if (dot(StarGlow[w].xyz, dir) > 0.0)
            through = lerp(through, max(through, through_star[w]), saturate(glow * glow * StarWeight[w]));
    }

    light *= Exterior.x;
    through = lerp(1.0, through, Exterior.x);
    if (Counts.z > 0.5 || Counts.w != 1.0)
        light = tonemap(light * Counts.w);
    return float4(light, through);
}
