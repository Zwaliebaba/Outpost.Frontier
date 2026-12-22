// Author: Giperion.

#include "neuroncomponents.h"

#include "particlefx_types.h"
#include "particlefx_common.h"
#include "particlefx_update.h"
#include "particlefx_fxruntime.h"
#include "particlefx_effectarchetype.h"
#include "particlefx_effectobject.h"
#include "particlefx_effectlibrary.h"
#include "particlefx_genericfx.h"
#include "particlefx_ramp.h"
#include "particlefx_factory.h"

// Oracle instrumentation (P0.5, PT47): the client's oracle mode sets the draw hook
// (oracle_particlefx.h); a null hook turns it off.
extern "C" __declspec(dllexport) void __cdecl ParticleFxOracleSetDrawHook(FParticleFxOracleDrawHook Hook)
{
    ParticleFxImpl::G_OracleDrawHook = Hook;
}

// TEMP (particle draw drift).
extern "C" __declspec(dllexport) void __cdecl ParticleFxOracleSetEmitHook(FParticleFxOracleEmitHook Hook)
{
    ParticleFxImpl::G_OracleEmitHook = Hook;
}
extern "C" __declspec(dllexport) void __cdecl ParticleFxOracleGetRand(unsigned* Counter, unsigned* State)
{
    *Counter = static_cast<unsigned>(ParticleFxImpl::G_ParticleFxRandCounter);
    *State = static_cast<unsigned>(ParticleFxImpl::G_ParticleFxRandState);
}

// CPU selection precedes ordered factory/INI/pool startup.

BOOL WINAPI DllMain(HINSTANCE Instance, DWORD Reason, LPVOID /*Reserved*/)
{
    if (Reason == DLL_PROCESS_ATTACH)
    {
        DisableThreadLibraryCalls(Instance);
        ParticleFxImpl::SelectParticleFxMathImplementation();
        ParticleFxImpl::InitializeParticleFxModule();
    }
    else if (Reason == DLL_PROCESS_DETACH)
    {
        ParticleFxImpl::FreeAllAppearancePools();
    }
    return TRUE;
}
