// Oracle instrumentation (P0.5, PT47): the particle module's draws as the client's oracle mode
// records them ("pfxdraw" records, layout.jsonl). particlefx.dll exports
// ParticleFxOracleSetDrawHook; the client finds it with GetProcAddress and sets the hook only in
// oracle mode. Without the hook nothing here runs and no render state is read.
#pragma once

// One draw of a draw context (AlDrawContextDraw), as AlDrawContextEnd left it: the context
// (0 basic, 1 rect, 2 perp, 3 oriented, 4 dust, 5 beam), the primitive type, the vertices and
// indices submitted, the sums of the vertices' diffuse bytes (alpha, red, green, blue) over the
// vertices inside the lock, their positions' least and greatest x, y and z (zero without a
// vertex), and the pipeline's SRCBLEND, DESTBLEND and ALPHABLENDENABLE at the draw.
struct FParticleFxOracleDraw
{
    unsigned Context;
    unsigned Prim;
    unsigned VertCount;
    unsigned IndexCount;
    unsigned Sums[4];
    float Min[3];
    float Max[3];
    int States[3];
    // TEMP (PT47, never merge): the drawing appearance's TextureCrc, the stage 0 and 1
    // textures (GetTextureStageTexture), stages 0 and 1's COLOROP, COLORARG1, COLORARG2,
    // ALPHAOP, ALPHAARG1 and ALPHAARG2, and TEXTUREFACTOR, at the draw.
    unsigned TexCrc;
    void* Tex[2];
    int Stage[2][6];
    int TextureFactor;
};

typedef void(__cdecl* FParticleFxOracleDrawHook)(FParticleFxOracleDraw const* Draw);
typedef void(__cdecl* FParticleFxOracleSetDrawHook)(FParticleFxOracleDrawHook Hook);

#define PARTICLEFX_ORACLE_SET_DRAW_HOOK "ParticleFxOracleSetDrawHook"
