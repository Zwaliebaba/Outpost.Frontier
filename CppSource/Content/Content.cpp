// Author: Giperion.

#include "ContentInternal.h"
#include "ContentStaticIds.h" // TU26 static IDs 06eeea30..06eeec10
#include "ContentDefaultId.h" // TU26 06eeec30

#include <cstdio>
#include <cstring>
#include <map>
#include <string.h>
#include <vector>

HMODULE G_ContentModule = nullptr;

// .
unsigned int GContentNextUniqueId = 1;

namespace
{
    // starts at 01h and stores the inverse of GCS clamp.
    unsigned char G_bContentGcsClampDisabled = 1;
}

void __cdecl ContentSetGcsClampEnabled(unsigned char EnabledByte)
{
    // TEST AL,AL / SETZ AL / MOV the field,AL.
    G_bContentGcsClampDisabled = EnabledByte == 0 ? 1 : 0;
}

bool __cdecl ContentIsGcsClampEnabled()
{
    // TEST CL,CL / SETZ AL.
    return G_bContentGcsClampDisabled == 0;
}

// Oracle instrumentation (P2.3 sim): the `comms off` option of an Oracle.exe sim scenario
// (design/reference-build.md section 10, owner 2026-11-19). A new export, not part of the
// reference DLL's interface; only the harness calls it, so a game run never reaches it. It sets
// the GCS clamp as a mission's Act_GcsClamp does, so IsGcsCommAllowed refuses every comm before
// its rand() roll.
extern "C" __declspec(dllexport) void __cdecl OracleSimSetGcsClamp(bool bClamp)
{
    ContentSetGcsClampEnabled(bClamp ? 1 : 0);
}

void __cdecl SpacePopSetGcsClampEnabled(unsigned char EnabledByte)
{
    // is a tail jump to the routine.
    ContentSetGcsClampEnabled(EnabledByte);
}

I3DMathEngine* __cdecl ContentAcquire3DMathEngine()
{
    // 0xC descriptor, NEURONCOMPONENTS CreateInstance slot +0x0C.
    FMathDesc Desc = { sizeof(FMathDesc), "3DMathEngine", nullptr };
    void* Instance = nullptr;
    ICOManager* Manager = NEURONCOMPONENTS_Acquire();
    Manager->CreateInstance(reinterpret_cast<AGGDESC*>(&Desc), &Instance);
    return static_cast<I3DMathEngine*>(Instance);
}

IDLL::IDLL()
{
}

IDLL::IDLL(IDLL const& /*Other*/)
{
}

IDLL& IDLL::operator=(IDLL const& /*Other*/)
{
    return *this;
}

IDLL::~IDLL()
{
}

namespace
{
    typedef IDLL* (*PCreateFactory)(char const* Name, unsigned int ControllerId,
                                    void const* Parms);

    struct FFactoryEntry
    {
        char const* Name;
        PCreateFactory Create;
    };

    // stricmp chain in this order; each name has its own operator new
    // size (GameSupport 8, SpaceSupport 4, BaseSupport 8, DestroyMission 0x29c,
    // SpacePop 8, BasePop 0x1c, StoryLauncher 8, Story 0x3c, Mission_01a 0x440,
    // Mission_01b 0x330, Mission_02..13 and GenericMission 0x32c) and its own ctor.
    // A failed new or an unknown name returns 0; a match returns right after its ctor
    // (e.g. 06eeec8c-06eeec91), so first-match-wins is the baseline order.
    FFactoryEntry const G_Factories[] = {
        { "GameSupport", &CreateGameSupport },
        { "SpaceSupport", &CreateSpaceSupport },
        { "BaseSupport", &CreateBaseSupport },
        { "DestroyMission", &CreateDestroyMission },
        { "SpacePop", &CreateSpacePop },
        { "BasePop", &CreateBasePop },
        { "StoryLauncher", &CreateStoryLauncher },
        { "Story", &CreateStory },
        { "Mission_01a", &CreateMission01a },
        { "Mission_01b", &CreateMission01b },
        { "Mission_02", &CreateMission02 },
        { "Mission_03", &CreateMission03 },
        { "Mission_04", &CreateMission04 },
        { "Mission_05", &CreateMission05 },
        { "Mission_06", &CreateMission06 },
        { "Mission_07", &CreateMission07 },
        { "Mission_08", &CreateMission08 },
        { "Mission_09", &CreateMission09 },
        { "Mission_10", &CreateMission10 },
        { "Mission_11", &CreateMission11 },
        { "Mission_12", &CreateMission12 },
        { "Mission_13", &CreateMission13 },
        { "GenericMission", &CreateGenericMission },
    };

    int const G_FactoryCount = sizeof(G_Factories) / sizeof(G_Factories[0]);
    static_assert(G_FactoryCount == 23, "baseline CreateInstance has 23 names");
}

// Oracle instrumentation (PT10, destroy): the live story missions, by controller id, for the
// export OracleDestroyMissionLabel (oracle_destroy_label.cpp, design/decisions.md O73).
// CreateInstance records each instance a "Mission_" name made and DestroyInstance drops it, in
// every game; nothing reads the registry unless the +oracle client's `destroy` command calls the
// export.
namespace
{
    std::map<unsigned int, IDLL*> GOracleMissionInstances;
}

// Oracle instrumentation (PT10, destroy): the registry's controller ids, in id order.
void __cdecl OracleMissionControllerIds(std::vector<unsigned int>* Out)
{
    Out->clear();
    for (std::map<unsigned int, IDLL*>::const_iterator It = GOracleMissionInstances.begin();
         It != GOracleMissionInstances.end(); ++It)
        Out->push_back(It->first);
}

// Oracle instrumentation (PT10, destroy): the story mission of the controller id, or null.
IDLL* __cdecl OracleFindMissionInstance(unsigned int ControllerId)
{
    std::map<unsigned int, IDLL*>::const_iterator const It = GOracleMissionInstances.find(ControllerId);
    return It == GOracleMissionInstances.end() ? nullptr : It->second;
}

IDLL* __cdecl CreateInstance(unsigned int ControllerId, char const* Name, void const* Parms)
{
    for (int Index = 0; Index < G_FactoryCount; ++Index)
    {
        if (_stricmp(Name, G_Factories[Index].Name) == 0)
        {
            IDLL* const Instance = G_Factories[Index].Create(G_Factories[Index].Name, ControllerId, Parms);
            // Oracle instrumentation (PT10, destroy): the story missions (FMissionScript over
            // FMissionObject) recorded for OracleDestroyMissionLabel.
            if (Instance != nullptr && strncmp(G_Factories[Index].Name, "Mission_", 8) == 0)
                GOracleMissionInstances[ControllerId] = Instance;
            return Instance;
        }
    }

    return nullptr;
}

void __cdecl DestroyInstance(IDLL* Instance)
{
    // Oracle instrumentation (PT10, destroy): the instance leaves the mission registry.
    for (std::map<unsigned int, IDLL*>::iterator It = GOracleMissionInstances.begin();
         It != GOracleMissionInstances.end(); ++It)
    {
        if (It->second == Instance)
        {
            GOracleMissionInstances.erase(It);
            break;
        }
    }
    if (Instance != nullptr)
        delete Instance;
}

BOOL WINAPI DllMain(HINSTANCE Instance, DWORD Reason, LPVOID /*Reserved*/)
{
    if (Reason == DLL_PROCESS_ATTACH)
    {
        DisableThreadLibraryCalls(Instance);
        G_ContentModule = Instance;
        return TRUE;
    }

    if (Reason == DLL_PROCESS_DETACH)
    {
        G_ContentModule = nullptr;
        return TRUE;
    }

    return TRUE;
}
