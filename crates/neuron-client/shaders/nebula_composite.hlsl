// The volumetric nebula over the scene (work package P6.4): the ray
// march's low-resolution target brought to the scene's size and drawn with
// ONE, SRCALPHA. Shader model 6.1, HLSL 2021.

cbuffer PixelRegisters : register(b0)
{
    float4 ProjZ;     // c0 as the ray march's
    float4 LowSize;   // c1 the target's width and height, 1 / width, 1 / height
    float4 Texel;     // c2 half a scene texel x, y; depth threshold; no scene depth
    float4 Tone;      // c3 exposure, mode (0 none, 1 Reinhard, 2 filmic), Reinhard white
    float4 ViewRect;  // c4 the camera's viewport in uv: left, top, width, height
};

Texture2D<float4> SceneDepth : register(t0);
Texture2D<float4> Volume : register(t1);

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

// The view depth of the scene texel a place falls in. An empty one is far
// behind everything.
float view_depth(float2 uv)
{
    float2 size = 0.5 / Texel.xy;
    int2 texel = clamp(int2(uv * size), int2(0, 0), int2(size) - 1);
    float depth = SceneDepth.Load(int3(texel, 0)).r;
    if (depth >= 1.0)
        return 1.0e9;
    return (ProjZ.y - depth * ProjZ.w) / (depth * ProjZ.z - ProjZ.x);
}

// The brightest channel is mapped and the others keep their share of it
// (as in nebula_volume.hlsl).
float3 tonemap(float3 colour)
{
    colour *= Tone.x;
    float p = max(max(colour.r, colour.g), max(colour.b, 1.0e-6));
    if (Tone.y > 1.5)
        return colour * (saturate(p * (2.51 * p + 0.03) / (p * (2.43 * p + 0.59) + 0.14)) / p);
    if (Tone.y > 0.5)
        return colour * (saturate(p * (1.0 + p / (Tone.z * Tone.z)) / (1.0 + p)) / p);
    return colour;
}

float dither(float2 pixel)
{
    return frac(52.9829189 * frac(dot(pixel, float2(0.06711056, 0.00583715))));
}

float4 ps_composite(VsOut i) : SV_Target
{
    float2 view_uv = (i.uv - ViewRect.xy) / ViewRect.zw;
    if (any(view_uv < 0.0) || any(view_uv > 1.0))
        return float4(0.0, 0.0, 0.0, 1.0);

    // Four by four target pixels about this one, each weighted by its place
    // and by how near its depth is to this pixel's: the march's dither
    // averages out and no edge of the scene bleeds.
    float2 place = i.uv * LowSize.xy - 0.5;
    float2 corner = floor(place);
    float2 part = place - corner;
    bool flat_scene = Texel.w > 0.5;
    float here = flat_scene ? 1.0 : view_depth(i.uv);
    float4 sum = 0.0;
    float weights = 0.0;
    float4 nearest = float4(0.0, 0.0, 0.0, 1.0);
    float nearest_gap = 1.0e30;
    for (int y = -1; y <= 2; ++y)
    {
        for (int x = -1; x <= 2; ++x)
        {
            float2 at = clamp(corner + float2(x, y), 0.0, LowSize.xy - 1.0);
            float2 at_uv = (at + 0.5) * LowSize.zw;
            float2 at_view = (at_uv - ViewRect.xy) / ViewRect.zw;
            if (any(at_view < 0.0) || any(at_view > 1.0))
                continue;
            float4 value = Volume.Load(int3(int2(at), 0));
            float gap = 0.0;
            if (!flat_scene)
                gap = abs(view_depth(at_uv) - here) / max(here, 1.0);
            if (gap < nearest_gap)
            {
                nearest_gap = gap;
                nearest = value;
            }
            float2 away = abs(float2(x, y) - part);
            float2 share = saturate(1.0 - away * 0.5);
            float weight = share.x * share.y;
            if (gap > Texel.z)
                weight = 0.0;
            sum += value * weight;
            weights += weight;
        }
    }
    float4 volume = weights > 1.0e-3 ? sum / weights : nearest;

    // Half a step of noise hides the banding of an 8-bit back buffer.
    float3 colour = tonemap(volume.rgb);
    if (any(colour > 0.0))
        colour += (dither(i.position.xy) - 0.5) / 255.0;
    return float4(max(colour, 0.0), saturate(volume.a));
}
