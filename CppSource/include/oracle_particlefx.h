// Oracle instrumentation (P0.5, PT47): the particle module's draws as the client's oracle mode
// records them ("pfxdraw" records, layout.jsonl). particlefx.dll exports
// ParticleFxOracleSetDrawHook; the client finds it with GetProcAddress and sets the hook only in
// oracle mode. Without the hook nothing here runs and no render state is read.
#pragma once

// One node whose fill went into a draw (PT47): the appearance node's instance name (null without
// one) and age, and the same of its effect's root (the topmost node up its attach parents).
struct FParticleFxOracleNode
{
    char const* Name;
    float Age;
    char const* RootName;
    float RootAge;
};

// The most nodes a draw names; NodeCount counts them all.
#define PARTICLEFX_ORACLE_MAX_NODES 8

// One draw of a draw context (AlDrawContextDraw), as AlDrawContextEnd left it: the context
// (0 basic, 1 rect, 2 perp, 3 oriented, 4 dust, 5 beam), the primitive type, the vertices and
// indices submitted, the sums of the vertices' diffuse bytes (alpha, red, green, blue) over the
// vertices inside the lock, their positions' least and greatest x, y and z (zero without a
// vertex), and the pipeline's SRCBLEND, DESTBLEND and ALPHABLENDENABLE at the draw. The positions
// are camera-space for the basic context (its modelview is the identity), node-local for rect
// and perp (view times the node) and world-space for the beam. Then the nodes whose fills went
// into it: the node DrawNodes drew when it began the context, or each member of a batch flush.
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
    unsigned NodeCount;
    FParticleFxOracleNode Nodes[PARTICLEFX_ORACLE_MAX_NODES];
    // The module's random generator at End (G_ParticleFxRandState, G_ParticleFxRandCounter):
    // every emitter draws from it, so a draw whose particles differ shows whether the stream
    // had already split.
    unsigned RandState;
    unsigned RandCounter;
};

typedef void(__cdecl* FParticleFxOracleDrawHook)(FParticleFxOracleDraw const* Draw);
typedef void(__cdecl* FParticleFxOracleSetDrawHook)(FParticleFxOracleDrawHook Hook);

#define PARTICLEFX_ORACLE_SET_DRAW_HOOK "ParticleFxOracleSetDrawHook"
