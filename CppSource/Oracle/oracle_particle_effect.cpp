// Oracle suite of work package P5.6 (Oracle.exe neuron-client): the client's particle effects
// (particle_effect.cpp's FParticleEffect, compiled in) on the reference's particle system, which
// oracle_particles.cpp builds (OracleParticleCaseBegin), over
// crates/neuron-client/tests/fixtures/oracle/particle_effect.list. The Rust side is
// crates/neuron-client/tests/support/particle_effect.rs, over render::effects::particle.
//
// One case per line, operations separated by " ; ":
//   ale NODES EFFECTS | pool NAME N | seed STATE COUNTER   as particle_sim's
//   type T OFF UPD NEAR FAR PRIO GPRIO RADIUS RUNTIME     row T of the type table (OFF and UPD
//                                                         decimal, the rest f32 hex)
//   cam VIEW ZNEAR PX PY        the camera stand-in's View and ViewPos, ZNear, PlaneX, PlaneY
//   look I NICK CRC             a visual effect: the nickname's hex and effect_crc (hex). Its
//                               count starts at 1, so the reference's VisEffectArchAddRef only
//                               counts up and no .ale is loaded through it
//   pe I XFORM                  a particle effect as ParticleEffectCreate makes one (type 0), at
//                               the local transform; the case holds its first reference
//   start I T V G               Start with an archetype of type T, vis_effect look V and
//                               vis_generic look G ("-" for none)
//   visible I | tick I DT       UpdateVisibility, TickDraw, called directly
//   walk T DT                   EffectTypeBucketWalk over bucket T (oracle_beam.cpp's harness
//                               copy); the cases keep their effects off screen there, so the
//                               walk never reaches BuildGeometry's draw
//   kill I | release I          slot +4 after the link; Release
//   intensity I V | lod I V     SetIntensity, SetLod (f32 hex)
// Each operation writes {"case","op","r","d"}: its answer ("-" for none) and the FDUMPs it made;
// then every effect the case holds or a bucket links, in slot order,
// {"case","pe","v"}: +0x08, +0x7c, the run time, the LOD blend, the priority, the radius ("-"
// until Start sets it: the constructor leaves it as the heap held it), the
// type, the count, linked, and the particle-system effect's record and root counts ("-,-"
// without one). The perf level is 1, PARTICLEFX_LOD off, GetGameOption(0x26) 1, and the server
// not paused (the process's stand-ins). The draws (BuildGeometry) are not run: the render trace
// of SpaceEffectsDrawFrame judges them.

#include <windows.h>

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include <algorithm>
#include <map>
#include <sstream>
#include <string>
#include <vector>

#include "oracle_support.h"

#include "../OutpostFrontier/Client/particle_effect.cpp"

// particlefx_float_forward.cpp's forward, copied: the file also defines FObjectShip's engine
// setter, whose header this suite does not need. The float is passed as the reference passes it.
#pragma float_control(precise, off, push)
__declspec(noinline) void ForwardParticleFxEffectFloat(
    IFxEffect* Effect, GENRESULT (NEURONCOMPONENTS_API IFxEffect::*Method)(float), const float& Value)
{
    (Effect->*Method)(Value);
}
#pragma float_control(pop)

// The client functions particle_effect.cpp names that no case reaches: the lights of the one-shot
// effects (engine_light.cpp), the explosion and projectile lists (cli_projectile_fx.cpp,
// client_explosion.cpp), the in-flight cameras (space_camera.cpp), the field controller
// (space_scene_obj_draw.cpp) and the fade (fade_to_black.cpp).
void* GameLightHeapAlloc(size_t)
{
    return nullptr;
}
FGameLight* GameLightConstruct(FGameLight* Light)
{
    return Light;
}
int GameLightRelease(FGameLight*)
{
    return 0;
}
Light::AnimationArch* GameLightFindAnimByName(char const*)
{
    return nullptr;
}
bool GameLightEnable(FEngineLight*)
{
    return false;
}
bool GameLightAttachAnim(FGameLight*, Light::AnimationArch*, float, float, float)
{
    return false;
}
void GameLightAddRef(FGameLight*)
{
}
void EngineLightSetType(FEngineLight*, int, bool)
{
}
void EngineLightSetRadius(FEngineLight*, float)
{
}
void EngineLightSetColorBytesAlt(FEngineLight*, unsigned char const[3])
{
}
void EngineLightSetTransform(FEngineLight*, float const*, float const*)
{
}
void GameLightSetFreeMotionOffset(FGameLight*, float const*)
{
}
void CliExplosionAttachLocalXform(void*, int, FTransform const*)
{
}
void CliEffectListInsert(void*, void const*)
{
}
FSpaceCamera* GetFirstPersonSpaceCamera()
{
    return nullptr;
}
FSpaceCamera* GetThirdPersonSpaceCamera()
{
    return nullptr;
}
FSpaceCamera* GetTurretSpaceCamera()
{
    return nullptr;
}
void* GetSpaceFieldController()
{
    return nullptr;
}
int GetSpaceFieldEnclosure()
{
    return 0;
}
float GetSpaceFieldRadiusSq()
{
    return 0.0f;
}
void FadeOutColoured(const float*, float)
{
}
void FadeInColoured(const float*, float, bool)
{
}
bool IsFadeOpaque()
{
    return false;
}

// oracle_particles.cpp's set-up of a case's particle system, and oracle_beam.cpp's walk.
bool OracleParticleCaseBegin(oracle::Suite& Out, const std::string& Head, IParticleFx** OutFx,
                             IFxEffectLibrary** OutLibrary);
std::string OracleParticleAle(IParticleFx* Fx, IFxEffectLibrary* Library, const std::string& NodesHex,
                              const std::string& EffectsHex);
void OracleParticlePool(const std::string& Name, unsigned long Count);
void OracleParticleSeed(unsigned long State, unsigned long Counter);
void OracleFxEffectCounts(IFxEffect* Effect, unsigned long* Nodes, long* Roots);
void OracleParticleCaseEnd();
void OracleEffectBucketWalk(FSpaceCamera* Cam, float Dt, int TypeIndex);

using namespace oracle;

namespace
{
    std::vector<std::string> Split(const std::string& Text, const std::string& Separator)
    {
        std::vector<std::string> Parts;
        size_t Start = 0;
        for (;;)
        {
            const size_t At = Text.find(Separator, Start);
            Parts.push_back(Text.substr(Start, At == std::string::npos ? std::string::npos : At - Start));
            if (At == std::string::npos)
                return Parts;
            Start = At + Separator.size();
        }
    }

    float Hex(const std::string& Text)
    {
        const unsigned Bits = static_cast<unsigned>(strtoul(Text.c_str(), nullptr, 16));
        float Value;
        memcpy(&Value, &Bits, sizeof(Value));
        return Value;
    }

    void HexFloats(const std::string& Text, float* Out, size_t Count)
    {
        const std::vector<std::string> Parts = Split(Text, ",");
        for (size_t Index = 0; Index < Count && Index < Parts.size(); ++Index)
            Out[Index] = Hex(Parts[Index]);
    }

    std::string F(float Value)
    {
        return Format("%08x", FloatBits(Value));
    }

    struct FSlotState
    {
        FParticleEffect* Effect = nullptr;
        bool bHeld = false;
        FEffectArch Arch;
    };

    bool Linked(FParticleEffect const* Effect)
    {
        return Effect->LinkSelf != nullptr;
    }

    // Whether a bucket links the effect (the walk may have deleted an effect no one holds).
    bool InBucket(FParticleEffect const* Effect)
    {
        for (int Type = 0; Type < kEffectTypeBucketCount; ++Type)
            for (void* Node = G_EffectTypeBuckets[Type].Head; Node != nullptr;
                 Node = *reinterpret_cast<void**>(static_cast<unsigned char*>(Node) + 4))
                if (*reinterpret_cast<void**>(static_cast<unsigned char*>(Node) + 8) == Effect)
                    return true;
        return false;
    }
}

void RunParticleEffectSuite()
{
    Suite Out("particle_effect.jsonl");
    FSpaceCamera Cam;
    const std::vector<FEffectTypeInfo> SavedTypes(G_EffectTypeTable, G_EffectTypeTable + kEffectTypeCount);
    int Case = 0;
    for (const std::string& Line : InputLines("particle_effect.list"))
    {
        const std::string Head = Format("{\"case\":\"%d\",", Case);
        IParticleFx* Fx = nullptr;
        IFxEffectLibrary* Library = nullptr;
        if (!OracleParticleCaseBegin(Out, Head, &Fx, &Library))
        {
            GFailed = true;
            return;
        }
        NeuronRuntime::ParticleFx = Fx;
        NeuronRuntime::FxEffectLibrary = Library;
        NeuronRuntime::NeuronComponents = NEURONCOMPONENTS_Acquire();
        std::vector<FVisEffectArch*> Looks(8, nullptr);
        std::vector<std::string> LookNames(8);
        FSlotState Slots[8];
        for (const std::string& Op : Split(Line, " ; "))
        {
            const std::vector<std::string> P = Split(Op, " ");
            const std::string& Name = P[0];
            const int I = P.size() > 1 ? atoi(P[1].c_str()) : 0;
            FParticleEffect* const Effect = (I >= 0 && I < 8) ? Slots[I].Effect : nullptr;
            const int DumpsBefore = GDumps;
            std::string R = "-";
            if (Name == "ale")
                R = OracleParticleAle(Fx, Library, P[1], P[2]);
            else if (Name == "pool")
                OracleParticlePool(P[1], strtoul(P[2].c_str(), nullptr, 10));
            else if (Name == "seed")
                OracleParticleSeed(strtoul(P[1].c_str(), nullptr, 10), strtoul(P[2].c_str(), nullptr, 10));
            else if (Name == "type")
            {
                FEffectTypeInfo& T = G_EffectTypeTable[I];
                T.VisibilityOffscreen = static_cast<unsigned char>(atoi(P[2].c_str()));
                T.UpdateOffscreen = static_cast<unsigned char>(atoi(P[3].c_str()));
                T.PbubbleNear = Hex(P[4]);
                T.PbubbleFar = Hex(P[5]);
                T.Priority = Hex(P[6]);
                T.GenericPriority = Hex(P[7]);
                T.Radius = Hex(P[8]);
                T.RunTime = Hex(P[9]);
            }
            else if (Name == "cam")
            {
                float View[12];
                HexFloats(P[1], View, 12);
                memcpy(Cam.View, View, sizeof(View));
                Cam.ZNear = Hex(P[2]);
                HexFloats(P[3], Cam.PlaneX, 3);
                HexFloats(P[4], Cam.PlaneY, 3);
            }
            else if (Name == "look")
            {
                FVisEffectArch* const Look = new FVisEffectArch();
                const Bytes Nick = Unhex(P[2]);
                LookNames[I] = std::string(reinterpret_cast<const char*>(Nick.data()));
                Look->Nickname = LookNames[I].c_str();
                Look->ParticleFxPath[0] = '\0';
                Look->EffectCrc = strtoul(P[3].c_str(), nullptr, 16);
                Look->RefCount = 1;
                Looks[I] = Look;
            }
            else if (Name == "pe")
            {
                FParticleEffect* const Made = ParticleEffectCreate();
                HexFloats(P[2], reinterpret_cast<float*>(&Made->LocalXform), 12);
                Slots[I].Effect = Made;
                Slots[I].bHeld = true;
            }
            else if (Name == "start")
            {
                FEffectArch& Arch = Slots[I].Arch;
                EffectArchConstruct(&Arch);
                Arch.EffectType = atoi(P[2].c_str());
                Arch.VisEffect = P[3] == "-" ? nullptr : Looks[atoi(P[3].c_str())];
                Arch.VisGeneric = P[4] == "-" ? nullptr : Looks[atoi(P[4].c_str())];
                R = Format("%d", Effect->Start(&Arch));
            }
            else if (Name == "visible")
                R = Format("%d", Effect->UpdateVisibility(0.0f, &Cam));
            else if (Name == "tick")
                R = Format("%d", Effect->TickDraw(Hex(P[2]), &Cam));
            else if (Name == "walk")
                OracleEffectBucketWalk(&Cam, Hex(P[2]), I);
            else if (Name == "kill")
            {
                EffectTypeListLink(Effect);
                Effect->Kill();
            }
            else if (Name == "release")
            {
                R = Format("%d", Effect->Release());
                Slots[I].bHeld = false;
            }
            else if (Name == "intensity")
                Effect->SetIntensity(Hex(P[2]));
            else if (Name == "lod")
                Effect->SetLod(Hex(P[2]));
            else
            {
                fprintf(stderr, "particle_effect.list: unknown operation %s\n", Name.c_str());
                GFailed = true;
            }
            Out.Line(Head + "\"op\":\"" + Name + "\",\"r\":\"" + R + Format("\",\"d\":\"%d\"}", GDumps - DumpsBefore));
            for (int Index = 0; Index < 8; ++Index)
            {
                FSlotState& S = Slots[Index];
                if (S.Effect == nullptr)
                    continue;
                if (!S.bHeld && !InBucket(S.Effect))
                {
                    // Deleted with its last reference.
                    S.Effect = nullptr;
                    continue;
                }
                FParticleEffect const* const E = S.Effect;
                std::string Counts = "-,-";
                if (E->FxEffect != nullptr)
                {
                    unsigned long Nodes = 0;
                    long Roots = 0;
                    OracleFxEffectCounts(E->FxEffect, &Nodes, &Roots);
                    Counts = Format("%lu,%ld", Nodes, Roots);
                }
                Out.Line(Head + Format("\"pe\":\"%d\",\"v\":\"%d,%d,", Index, E->Flags08, E->Flags7C) + F(E->RunTime78) +
                         "," + F(E->Float80) + "," + F(E->Priority0C) + "," +
                         ((E->Flags7C & 0x10u) != 0 ? F(E->Radius74) : std::string("-")) +
                         Format(",%u,%u,%d,", E->EffectTypeId, E->RefCount, Linked(E) ? 1 : 0) + Counts + "\"}");
            }
        }
        EffectTypeListKillAll();
        NeuronRuntime::ParticleFx = nullptr;
        NeuronRuntime::FxEffectLibrary = nullptr;
        OracleParticleCaseEnd();
        std::copy(SavedTypes.begin(), SavedTypes.end(), G_EffectTypeTable);
        ++Case;
    }
}
