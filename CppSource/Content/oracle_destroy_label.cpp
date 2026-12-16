// Oracle instrumentation (PT10, destroy; design/migration-plan.md, Phase 0, decision record
// design/decisions.md O73): the +oracle client's `destroy <label>` command
// (OutpostFrontier/Client/oracle_mode.cpp). A new export, not part of the reference DLL's
// interface: only the oracle client calls it, found by name, so a game run never reaches it.
//
// An oracle run cannot fight Mission 1A's pirate ambush, so its script destroys the pirates
// instead. OracleDestroyMissionLabel(Label) takes, for each story mission CreateInstance recorded
// (Content.cpp's registry, in controller-id order), a copy of the SpaceObj ids its
// FormationMembers holds under CreateID(Label) (the key CndDestroyed::Parse uses), and destroys
// each as Act_Destroy's EXPLODE destroys its object: pub::SpaceObj::Destroy(id, DESTROY_TYPE1),
// the server's normal destroy with killer 0. The members are copied first because the
// ObjectDestroyed handlers erase them from FormationMembers while Destroy runs; a mission a destroy
// ends is skipped. It returns the number of Destroy calls that returned 0, or -1 when no story
// mission is live.
//
// The game's crates/game-logic/src/content/mission/oracle.rs is the port.

#include "ContentInternal.h"
#include "MissionObject.h"
#include "common_id.h"
#include "server_cobject.h"

#include <map>
#include <vector>

// Content.cpp's registry of the live story missions (oracle instrumentation, PT10, destroy).
void __cdecl OracleMissionControllerIds(std::vector<unsigned int>* Out);
IDLL* __cdecl OracleFindMissionInstance(unsigned int ControllerId);

extern "C" __declspec(dllexport) int __cdecl OracleDestroyMissionLabel(char const* Label)
{
    std::vector<unsigned int> Controllers;
    OracleMissionControllerIds(&Controllers);
    if (Controllers.empty())
        return -1;
    if (Label == nullptr)
        return 0;
    unsigned int const Key = CreateID(Label);
    int Count = 0;
    for (size_t Index = 0; Index < Controllers.size(); ++Index)
    {
        // Looked up again: a destroy may have ended the mission.
        IDLL* const Instance = OracleFindMissionInstance(Controllers[Index]);
        if (Instance == nullptr)
            continue;
        FMissionObject* const Mission = static_cast<FMissionObject*>(Instance);
        std::vector<unsigned int> Members;
        typedef std::multimap<unsigned int, unsigned int>::const_iterator FMemberIt;
        std::pair<FMemberIt, FMemberIt> const Range = Mission->FormationMembers.equal_range(Key);
        for (FMemberIt It = Range.first; It != Range.second; ++It)
            Members.push_back(It->second);
        for (size_t Member = 0; Member < Members.size(); ++Member)
        {
            if (pub::SpaceObj::Destroy(Members[Member], DESTROY_TYPE1) == 0)
                ++Count;
        }
    }
    return Count;
}
