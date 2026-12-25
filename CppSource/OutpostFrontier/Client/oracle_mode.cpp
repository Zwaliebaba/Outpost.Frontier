// Oracle instrumentation (work package P0.5, design/reference-build.md section 8).

// The client's `+oracle` mode: fixed display and time step, scripted session, dumps.
//
// Command line
//
//     OutpostFrontier.exe +oracle <script file> <output folder>
//
// `+oracle` is matched as a whole token, in any case; the two paths follow it as separate
// tokens (double quotes allowed, as for every token). Relative paths are taken from the
// executable's folder, which WinMain makes the current directory. The output folder is
// created when missing (its parent must exist); existing files in it are overwritten.
//
// Script format
//
// One command per line. Blank lines and lines starting with '#' are skipped. A command is a
// word, then its arguments separated by blanks; the last argument of `dump`, `tree`, `shot`,
// `click` and `log` is the rest of the line. The script runs at the start of each frame
// (TickClientFrame), one line after another, until a line makes it wait; every executed
// line is written to session.jsonl with its result.
//
//   wait <frames>                      continue <frames> frames later (0: no wait)
//   waitscreen <kind> <id> <frames>    continue once the latest screen change of <kind>
//                                      (client, menu or room) has <id>, at once if it already
//                                      has; give up after <frames> frames (result "timeout")
//   waitframe <frame>                  (D1724) continue at the tick of that frame, at once when it
//                                      is past: a dump after a wait of unknown length keeps its
//                                      frame
//   waitflash <frames>                 (D1724) continue once a frame was drawn with a nebula's
//                                      lightning light lit (NebulaAmbientTick) and one of its
//                                      colour's bytes at least 64, so that the next line's dump
//                                      shows it; give up after <frames> frames. session.jsonl
//                                      gets a "waitflash" record with the brightest byte
//   dump [label]                       interface tree and screenshot now
//   tree [label]                       interface tree only
//   shot [label]                       screenshot only
//   command <USER_NICKNAME> [down|up]  dispatch the key-map command as a matching key press
//                                      would: the event record is filled from the command's
//                                      first active binding (else its first binding), then
//                                      HudDispatchCommand(id, 1) for key down when the
//                                      command's state mask has keydown, and again for key up
//                                      when it has keyup. The raw-key dispatch that comes
//                                      first for a real key and the held-key list are skipped.
//                                      (PT81) "down" or "up" dispatches only that half, so a
//                                      held key can span frames
//   cursor <x> <y>                     (PT81) SetClientSoftwareCursor(x, y): the software cursor
//                                      at that surface pixel; it stays there while the mouse
//                                      does not move (mouse flight reads it)
//   key <virtual key> [down|up]        post WM_KEYDOWN and WM_KEYUP for the key (decimal or
//                                      0x hex) to the game window; the message pump routes
//                                      them like a real key. Shift, Ctrl and Alt are read from
//                                      the real keyboard, as for a real key. (P6.3) "down" or
//                                      "up" posts only that half, so a held key can span
//                                      frames (walk mode's keys)
//   click <target>                     send a left-button press {-1, 2} and release {-1, 1}
//                                      straight to the target's MouseEvent (Win3D slot 19).
//                                      <target> is a widget name (first in dump order), `#<n>`
//                                      (node n of a tree dump taken now), or `text:<caption>`
//                                      (first TextWin / TextControl whose text equals the
//                                      caption, ASCII case ignored, visible nodes first). The
//                                      pick, hover and capture walk are bypassed, so this works
//                                      for message buttons (TextMsgButton, UITextMsgButton) but
//                                      not for NeuroNet buttons, which test the cursor on release
//   row <target> <index>               a list box's row clicked: <target> as for click must be
//                                      a ListBox; its hovered row becomes <index> (decimal or
//                                      0x hex) and it gets the press {-1, 2} click sends, so
//                                      ListBox::MouseEvent selects the row and tells its parent
//                                      (slot 23, 0xf001) as a real click on the row does
//   state <client state id>            G_PendingClientStateId = id: the frame enters that
//                                      client state (client_state.h; 6 is the main menu)
//   fire [distance]                    the player's ship fires as the HUD camera's first frame
//                                      of a held fire key does: CliShipFireWeapons with no
//                                      hardpoint list at the point <distance> (default 1000)
//                                      ahead of the ship. effects.jsonl gets a "fire" record of
//                                      the ship and a "gun" record per gun first
//   rock [distance]                    (PT94) the first active drifting asteroid (in the order
//                                      of the fields, their managers and the managers' slots)
//                                      put at rest <distance> (default 80) ahead of the
//                                      player's ship, for `fire` to hit: PhySys::BeamR, no
//                                      rand(). effects.jsonl gets a "rock" record of the
//                                      manager's zone, the slot (-1 without an active one) and
//                                      the place
//   destroy <label>                    (PT10) every live object a story mission keeps under the
//                                      mission label <label> (the rest of the line) destroyed
//                                      through the server's normal destroy path, as Act_Destroy's
//                                      EXPLODE destroys one: Content.dll's OracleDestroyMissionLabel,
//                                      run after the frame's lines. session.jsonl gets a "destroy"
//                                      record with the number destroyed (-1 without a story
//                                      mission, -2 without Content.dll or its export)
//   shipview <id> [frames]             (PT10) one "shipview" record in ai.jsonl for the ship
//                                      <id> (decimal or 0x hex; (PT81) "player" for
//                                      GetPlayerShipId() as the line runs) as each of the next <frames>
//                                      frames (default 1) begins: its position, orientation,
//                                      velocities and the last steering and thrust it was given
//   debrisview [frames]                (PT48) one "debrisview" record in ai.jsonl per object of
//                                      the client's ObjDB kind 10 (debris, the plain objects),
//                                      in link order, as each of the next <frames> frames
//                                      (default 1) begins: its engine instance's position, the
//                                      object's position, orientation and velocity, and its
//                                      body's damping
//   srand <seed>                       (D1425) srand(seed) now, before anything of the frame draws:
//                                      what the frame draws first (a jump's gate tunnel) is then
//                                      the same in both clients after a fight has parted them
//   display <width> <height>           (PT221) the window's size instead of 1024x768, read before
//                                      the first frame wherever the line stands
//   log <text>                         a marker in session.jsonl
//   quit                               client state 1 (the client's own quit) and stop
//
// The end of the script acts as `quit`. A command that opens NnErrorRunModal's dialog stops
// the script until the dialog closes, because TickClientFrame does not run meanwhile. The
// prompts' loop (NnPromptRunYesNo, NnPromptRunChoice, NnPromptRunTextEntry) calls
// OracleFrameTick itself, so the script goes on under a prompt and can dump and answer it.
//
// Output files (one JSON object per line, floats as 8 hex digits, doubles as 16)
//
//   session.jsonl  start, display, seed, screen changes, script lines, dumps (a tree dump's cursor
//                  and button records after it), quit
//   tree.jsonl     per dump a "dump" head record, then one record per Win3D node
//   keymap.jsonl   the parsed KeyMap.ini (phase "base") and after UserKeyMap.ini ("user")
//   layout.jsonl   PAGE descriptors, [BaseFrame] control INI subtrees, keylist.ini,
//                  optlist.ini, the HUD element list
//   iclient.jsonl  every IClient / IChatClient call (oracle_iclient_args.h)
//   server.jsonl   the in-process server's clock (pub::GetRwTime) at the start of each frame
//   gunanim.jsonl  the joints of a gun's use_animation for 12 frames after the fire command
//                  shot it (PT119)
//   effects.jsonl  the fire command's records and the bolts CliLauncherFireProjectiles makes
//   ai.jsonl       every ship's behaviour manager ("ai", PT31), every 15 frames and on change;
//                  the shipview command's records
//   shot_NNNN_<label>.bmp  screenshots, NNNN counting from 0001
//
// design/reference-build.md section 8 has every record layout.

#include "globals.h"
#include "oracle_mode.h"
#include "cli_asteroid.h"
#include "cli_nebula.h"
#include "oracle_json.h"

#include "client_state.h"          // G_PendingClientStateId
#include "fade_to_black.h"          // GetFadeLevel, GetFadeTarget, GetFadeColour (the fade record)
#include "common_id.h"            // CreateID (the select command)
#include "common_misc.h"          // SUBOBJ_ID_NONE (the select command)
#include "hud_command_dispatch.h"  // HudCommandRecord, HudDispatchCommand,
                                   // FSpaceCommand, SpaceSendCommand (select)
#include "hud_element_list.h"      // HUDItem
#include "hud_contact_list.h"      // HudContactListOracleEntries (the contactview command)
#include "input_manager.h"         // SetClientSoftwareCursor (the clickat command)
#include "hud_target.h"           // HudIsMousePickBlocked (the command note)
#include "nn_navmap.h"            // G_NavMapRequestedSystem (the command note)
#include "menu_universe_base.h"   // IsClientLocationInTransition (the command note)
#include "nn_modal.h"             // G_bNnScreenUp (the command note)
#include "list_box.h"              // ListBox (the row command)
#include "menu_keymap_config.h"    // FKeyCmd, FKeyMapGroup, the oracle views
#include "nn_preferences.h"        // NnPreferences, FKeyRow, FPrefOption
#include "nn_text_control.h"       // NnTextControl
#include "nn_button_control.h"     // NnButtonControl (the dumps' button records)
#include "text_win.h"              // TextWin
#include "ui_page_desc.h"          // FUiPageData, FUiWidgetEntry, payloads
#include "space_camera.h"          // FSpaceCamera (the clickat command)
#include "space_app.h"             // G_SpaceApp (the hudgate record)
#include "space_letterbox.h"       // GetLetterboxAmount (the hudgate record)
#include "hud_status_core.h"       // G_HudTargetPanel (the hudgate record)
#include "cli_projectile_fx.h"     // CliShipFireWeapons (the fire command)
#include "cli_asteroid_dynamic.h"  // FCliDynamicAsteroidGameobj (the rock command)
#include "client_gameobj.h"        // FClientEquippedObj (the fire command)
#include "common_cequip.h"         // CEGun, CEquipTraverser (the fire command)
#include "common_cobject.h"        // CEqObj (the fire command)
#include "common_physys.h"         // PhySys::GetAngularVelocityOS (the shipview records)
#include "oracle_sim_hooks.h"       // OracleSimCoreOf, OracleSimReadCore, OracleSimReadEnv (shipview)
#include "common_iface.h"          // IObjRW, IObjAffect (the fire command)
#include "player_behavior.h"       // GetPlayerObjRW (the fire command)
#include "player_spawn.h"          // GetPlayerConnectionId (the fire command)
#include "hud_widescreen.h"        // WidescreenHudShiftPixelsFor (the clickat command)
#include "win3d.h"
#include "wincontrol_base.h"
#include "gameflow.h"              // OracleClickHotspotAt (the clickchar command)
#include "gf_character_object.h"   // FCharacterObject (the clickchar command)
#include "gf_hotspot.h"            // FHotspot::ScreenRect (the clickchar command)
#include "room_control.h"          // GetRoomObjectList, GetRoomRuntimeRoomId (clickchar)
#include "gf_object_ship.h"        // GfObjectShip (the roomview command)
#include "gf_script.h"             // G_GfCameraPool (the roomview command)
#include "gf_script_object.h"      // G_GfScriptManager (the roomview command's clocks)
#include "scenescript_iface.h"     // IScriptEngine::Slot19GetClock (the roomview command's clocks)
#include "client_objdb.h"          // ClientObjDb_GetKindHead (the objview command)
#include "oracle_ai.h"             // OracleAiReadManager (the ai records)
#include "oracle_particlefx.h"     // the particle module's draw hook (the pfxdraw records)
#include "common_archetype.h"      // Archetype::Root (the objview command)
#include "common_universe.h"       // Universe::IZone (the rock command)

#include "NeuronRuntime.h"
#include "common_csys.h"           // Csys
#include "common_goods.h"          // RoomData and its records
#include "oracle_sim_hooks.h"      // GOracleSimHooks: the in-process server's fixed clock
#include "neuroncomponents.h"
#include "render/IRenderPipeline.h"

#include <ctype.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <string>
#include <typeinfo>
#include <algorithm>
#include <map>
#include <vector>
#include <windows.h>
#include <intrin.h>
#include <tlhelp32.h>

// hud_element_list.cpp: HudElementListRender's calls since the last "hudgate" record.
extern int G_OracleHudRenders;

#pragma intrinsic(_ReturnAddress)

namespace
{
    double const kOracleFrameSeconds = 1.0 / 30.0;
    // srand seed in oracle mode ("ORAC").
    unsigned const kOracleRandSeed = 0x4f524143u;
    // The in-process server's clock at frame 0 under the fixed clock: Oracle.exe sim's
    // default ClockStart (Oracle/oracle_sim.cpp).
    double const kOracleServerClockStart = 1000.0;
    // frames between a screen change and its automatic dump (one second of game time).
    unsigned const kOracleSettleFrames = 30u;
    unsigned const kOracleFlashByte = 64u; // (D1724, waitflash) a flash bright enough to see
    int const kOracleWidth = 0x400;
    int const kOracleHeight = 0x300;
    int const kOracleColorBits = 0x20;
    // bounds on one tree walk, against a corrupt tree.
    unsigned const kMaxTreeNodes = 100000u;
    int const kMaxTreeDepth = 64;

    // Decision O59 (3): a path under the run folder (the working directory, which the
    // client-oracle job sets to the run) is written relative to it, so the layout records'
    // paths compare on any machine. A relative path, or one elsewhere, is written as given.
    char const* RunRelativePath(char const* Path)
    {
        if (Path == nullptr)
            return Path;
        char Folder[MAX_PATH];
        DWORD const Length = GetCurrentDirectoryA(MAX_PATH, Folder);
        if (Length == 0 || Length >= MAX_PATH)
            return Path;
        if (_strnicmp(Path, Folder, Length) != 0)
            return Path;
        char const* Rest = Path + Length;
        // the folder's own trailing separator (a drive root), else the path's.
        if (Folder[Length - 1] == '\\' || Folder[Length - 1] == '/')
            return Rest;
        if (*Rest == '\\' || *Rest == '/')
            return Rest + 1;
        return Path;
    }

    char const* const kStreamFiles[kOracleStreamCount] = {
        "session.jsonl", "tree.jsonl", "keymap.jsonl", "layout.jsonl", "iclient.jsonl",
        "server.jsonl", "audio.jsonl", "effects.jsonl", "rand.jsonl", "ai.jsonl",
        "sources.jsonl"};

    struct FOracleState
    {
        bool bActive;
        std::string OutDir;
        FILE* Files[kOracleStreamCount];
        CRITICAL_SECTION Lock;
        unsigned Frame;
        volatile LONG IClientSeq;

        std::vector<std::string> Script;
        size_t NextLine;
        unsigned WaitUntil;
        bool bWaitScreen;
        std::string WaitKind;
        unsigned WaitId;
        unsigned WaitDeadline;
        unsigned WaitLine;
        // Oracle instrumentation (D1724, waitflash): the wait, and the last frame a nebula's
        // lightning light was lit in with its colour's brightest byte.
        bool bWaitFlash;
        unsigned FlashFrame;
        unsigned FlashByte;
        bool bDone;

        unsigned AutoDumpFrame;
        std::string AutoLabel;
        // OracleMissionTrace asked Content.dll for the live mission trace.
        bool bMissionTrace;
        // Oracle instrumentation (PT10, destroy): the `destroy` lines' labels, in order, for
        // OracleDestroyPending after the frame's lines.
        std::vector<std::string> PendingDestroys;
        // Oracle instrumentation (PT10, shipview): each watched ship's id and the last frame
        // whose start records it.
        std::map<unsigned, unsigned> ShipViews;
        // Oracle instrumentation (PT48, debrisview): the last frame whose start records the
        // kind-10 objects, 0 for none.
        unsigned DebrisViewUntil;
        // Oracle instrumentation (PT119): a `fire` command is shooting, the launcher playback
        // gunanim.jsonl follows, and the last frame whose start records it (0 for none).
        bool bScriptFires;
        int GunAnimation;
        unsigned GunAnimationUntil;
        // Oracle instrumentation (PT10, psitrace): the first and last frame whose physics the
        // psiunit records cover (0 for none), and the next record's number in its frame.
        unsigned PsiFrom;
        unsigned PsiUntil;
        unsigned PsiN;
        unsigned PsiNFrame;
        // Oracle instrumentation (D87, solidtrace): the first and last frame whose solid and
        // contact records are written (0 for none).
        unsigned SolidFrom;
        unsigned SolidUntil;
        // Oracle instrumentation (buzztrace): the first and last frame whose buzz records are
        // written (0 for none).
        unsigned BuzzFrom;
        unsigned BuzzUntil;
        // the latest screen change of each kind; -1 (all bits) before the first.
        unsigned LastClient;
        unsigned LastMenu;
        unsigned LastRoom;

        unsigned DumpCount;
        unsigned ShotCount;

        // The last DrawScene's space records and its frame (OracleSceneBegin), written to
        // layout.jsonl with the next dump, whose screenshot shows that draw.
        std::vector<std::string> SceneRecords;
        unsigned SceneFrame;

        // The last RoomControlDraw's records and its frame (OracleRoomBegin), written to
        // layout.jsonl with the next dump under a "roomdump" head (PT49).
        std::vector<std::string> RoomRecords;
        unsigned RoomFrame;
    };

    FOracleState G;

    // The psitrace command's OnSimUnitPsi (defined with the other per-frame records).
    void __cdecl OracleSimUnitPsi(IVP_Environment* Environment, IVP_Simulation_Unit* Unit,
                                  int Phase, bool bMovementCheck);

    // The solidtrace command's OnSolid and OnContact (defined with them).
    void __cdecl OracleSolid(FOracleSimSolid const& Solid);
    void __cdecl OracleContact(CObject const* ObjectA, CObject const* ObjectB, unsigned int PartIdA,
                               unsigned int PartIdB, Vector const& Point, Vector const& Normal,
                               Vector const& RelativeVelocity);

    // The buzztrace command's OnBuzz (defined with them).
    void __cdecl OracleBuzz(FOracleSimBuzz const& Buzz);

    // A node of a flattened Win3D tree: pre-order, roots in registry order.
    struct FNode
    {
        Win3D* Object;
        int Parent;
        int Depth;
        bool bVisible; // its own and every ancestor's kWin3DVisible bit
    };

    [[noreturn]] void Fail(char const* Message, char const* Detail)
    {
        std::string Text = "OutpostFrontier +oracle: ";
        Text += Message;
        if (Detail != nullptr)
        {
            Text += ": ";
            Text += Detail;
        }
        Text += "\n";
        OutputDebugStringA(Text.c_str());
        fputs(Text.c_str(), stderr);
        ExitProcess(3);
    }

    std::string Trim(std::string const& Text)
    {
        size_t Begin = 0;
        size_t End = Text.size();
        while (Begin < End && isspace(static_cast<unsigned char>(Text[Begin])) != 0)
            ++Begin;
        while (End > Begin && isspace(static_cast<unsigned char>(Text[End - 1])) != 0)
            --End;
        return Text.substr(Begin, End - Begin);
    }

    // Splits off the first blank-separated word; Rest gets the trimmed remainder.
    std::string FirstWord(std::string const& Text, std::string* Rest)
    {
        size_t End = 0;
        while (End < Text.size() && isspace(static_cast<unsigned char>(Text[End])) == 0)
            ++End;
        *Rest = Trim(Text.substr(End));
        return Text.substr(0, End);
    }

    bool ParseUnsigned(std::string const& Text, unsigned* Out)
    {
        if (Text.empty())
            return false;
        // decimal, or hex after "0x" (no octal: "030" is thirty).
        bool const bHex = Text.size() > 2 && Text[0] == '0' && (Text[1] == 'x' || Text[1] == 'X');
        char* End = nullptr;
        unsigned long const Value = strtoul(Text.c_str(), &End, bHex ? 16 : 10);
        if (End == nullptr || *End != '\0')
            return false;
        *Out = static_cast<unsigned>(Value);
        return true;
    }

    std::string SanitizeLabel(std::string const& Label)
    {
        std::string Out;
        for (size_t Index = 0; Index < Label.size() && Out.size() < 48; ++Index)
        {
            char const Ch = Label[Index];
            if (isalnum(static_cast<unsigned char>(Ch)) != 0 || Ch == '-' || Ch == '_' ||
                Ch == '.')
                Out.push_back(Ch);
            else
                Out.push_back('_');
        }
        if (Out.empty())
            Out = "dump";
        return Out;
    }

    void Head(FOracleJson& J, char const* Rec)
    {
        J.Uint("frame", G.Frame);
        J.Str("rec", Rec);
    }

    void Session(FOracleJson& J)
    {
        OracleWriteRecord(kOracleSession, J.Finish());
    }

    // ---- interface tree -----------------------------------------------------------------

    void CollectRoot(Win3D* Object, void* Context)
    {
        if (Object == nullptr || Object->GetParent() != nullptr)
            return;
        if ((Object->Flags & kWin3DUnregistered) != 0)
            return;
        static_cast<std::vector<Win3D*>*>(Context)->push_back(Object);
    }

    void FlattenFrom(Win3D* Object, int Parent, int Depth, bool bParentVisible,
                     std::vector<FNode>& Out)
    {
        if (Object == nullptr || Out.size() >= kMaxTreeNodes || Depth > kMaxTreeDepth)
            return;
        FNode Node;
        Node.Object = Object;
        Node.Parent = Parent;
        Node.Depth = Depth;
        Node.bVisible = bParentVisible && (Object->Flags & kWin3DVisible) != 0;
        int const Self = static_cast<int>(Out.size());
        Out.push_back(Node);
        for (Win3D* Child = Object->GetChildHead(); Child != nullptr;
             Child = Child->GetNextSibling())
        {
            if (Out.size() >= kMaxTreeNodes)
                return;
            FlattenFrom(Child, Self, Depth + 1, Node.bVisible, Out);
        }
    }

    void FlattenAll(std::vector<FNode>& Out)
    {
        std::vector<Win3D*> Roots;
        Win3DForEachRegistered(CollectRoot, &Roots);
        for (size_t Index = 0; Index < Roots.size(); ++Index)
            FlattenFrom(Roots[Index], -1, 0, true, Out);
    }

    char const* RttiName(void const* Object, std::type_info const& Info)
    {
        return Object != nullptr ? Info.name() : nullptr;
    }

    // The fields of one node, after the caller's own keys.
    void NodeFields(FOracleJson& J, FNode const& Node, int Index)
    {
        Win3D* const Object = Node.Object;
        J.Int("i", Index);
        J.Int("p", Node.Parent);
        J.Int("d", Node.Depth);
        J.Str("class", Object->ClassName);
        J.Str("rtti", RttiName(Object, typeid(*Object)));
        J.StrN("name", Object->Name, sizeof(Object->Name));
        // Bits 0-3 only: the constructor keeps bits 4-7 from the heap (`Flags & 0xf8`, as the
        // original does), so they differ from run to run and carry no state.
        J.Uint("flags", Object->Flags & 0x0f);
        J.Bool("vis", Node.bVisible);
        J.Uint("layer", Object->DrawLayer);
        J.Int("sub", Object->DrawSubLayer);
        J.Int("hit", Object->HitPriority);
        J.FloatArray("pos", Object->Position, 3);
        J.FloatArray("orient", Object->Orientation, 9);

        if (WinControl* const Control = dynamic_cast<WinControl*>(Object))
        {
            J.BeginObject("ctl");
            J.FloatArray("offset", Control->Offset, 3);
            J.FloatArray("half", Control->HalfExtents, 3);
            J.FloatArray("hitoff", Control->HitOffset, 3);
            J.Int("tooltip", Control->ToolTipIds);
            J.StrN("mesh", Control->MeshPath, sizeof(Control->MeshPath));
            J.StrN("hp", Control->HardpointName, sizeof(Control->HardpointName));
            J.Uint("nz", Control->bNoZEnable);
            J.EndObject();
        }
        if (TextWin* const Text = dynamic_cast<TextWin*>(Object))
        {
            J.WStr("text", Text->Text.Text);
            J.BeginObject("tw");
            J.Float("scale", Text->TextScale);
            J.Float("w", Text->Width);
            J.Float("h", Text->Height);
            J.EndObject();
        }
        else if (NnTextControl* const Label = dynamic_cast<NnTextControl*>(Object))
        {
            FFontString const* const String = Label->GetFontString();
            J.WStr("text", String != nullptr ? String->Text : nullptr);
            J.BeginObject("tc");
            J.Float("w", Label->Width);
            J.Float("h", Label->Height);
            J.EndObject();
        }
    }

    // The text a TextWin or TextControl shows, or null.
    wchar_t const* NodeText(Win3D* Object)
    {
        if (TextWin* const Text = dynamic_cast<TextWin*>(Object))
            return Text->Text.Text;
        if (NnTextControl* const Label = dynamic_cast<NnTextControl*>(Object))
        {
            FFontString const* const String = Label->GetFontString();
            return String != nullptr ? String->Text : nullptr;
        }
        return nullptr;
    }

    bool CaptionEquals(wchar_t const* Text, std::string const& Caption)
    {
        if (Text == nullptr)
            return false;
        size_t Index = 0;
        for (; Index < Caption.size(); ++Index)
        {
            wchar_t const Ch = Text[Index];
            if (Ch == L'\0' || Ch > 0x7f)
                return false;
            if (toupper(static_cast<unsigned char>(Ch)) !=
                toupper(static_cast<unsigned char>(Caption[Index])))
                return false;
        }
        return Text[Index] == L'\0';
    }

    void WriteTree(unsigned DumpId, std::string const& Label, std::string const& ShotName)
    {
        std::vector<FNode> Nodes;
        FlattenAll(Nodes);
        unsigned Roots = 0;
        for (size_t Index = 0; Index < Nodes.size(); ++Index)
        {
            if (Nodes[Index].Parent < 0)
                ++Roots;
        }

        FOracleJson HeadJ;
        Head(HeadJ, "dump");
        HeadJ.Uint("dump", DumpId);
        HeadJ.Str("label", Label.c_str());
        HeadJ.Int("client", static_cast<int>(G.LastClient));
        HeadJ.Int("menu", static_cast<int>(G.LastMenu));
        HeadJ.Uint("room", G.LastRoom);
        if (ShotName.empty())
            HeadJ.Null("shot");
        else
            HeadJ.Str("shot", ShotName.c_str());
        HeadJ.Uint("roots", Roots);
        HeadJ.Uint("nodes", static_cast<unsigned>(Nodes.size()));
        OracleWriteRecord(kOracleTree, HeadJ.Finish());

        for (size_t Index = 0; Index < Nodes.size(); ++Index)
        {
            FOracleJson J;
            J.Uint("dump", DumpId);
            NodeFields(J, Nodes[Index], static_cast<int>(Index));
            OracleWriteRecord(kOracleTree, J.Finish());
        }
    }

    // ---- screenshots --------------------------------------------------------------------

    void PutLittleEndian(std::vector<unsigned char>& Out, unsigned long Value, int Bytes)
    {
        for (int Index = 0; Index < Bytes; ++Index)
            Out.push_back(static_cast<unsigned char>((Value >> (Index * 8)) & 0xFF));
    }

    // The last finished frame, from the back buffer (D2047): in a window the renderer presents
    // with a copying swap effect, which leaves the back buffer as it was drawn, while the front
    // buffer is the screen and shows a frame 2 to 3 presents older. IRenderPipeline::LockBuffer
    // reads it when the engine INI's [RenderPipeline] sets LOCKABLE_BACKBUFFER, as the oracle
    // job's run folder does (the shipped INI does not). Written as a 24-bit bottom-up BMP, as
    // D3DX writes PrintScreen's. False when the buffer cannot be read.
    bool WriteBackBuffer(IRenderPipeline* Pipe, std::string const& Path)
    {
        unsigned long Desc[5] = {0, 0, 0, 0, 0}; // width, height, pitch, bits, pfenum
        if (Pipe->LockBuffer(Desc) < 0)
            return false;
        unsigned long const Width = Desc[0];
        unsigned long const Height = Desc[1];
        unsigned long const Pitch = Desc[2];
        unsigned char const* const Bits =
            reinterpret_cast<unsigned char const*>(static_cast<uintptr_t>(Desc[3]));
        // pfenum 7 and 8: the two 32-bit formats, blue first.
        bool const bReadable = (Desc[4] == 7 || Desc[4] == 8) && Bits != nullptr && Width != 0 &&
                               Height != 0 && Pitch >= Width * 4;
        std::vector<unsigned char> Bmp;
        if (bReadable)
        {
            unsigned long const Row = (Width * 3 + 3) & ~3ul;
            Bmp.reserve(54 + Row * Height);
            Bmp.push_back('B');
            Bmp.push_back('M');
            PutLittleEndian(Bmp, 54 + Row * Height, 4);
            PutLittleEndian(Bmp, 0, 4);
            PutLittleEndian(Bmp, 54, 4);
            PutLittleEndian(Bmp, 40, 4);
            PutLittleEndian(Bmp, Width, 4);
            PutLittleEndian(Bmp, Height, 4);
            PutLittleEndian(Bmp, 1, 2);
            PutLittleEndian(Bmp, 24, 2);
            PutLittleEndian(Bmp, 0, 4);
            PutLittleEndian(Bmp, Row * Height, 4);
            for (int Index = 0; Index < 4; ++Index)
                PutLittleEndian(Bmp, 0, 4);
            for (unsigned long Y = Height; Y-- > 0;)
            {
                unsigned char const* const Source = Bits + static_cast<size_t>(Y) * Pitch;
                for (unsigned long X = 0; X < Width; ++X)
                    Bmp.insert(Bmp.end(), Source + X * 4, Source + X * 4 + 3);
                for (unsigned long Pad = Width * 3; Pad < Row; ++Pad)
                    Bmp.push_back(0);
            }
        }
        Pipe->UnlockBuffer();
        if (!bReadable)
            return false;
        FILE* const File = fopen(Path.c_str(), "wb");
        if (File == nullptr)
            return false;
        bool const bWritten = fwrite(&Bmp[0], 1, Bmp.size(), File) == Bmp.size();
        return fclose(File) == 0 && bWritten;
    }

    // The shot of the last finished frame. Returns the file name; empty on failure, with a
    // `shotfailed` record in the session: never PrintScreen's older frame in its place, since
    // the comparisons would not know which of the two they read.
    std::string TakeShot(std::string const& Label)
    {
        G.ShotCount += 1;
        char Name[96];
        sprintf(Name, "shot_%04u_%s.bmp", G.ShotCount, SanitizeLabel(Label).c_str());
        IRenderPipeline* const Pipe = NeuronRuntime::Pipeline;
        if (Pipe != nullptr && WriteBackBuffer(Pipe, G.OutDir + "\\" + Name))
            return std::string(Name);
        FOracleJson J;
        Head(J, "shotfailed");
        J.Str("shot", Name);
        J.Str("why", "the back buffer could not be read or written; does the engine INI's "
                     "[RenderPipeline] set LOCKABLE_BACKBUFFER = true?");
        Session(J);
        return std::string();
    }

    // A tree dump's interface state that its nodes do not carry (D2034): the software cursor,
    // then each button's state (NnButtonControl +0x330..+0x337, a toggle's state) by its node
    // index, written to the session after the dump's record.
    void WriteButtons(unsigned DumpId)
    {
        int CursorX = 0;
        int CursorY = 0;
        int CursorZ = 0;
        GetClientSoftwareCursor(&CursorX, &CursorY, &CursorZ);
        FOracleJson C;
        Head(C, "cursor");
        C.Uint("dump", DumpId);
        C.Int("x", CursorX);
        C.Int("y", CursorY);
        Session(C);

        std::vector<FNode> Nodes;
        FlattenAll(Nodes);
        for (size_t Index = 0; Index < Nodes.size(); ++Index)
        {
            Win3D* const Object = Nodes[Index].Object;
            NnButtonControl* const Button = dynamic_cast<NnButtonControl*>(Object);
            if (Button == nullptr)
                continue;
            FOracleJson J;
            Head(J, "button");
            J.Uint("dump", DumpId);
            J.Int("i", static_cast<int>(Index));
            J.StrN("name", Object->Name, sizeof(Object->Name));
            J.Uint("bits", Button->ButtonBits);
            J.Uint("bits2", Button->ButtonBits2);
            J.Bool("spin", Button->bSpin != 0);
            J.Bool("blink", Button->bBlink != 0);
            J.Bool("phase", Button->bBlinkPhase != 0);
            J.Uint("montage", Button->MontageMode);
            J.Bool("colour", Button->bUseColour != 0);
            J.Bool("glow", Button->bGlow != 0);
            NnToggleButtonControl* const Toggle = dynamic_cast<NnToggleButtonControl*>(Button);
            if (Toggle == nullptr)
                J.Null("toggle");
            else
                J.Int("toggle", Toggle->ToggleState);
            Session(J);
        }
    }

    // Oracle instrumentation (PT4, the owner's launch roll): the `roomview` command's record in
    // a base (with the Gf object ship): the Gf camera pool's active slot with its position,
    // orientation and half field of view, and the player ship's instance position and
    // orientation; outside a base only the slot, -1. Then (PT4's one-frame lead) the clock
    // of each Gf script sequence's current script, in the script manager's order (-1 for a
    // sequence with no current script or engine).
    void WriteRoomView(std::string const& Label)
    {
        FObjectShip* const Ship = GfObjectShip();
        int const Active = Ship != nullptr ? G_GfCameraPool.ActiveIndex : -1;
        FOracleJson J;
        Head(J, "roomview");
        J.Str("label", Label.c_str());
        J.Int("slot", Active);
        if (Active >= 0)
        {
            FGfCameraSlot const& Slot = G_GfCameraPool.Slots[Active];
            J.FloatArray("cpos", Slot.Pos, 3);
            J.FloatArray("corient", Slot.Orient, 9);
            J.Float("fov", Slot.HalfFovXDeg);
        }
        if (Ship != nullptr && Ship->GetEngineInstance() != nullptr)
        {
            void* const Instance = Ship->GetEngineInstance();
            J.FloatArray("ipos", NeuronRuntime::Engine->GetInstancePosition(Instance), 3);
            J.FloatArray("iorient", NeuronRuntime::Engine->GetInstanceOrientation(Instance), 9);
        }
        J.BeginArray("clocks");
        for (std::list<FGfScriptSequence*>::const_iterator It = G_GfScriptManager.Sequences.begin();
             It != G_GfScriptManager.Sequences.end(); ++It)
        {
            FGfScriptSequence const* const Sequence = *It;
            int Clock = -1;
            if (Sequence->Current >= 0)
            {
                FGfScript* const Script = Sequence->Entries[Sequence->Current].Script;
                if (Script != nullptr && Script->Engine != nullptr)
                    Clock = Script->Engine->Slot19GetClock();
            }
            J.Int(nullptr, Clock);
        }
        J.EndArray();
        OracleWriteRecord(kOracleLayout, J.Finish());
    }

    // Oracle instrumentation (PT5, the owner's still container): the `objview` command's records,
    // one per client game object of the ManagerKind buckets 7 (loot), 9 (dynamic asteroids) and
    // 10 (plain objects, the debris), in bucket and link order: bucket, id, the archetype's
    // nickname id (0 without one), and the world position and orientation.
    void WriteObjView(std::string const& Label)
    {
        static int const kKinds[] = {7, 9, 10};
        for (int const Kind : kKinds)
        {
            for (FClientGameobj* Go = ClientObjDb_GetKindHead(&Kind); Go != nullptr; Go = Go->ListNext)
            {
                CObject* const Obj = Go->GetObject();
                Archetype::Root* const Arch = Obj != nullptr ? Obj->get_archetype() : nullptr;
                FOracleJson J;
                Head(J, "objview");
                J.Str("label", Label.c_str());
                J.Uint("bucket", static_cast<unsigned>(Kind));
                J.Uint("id", Go->get_id());
                J.Uint("arch", Arch != nullptr ? Arch->Nickname.Id : 0u);
                J.FloatArray("pos", &Go->get_position().x, 3);
                J.FloatArray("orient", &Go->get_orientation().E[0][0], 9);
                OracleWriteRecord(kOracleLayout, J.Finish());
            }
        }
    }

    // Oracle instrumentation (PT82, sn1's contact list): the `contactview` command's records, one
    // per client game object of the ship bucket (ManagerKind 1) in link order: its id, its cached
    // attitude class towards the player and the cache's countdown (+0x9c and +0xa0, read without
    // GetCachedAttitude, which would count down), and its attitude towards the player now
    // (get_attitude_towards, as GetAttitudeClass reads it; null when it fails or there is no
    // player).
    void WriteContactView(std::string const& Label)
    {
        int const Kind = 1;
        IObjInspect const* const Player =
            static_cast<IObjInspect const*>(static_cast<IObjRW*>(GetPlayerObjRW()));
        for (FClientGameobj* Go = ClientObjDb_GetKindHead(&Kind); Go != nullptr; Go = Go->ListNext)
        {
            FOracleJson J;
            Head(J, "contactview");
            J.Str("label", Label.c_str());
            J.Uint("id", Go->get_id());
            J.Int("cached", Go->CachedAttitude);
            J.Int("countdown", Go->AttitudeCountdown);
            float Attitude = 0.0f;
            IObjInspect const* const Viewer = Go;
            if (Player != nullptr && Viewer->get_attitude_towards(Attitude, Player) == 0)
                J.Float("attitude", Attitude);
            else
                J.Null("attitude");
            OracleWriteRecord(kOracleLayout, J.Finish());
        }

        // the contact list's entries in its order (PT82): row, kind, id and distance.
        HudContactListOracleEntries(
            [](void* Ctx, int Row, int EntryKind, unsigned Id, float Distance)
            {
                FOracleJson J;
                Head(J, "contactentry");
                J.Str("label", static_cast<std::string const*>(Ctx)->c_str());
                J.Int("row", Row);
                J.Int("kind", EntryKind);
                J.Uint("id", Id);
                J.Float("distance", Distance);
                OracleWriteRecord(kOracleLayout, J.Finish());
            },
            const_cast<std::string*>(&Label));
    }

    void Dump(std::string const& Label, bool bTree, bool bShot, char const* Cause)
    {
        G.DumpCount += 1;
        unsigned const DumpId = G.DumpCount;
        std::string ShotName;
        if (bShot)
            ShotName = TakeShot(Label);
        if (bTree)
            WriteTree(DumpId, Label, ShotName);

        // The space scene the screenshot shows: the last DrawScene's records, under a head
        // that names the dump.
        if (!G.SceneRecords.empty())
        {
            FOracleJson SceneJ;
            Head(SceneJ, "scenedump");
            SceneJ.Uint("dump", DumpId);
            SceneJ.Str("label", Label.c_str());
            SceneJ.Uint("drawn", G.SceneFrame);
            SceneJ.Uint("records", static_cast<unsigned>(G.SceneRecords.size()));
            OracleWriteRecord(kOracleLayout, SceneJ.Finish());
            for (std::string const& Line : G.SceneRecords)
                OracleWriteRecord(kOracleLayout, Line);
        }

        // The room the screenshot shows: the last RoomControlDraw's records (PT49).
        if (!G.RoomRecords.empty())
        {
            FOracleJson RoomJ;
            Head(RoomJ, "roomdump");
            RoomJ.Uint("dump", DumpId);
            RoomJ.Str("label", Label.c_str());
            RoomJ.Uint("drawn", G.RoomFrame);
            RoomJ.Uint("records", static_cast<unsigned>(G.RoomRecords.size()));
            OracleWriteRecord(kOracleLayout, RoomJ.Finish());
            for (std::string const& Line : G.RoomRecords)
                OracleWriteRecord(kOracleLayout, Line);
        }

        FOracleJson J;
        Head(J, "dump");
        J.Uint("dump", DumpId);
        J.Str("cause", Cause);
        J.Str("label", Label.c_str());
        J.Bool("tree", bTree);
        if (!bShot)
            J.Null("shot");
        else if (ShotName.empty())
            J.Str("shot", "");
        else
            J.Str("shot", ShotName.c_str());
        Session(J);
        if (bTree)
            WriteButtons(DumpId);
    }

    // ---- script -------------------------------------------------------------------------

    unsigned* LastScreenOf(std::string const& Kind)
    {
        if (Kind == "client")
            return &G.LastClient;
        if (Kind == "menu")
            return &G.LastMenu;
        if (Kind == "room")
            return &G.LastRoom;
        return nullptr;
    }

    void Quit(char const* Why)
    {
        G.bDone = true;
        G_PendingClientStateId = 1;
        FOracleJson J;
        Head(J, "quit");
        J.Str("why", Why);
        Session(J);
    }

    Win3D* ResolveTarget(std::string const& Spec, std::string* Note)
    {
        std::vector<FNode> Nodes;
        FlattenAll(Nodes);
        if (!Spec.empty() && Spec[0] == '#')
        {
            unsigned Index = 0;
            if (!ParseUnsigned(Spec.substr(1), &Index) || Index >= Nodes.size())
            {
                *Note = "no such node";
                return nullptr;
            }
            return Nodes[Index].Object;
        }

        bool const bText = Spec.compare(0, 5, "text:") == 0;
        std::string const Key = bText ? Spec.substr(5) : Spec;
        Win3D* Fallback = nullptr;
        for (size_t Index = 0; Index < Nodes.size(); ++Index)
        {
            Win3D* const Object = Nodes[Index].Object;
            bool const bMatch = bText ? CaptionEquals(NodeText(Object), Key)
                                      : _stricmp(Object->Name, Key.c_str()) == 0;
            if (!bMatch)
                continue;
            if (Nodes[Index].bVisible)
                return Object;
            if (Fallback == nullptr)
                Fallback = Object;
        }
        if (Fallback == nullptr)
            *Note = "not found";
        return Fallback;
    }

    bool DoClick(std::string const& Spec, std::string* Note)
    {
        Win3D* const Target = ResolveTarget(Spec, Note);
        if (Target == nullptr)
            return false;
        FWin3DMouseEvent Press;
        Press.Field0 = -1;
        Press.Field1 = 2;
        FWin3DMouseEvent Release;
        Release.Field0 = -1;
        Release.Field1 = 1;
        bool const bPress = Target->MouseEvent(&Press);
        bool const bRelease = Target->MouseEvent(&Release);
        char Text[64];
        sprintf(Text, "press=%d release=%d", bPress ? 1 : 0, bRelease ? 1 : 0);
        *Note = Text;
        return true;
    }

    // clickat <target>: the software cursor put over the target's hit box (its position, offset
    // and hit offset, projected through the interface camera: the inverse of
    // ScreenToNearPlane), then the press and release of click. The buttons hit-test the
    // cursor's ray on release (NnButtonControl::MouseEvent), which click's parked pointer
    // misses; click itself is left as it is, so the other scripts' dumps do not move.
    bool DoClickAt(std::string const& Spec, std::string* Note)
    {
        Win3D* const Target = ResolveTarget(Spec, Note);
        if (Target == nullptr)
            return false;
        WinControl* const Control = dynamic_cast<WinControl*>(Target);
        FSpaceCamera* const Cam = Win3DGetCamera();
        if (Control == nullptr || Cam == nullptr)
        {
            *Note = Control == nullptr ? "not a control" : "no camera";
            return false;
        }
        double P[3];
        for (int Axis = 0; Axis < 3; ++Axis)
            P[Axis] = static_cast<double>(Target->Position[Axis]) + Control->Offset[Axis] +
                      Control->HitOffset[Axis];
        // Into the camera's frame: the transpose of its row-major orientation.
        double L[3];
        for (int Axis = 0; Axis < 3; ++Axis)
            L[Axis] = Cam->World[Axis] * P[0] + Cam->World[3 + Axis] * P[1] +
                      Cam->World[6 + Axis] * P[2];
        if (!(L[2] < 0.0))
        {
            *Note = "behind the camera";
            return false;
        }
        double X = Cam->ScreenCenterX + L[0] * Cam->XScale / -L[2];
#ifdef OUTPOST_FRONTIER_WIDESCREEN_SUPPORT
        // A corner window of a wide surface: all its points move by the same pixels.
        X += WidescreenHudShiftPixelsFor(Target);
#endif
        double const Y = Cam->ScreenCenterY + L[1] * Cam->YScale / -L[2];
        int const CursorX = static_cast<int>(X + 0.5);
        int const CursorY = static_cast<int>(Y + 0.5);
        SetClientSoftwareCursor(CursorX, CursorY);
#ifdef OUTPOST_FRONTIER_WIDESCREEN_SUPPORT
        // As the window's own mouse calls (MouseEventWidescreen, win3d.cpp): a shifted object
        // tests the cursor through the shifted camera.
        FWidescreenHudShiftScope const Scope(WidescreenHudShiftPixelsFor(Target), false);
#endif
        if (!DoClick(Spec, Note))
            return false;
        char Text[96];
        sprintf(Text, " cursor=%d,%d", CursorX, CursorY);
        *Note += Text;
        return true;
    }

    // Whether Text contains Needle, ignoring ASCII case (an empty Needle never matches; a null
    // Text never does).
    bool ContainsNoCase(char const* Text, std::string const& Needle)
    {
        if (Text == nullptr || Needle.empty())
            return false;
        std::string Lower(Text);
        std::string Want(Needle);
        for (size_t Index = 0; Index < Lower.size(); ++Index)
            Lower[Index] = static_cast<char>(tolower(static_cast<unsigned char>(Lower[Index])));
        for (size_t Index = 0; Index < Want.size(); ++Index)
            Want[Index] = static_cast<char>(tolower(static_cast<unsigned char>(Want[Index])));
        return Lower.find(Want) != std::string::npos;
    }

    // clickchar <key> (P5.9): the current room's first character object with the record key,
    // the software cursor on its hotspot's centre (Rect::get_center), and a left button-down there
    // through the gameflow's hotspot tracking. The note is whether a hotspot took the click.
    // clickchar script:<text> (P5.11): the same for the room's first character whose idle script
    // (CharacterProperties::Script) contains the text, ignoring case -- a character the two
    // clients may key differently (Mission_01a's Juni in the Equipment room).
    bool DoClickChar(std::string const& Rest, std::string* Note)
    {
        unsigned Key = 0;
        std::string ScriptText;
        bool const bByScript = Rest.compare(0, 7, "script:") == 0;
        if (bByScript)
            ScriptText = Trim(Rest.substr(7));
        if (bByScript ? ScriptText.empty() : !ParseUnsigned(Rest, &Key))
        {
            *Note = "usage: clickchar <key> | clickchar script:<text>";
            return false;
        }
        unsigned const Room = GetClientLocationCurrentRoom();
        FCharacterObject* Found = nullptr;
        std::list<FRoomObject*>& Objects = GetRoomObjectList();
        for (std::list<FRoomObject*>::iterator It = Objects.begin(); It != Objects.end(); ++It)
        {
            FCharacterObject* const Character = dynamic_cast<FCharacterObject*>(*It);
            if (Character == nullptr || Character->Owner == nullptr)
                continue;
            if (bByScript ? !ContainsNoCase(Character->Props.Script, ScriptText)
                          : Character->Props.Key != Key)
                continue;
            if (GetRoomRuntimeRoomId(Character->Owner) != Room)
                continue;
            Found = Character;
            break;
        }
        if (Found == nullptr || Found->Hotspot == nullptr)
        {
            *Note = "not found";
            return false;
        }
        int X = 0;
        int Y = 0;
        Found->Hotspot->ScreenRect.get_center(&X, &Y);
        SetClientSoftwareCursor(X, Y);
        int const Point[2] = {X, Y};
        bool const bHit = OracleClickHotspotAt(Point);
        *Note = bHit ? "hit=1" : "hit=0";
        if (bByScript)
        {
            // the key the text found.
            char Text[32];
            sprintf(Text, " key=%u", Found->Props.Key);
            *Note += Text;
        }
        return true;
    }

    // charpos (P5.9): each character of the current room, as its last update left it -- its record
    // key, its idle script and placement name (P5.11), its engine instance's position and
    // orientation, its hotspot's rectangle and its costume (PT6, PT7) -- as a charpos layout
    // record; the note counts them.
    bool DoCharPos(std::string* Note)
    {
        unsigned const Room = GetClientLocationCurrentRoom();
        unsigned Count = 0;
        std::list<FRoomObject*>& Objects = GetRoomObjectList();
        for (std::list<FRoomObject*>::iterator It = Objects.begin(); It != Objects.end(); ++It)
        {
            FCharacterObject* const Character = dynamic_cast<FCharacterObject*>(*It);
            if (Character == nullptr || Character->Owner == nullptr)
                continue;
            if (GetRoomRuntimeRoomId(Character->Owner) != Room)
                continue;
            ++Count;
            FOracleJson J;
            J.Uint("frame", G.Frame);
            J.Str("rec", "charpos");
            J.Uint("room", Room);
            J.Uint("key", Character->Props.Key);
            J.Str("script", Character->Props.Script);
            J.Str("name", Character->Props.NameAnsi);
            // (-1 is the character's no-instance value.)
            void* const Instance = Character->GetEngineInstance();
            bool const bInstance = Instance != reinterpret_cast<void*>(static_cast<intptr_t>(-1));
            J.Bool("instance", bInstance);
            if (bInstance)
            {
                J.FloatArray("pos", NeuronRuntime::Engine->GetInstancePosition(Instance), 3);
                // (PT6, PT7) its orientation too.
                J.FloatArray("orient", NeuronRuntime::Engine->GetInstanceOrientation(Instance), 9);
            }
            if (Character->Hotspot != nullptr)
            {
                Rect const& R = Character->Hotspot->ScreenRect;
                J.Int("left", R.Left);
                J.Int("top", R.Top);
                J.Int("width", R.Width);
                J.Int("height", R.Height);
                J.Bool("offscreen", Character->Hotspot->bOffscreen != 0);
            }
            // (PT6) its costume: the part ids, head first, then the accessories.
            Costume const& Cost = Character->Props.Cost;
            J.BeginArray("parts");
            for (int Part = 0; Part < 4; ++Part)
                J.Uint(nullptr, Cost.PartIds[Part]);
            J.EndArray();
            J.BeginArray("accessories");
            for (unsigned Index = 0; Index < Cost.AccessoryCount && Index < 8; ++Index)
                J.Uint(nullptr, Cost.AccessoryIds[Index]);
            J.EndArray();
            OracleWriteRecord(kOracleLayout, J.Finish());
        }
        char Text[32];
        sprintf(Text, "chars=%u", Count);
        *Note = Text;
        return true;
    }

    bool DoRow(std::string const& Rest, std::string* Note)
    {
        std::string IndexText;
        std::string const Spec = FirstWord(Rest, &IndexText);
        unsigned Index = 0;
        if (!ParseUnsigned(IndexText, &Index))
        {
            *Note = "usage: row <target> <index>";
            return false;
        }
        Win3D* const Target = ResolveTarget(Spec, Note);
        if (Target == nullptr)
            return false;
        ListBox* const List = dynamic_cast<ListBox*>(Target);
        if (List == nullptr)
        {
            *Note = "not a list box";
            return false;
        }
        List->HoverIndex = static_cast<int>(Index);
        FWin3DMouseEvent Press;
        Press.Field0 = -1;
        Press.Field1 = 2;
        bool const bPress = List->MouseEvent(&Press);
        char Text[64];
        sprintf(Text, "press=%d selected=%d", bPress ? 1 : 0, List->SelectedIndex);
        *Note = Text;
        return true;
    }

    bool DoCommand(std::string const& Line, std::string* Note)
    {
        // Oracle instrumentation (PT81): "down" or "up" after the nickname keeps only that
        // half, so a held key (the throttle's 0x43) can span frames.
        std::string Half;
        std::string const Nickname = FirstWord(Line, &Half);
        bool const bOnlyDown = Half == "down";
        bool const bOnlyUp = Half == "up";
        if (!Half.empty() && !bOnlyDown && !bOnlyUp)
        {
            *Note = "usage: command <USER_NICKNAME> [down|up]";
            return false;
        }
        unsigned const Id = KeyMapGetActionNicknameId(Nickname.c_str());
        if (Id == 0)
        {
            *Note = "unknown nickname";
            return false;
        }
        FKeyCmd const* const Cmd = FindKeyCmdById(Id);
        unsigned const Mask = Cmd != nullptr ? Cmd->StateMask : kKeyCmdStateKeyDown;

        FKeyBindingLookup Binding;
        Binding.NicknameId = 0;
        Binding.VirtualKey = 0;
        Binding.Modifiers = 0;
        bool const bActive = KeyMapFindActiveBinding(Id, &Binding);
        if (!bActive)
        {
            Binding.VirtualKey = 0;
            Binding.Modifiers = 0;
            KeyMapFindPrimaryBinding(Id, &Binding);
        }

        FHudCmdRecord* const Record = HudCommandRecord();
        int Down = -1;
        int Up = -1;
        if ((Mask & kKeyCmdStateKeyDown) != 0 && !bOnlyUp)
        {
            memset(Record, 0, sizeof(*Record));
            Record->Key = static_cast<unsigned>(Binding.VirtualKey);
            Record->Modifiers = Binding.Modifiers;
            Record->Field0C = WM_KEYDOWN;
            Record->Arg10 = static_cast<unsigned>(Binding.VirtualKey);
            Record->Byte18 = 1;
            Down = HudDispatchCommand(Id, 1) != 0 ? 1 : 0;
        }
        if ((Mask & kKeyCmdStateKeyUp) != 0 && !bOnlyDown)
        {
            memset(Record, 0, sizeof(*Record));
            Record->Key = static_cast<unsigned>(Binding.VirtualKey);
            Record->Modifiers = Binding.Modifiers;
            Record->Field0C = WM_KEYUP;
            Record->Arg10 = static_cast<unsigned>(Binding.VirtualKey);
            Record->Byte18 = 0;
            Up = HudDispatchCommand(Id, 1) != 0 ? 1 : 0;
        }
        char Text[96];
        sprintf(Text, "id=%u active=%d vk=%d mods=%u down=%d up=%d", Id, bActive ? 1 : 0,
                Binding.VirtualKey, Binding.Modifiers, Down, Up);
        // A record of its own (the client comparisons keep only the screen, dump, waitscreen and
        // script records): the gates NN_MainButton::OnEvent and the HUD's handlers test
        // (HudIsMousePickBlocked's terms) and whether a handler holds the input focus, which
        // filters mode-1 dispatches. It comes before the command's script record.
        FOracleJson Gates;
        Head(Gates, "cmdgates");
        Gates.Uint("id", Id);
        Gates.Bool("nnscreen", G_bNnScreenUp);
        Gates.Int("cursor", static_cast<int>(GetClientMouseCursorDrawFlag()));
        Gates.Bool("paused", IsClientServerTickPaused());
        Gates.Bool("transition", IsClientLocationInTransition());
        Gates.Bool("pickblocked", HudIsMousePickBlocked());
        Gates.Bool("focus", HudGetInputFocus() != nullptr);
        // Oracle instrumentation (#873): the navigation map's pending focus, which
        // NN_MainButton::Draw's NavMapPostPendingOpen posts the map's open (0x63) for.
        Gates.Bool("navmapreq", G_NavMapRequestedSystem != 0);
        Session(Gates);
        *Note = Text;
        return true;
    }

    bool DoKey(std::string const& Line, std::string* Note)
    {
        // Oracle instrumentation (P6.3): "down" or "up" after the key posts only that half.
        std::string Half;
        std::string const Arg = FirstWord(Line, &Half);
        bool const bOnlyDown = Half == "down";
        bool const bOnlyUp = Half == "up";
        if (!Half.empty() && !bOnlyDown && !bOnlyUp)
        {
            *Note = "usage: key <virtual key> [down|up]";
            return false;
        }
        unsigned Vk = 0;
        if (!ParseUnsigned(Arg, &Vk) || Vk == 0 || Vk > 0xff)
        {
            *Note = "bad virtual key";
            return false;
        }
        unsigned const Scan = MapVirtualKeyA(Vk, 0 /* MAPVK_VK_TO_VSC */) & 0xffu;
        LPARAM const DownParam = static_cast<LPARAM>(1u | (Scan << 16));
        LPARAM const UpParam = static_cast<LPARAM>(1u | (Scan << 16) | 0xc0000000u);
        bool const bDown =
            bOnlyUp || PostMessageA(g_client.window, WM_KEYDOWN, Vk, DownParam) != 0;
        bool const bUp =
            bOnlyDown || PostMessageA(g_client.window, WM_KEYUP, Vk, UpParam) != 0;
        *Note = (bDown && bUp) ? "posted" : "post failed";
        return bDown && bUp;
    }

    // The select command (PT10, o1d): the select-target command 0x1c for the object whose
    // nickname is <nickname> (its id CreateID's) or, as `#<id>`, whose id is <id>, sent through SpaceSendCommand as the contact
    // list's SelectEntry sends a row's object (HUD_ContactList's SendSelectTarget), for an
    // object no visible row lists. The note gives the id; "no controller" when the command
    // was not sent.
    bool DoSelect(std::string const& Nickname, std::string* Note)
    {
        if (Nickname.empty())
        {
            *Note = "usage: select <nickname>";
            return false;
        }
        // "#<id>" names an object by its id (a mission's spawned ship has no nickname id).
        unsigned ObjectId = 0;
        if (Nickname[0] == '#')
        {
            if (!ParseUnsigned(Nickname.substr(1), &ObjectId))
            {
                *Note = "bad id";
                return false;
            }
        }
        else
        {
            ObjectId = CreateID(Nickname.c_str());
        }
        FSpaceCommand Command = {};
        Command.Id = 0x1c;
        Command.ObjectId = ObjectId;
        Command.SubObjectId = SUBOBJ_ID_NONE;
        Command.Byte26 = 1;
        char Text[32];
        sprintf(Text, "id=%u", Command.ObjectId);
        *Note = Text;
        if (!SpaceSendCommand(&Command))
        {
            *Note = "no controller";
            return false;
        }
        return true;
    }

    // The fire command (P5.6): a "fire" record of the player's ship as it stands, a "gun"
    // record per gun (its turret joints and barrel 0 in world space), then CliShipFireWeapons
    // with no hardpoint list at the point <distance> (default 1000) ahead of the ship, as the
    // HUD camera's first frame of a held fire key does (HudCameraUpdate).
    bool DoFire(std::string const& Arg, std::string* Note)
    {
        unsigned Distance = 1000;
        if (!Arg.empty() && !ParseUnsigned(Arg, &Distance))
        {
            *Note = "bad distance";
            return false;
        }
        void* const PlayerRW = GetPlayerObjRW();
        if (PlayerRW == nullptr)
        {
            *Note = "no player ship";
            return false;
        }
        FClientEquippedObj* const Host = static_cast<FClientEquippedObj*>(
            static_cast<FClientGameobj*>(static_cast<IObjRW*>(PlayerRW)));
        CObject* const Obj = Host->Object;
        if (Obj == nullptr || (static_cast<unsigned>(Obj->ObjectClass) & 0x103u) != 0x103u)
        {
            *Note = "the player object is no equipped object";
            return false;
        }
        CEqObj* const Ship = static_cast<CEqObj*>(Obj);
        Matrix const& M = Obj->Orientation;
        Vector const Pos = Obj->WorldPosition;
        // ahead is the ship's -Z.
        Vector Aim;
        Aim.x = static_cast<float>(Pos.x - static_cast<double>(M.E[0][2]) * Distance);
        Aim.y = static_cast<float>(Pos.y - static_cast<double>(M.E[1][2]) * Distance);
        Aim.z = static_cast<float>(Pos.z - static_cast<double>(M.E[2][2]) * Distance);
        Vector const Vel = Obj->get_velocity();
        Vector const Ang = Obj->get_angular_velocity();

        float Ori9[9];
        for (int Row = 0; Row < 3; ++Row)
            for (int Col = 0; Col < 3; ++Col)
                Ori9[Row * 3 + Col] = M.E[Row][Col];
        float const Pos3[3] = {Pos.x, Pos.y, Pos.z};
        float const Vel3[3] = {Vel.x, Vel.y, Vel.z};
        float const Ang3[3] = {Ang.x, Ang.y, Ang.z};
        float const Aim3[3] = {Aim.x, Aim.y, Aim.z};
        {
            FOracleJson J;
            Head(J, "fire");
            J.Uint("ship", Host->get_id());
            J.FloatArray("pos", Pos3, 3);
            J.FloatArray("ori", Ori9, 9);
            J.FloatArray("vel", Vel3, 3);
            J.FloatArray("angvel", Ang3, 3);
            J.FloatArray("aim", Aim3, 3);
            OracleWriteRecord(kOracleEffects, J.Finish());
        }
        CEquipTraverser Walk(EquipTypeGun);
        for (CEGun* Gun = CEGun::cast(Ship->EquipManager.Traverse(Walk)); Gun != nullptr;
             Gun = CEGun::cast(Ship->EquipManager.Traverse(Walk)))
        {
            Vector const BarrelPos = Gun->GetBarrelPosWS(0);
            Vector const BarrelDir = Gun->GetBarrelDirWS(0);
            float const BarrelPos3[3] = {BarrelPos.x, BarrelPos.y, BarrelPos.z};
            float const BarrelDir3[3] = {BarrelDir.x, BarrelDir.y, BarrelDir.z};
            FOracleJson J;
            Head(J, "gun");
            J.Uint("id", Gun->GetID());
            J.Bool("active", Gun->IsActive());
            J.Float("yaw", Gun->Yaw.Current);
            J.Float("pitch", Gun->Pitch.Current);
            J.FloatArray("barrelpos", BarrelPos3, 3);
            J.FloatArray("barreldir", BarrelDir3, 3);
            OracleWriteRecord(kOracleEffects, J.Finish());
        }
        G.bScriptFires = true;
        CliShipFireWeapons(static_cast<IObjAffect*>(Host), nullptr, 0u, &Aim,
                           static_cast<int>(GetPlayerConnectionId()));
        G.bScriptFires = false;
        return true;
    }

    // Oracle instrumentation (PT94, rock): the first active drifting asteroid of a field, for
    // CliAsteroidForEach; a field after the one that had it adds nothing.
    struct FFirstRock
    {
        FCliDynamicAsteroid* Manager;
        FCliDynamicAsteroidGameobj* Rock;
        int Slot;
    };

    void FindFirstRock(FCliAsteroid* Field, void* Ctx)
    {
        FFirstRock* const Found = static_cast<FFirstRock*>(Ctx);
        if (Field == nullptr)
            return;
        for (void** It = Field->DynBegin; It != Field->DynEnd && Found->Rock == nullptr; ++It)
        {
            FCliDynamicAsteroid* const Manager = static_cast<FCliDynamicAsteroid*>(*It);
            if (Manager == nullptr || Manager->SlotPtrs == nullptr)
                continue;
            for (int Slot = 0; Slot < Manager->SlotCount && Found->Rock == nullptr; ++Slot)
            {
                FCliDynamicAsteroidGameobj* const Rock = Manager->SlotPtrs[Slot];
                if (Rock == nullptr || Rock->bActive == 0 || Rock->GetObject() == nullptr)
                    continue;
                Found->Manager = Manager;
                Found->Rock = Rock;
                Found->Slot = Slot;
            }
        }
    }

    // Oracle instrumentation (PT94, rock): the first active drifting asteroid put at rest
    // <distance> (default 80) ahead of the player's ship, and a "rock" record of it.
    bool DoRock(std::string const& Arg, std::string* Note)
    {
        unsigned Distance = 80;
        if (!Arg.empty() && !ParseUnsigned(Arg, &Distance))
        {
            *Note = "bad distance";
            return false;
        }
        IObjRW* const Player = static_cast<IObjRW*>(GetPlayerObjRW());
        CObject* const Ship =
            (Player != nullptr) ? static_cast<FClientGameobj*>(Player)->GetObject() : nullptr;
        if (Ship == nullptr)
        {
            *Note = "no player ship";
            return false;
        }
        FFirstRock Found = {nullptr, nullptr, -1};
        CliAsteroidForEach(&FindFirstRock, &Found);
        Matrix const& M = Ship->Orientation;
        Vector const Pos = Ship->WorldPosition;
        // ahead is the ship's -Z, as DoFire's aim.
        Vector At;
        At.x = static_cast<float>(Pos.x - static_cast<double>(M.E[0][2]) * Distance);
        At.y = static_cast<float>(Pos.y - static_cast<double>(M.E[1][2]) * Distance);
        At.z = static_cast<float>(Pos.z - static_cast<double>(M.E[2][2]) * Distance);
        if (Found.Rock != nullptr)
        {
            Matrix const Identity(1.0f, 0.0f, 0.0f, 0.0f, 1.0f, 0.0f, 0.0f, 0.0f, 1.0f);
            PhySys::BeamR(Found.Rock->GetObject(), At, Identity, false);
        }
        float const At3[3] = {At.x, At.y, At.z};
        FOracleJson J;
        Head(J, "rock");
        J.Uint("zone", Found.Manager != nullptr && Found.Manager->Zone != nullptr
                           ? Found.Manager->Zone->GetId()
                           : 0u);
        J.Int("slot", Found.Slot);
        J.FloatArray("at", At3, 3);
        OracleWriteRecord(kOracleEffects, J.Finish());
        return true;
    }

    // Runs one script line. Returns false for an unknown command or bad arguments.
    bool Execute(std::string const& Command, std::string const& Rest, std::string* Note)
    {
        if (Command == "wait")
        {
            unsigned Frames = 0;
            if (!ParseUnsigned(Rest, &Frames))
            {
                *Note = "bad frame count";
                return false;
            }
            G.WaitUntil = G.Frame + Frames;
            return true;
        }
        if (Command == "waitscreen")
        {
            std::string Tail;
            std::string const Kind = FirstWord(Rest, &Tail);
            std::string Frames;
            std::string const IdText = FirstWord(Tail, &Frames);
            unsigned Id = 0;
            unsigned Max = 0;
            if (LastScreenOf(Kind) == nullptr || !ParseUnsigned(IdText, &Id) ||
                !ParseUnsigned(Frames, &Max))
            {
                *Note = "usage: waitscreen client|menu|room <id> <frames>";
                return false;
            }
            G.bWaitScreen = true;
            G.WaitKind = Kind;
            G.WaitId = Id;
            G.WaitDeadline = G.Frame + Max;
            G.WaitLine = static_cast<unsigned>(G.NextLine);
            return true;
        }
        // Oracle instrumentation (D1724, waitframe)
        if (Command == "waitframe")
        {
            unsigned Frame = 0;
            if (!ParseUnsigned(Rest, &Frame))
            {
                *Note = "usage: waitframe <frame>";
                return false;
            }
            G.WaitUntil = Frame;
            return true;
        }
        // Oracle instrumentation (D1724, waitflash)
        if (Command == "waitflash")
        {
            unsigned Max = 0;
            if (!ParseUnsigned(Rest, &Max))
            {
                *Note = "usage: waitflash <frames>";
                return false;
            }
            G.bWaitFlash = true;
            G.WaitDeadline = G.Frame + Max;
            G.WaitLine = static_cast<unsigned>(G.NextLine);
            return true;
        }
        if (Command == "dump")
        {
            Dump(Rest, true, true, "script");
            return true;
        }
        if (Command == "tree")
        {
            Dump(Rest, true, false, "script");
            return true;
        }
        if (Command == "shot")
        {
            Dump(Rest, false, true, "script");
            return true;
        }
        // PT4: the last space scene's records (the camera and each object the draw looked
        // at) with neither tree nor screenshot.
        if (Command == "scene")
        {
            Dump(Rest, false, false, "script");
            return true;
        }
        if (Command == "roomview")
        {
            WriteRoomView(Rest);
            return true;
        }
        if (Command == "objview")
        {
            WriteObjView(Rest);
            return true;
        }
        if (Command == "contactview")
        {
            WriteContactView(Rest);
            return true;
        }
        if (Command == "command")
            return DoCommand(Rest, Note);
        // Oracle instrumentation (PT81): the software cursor put at a surface pixel.
        if (Command == "cursor")
        {
            std::string YText;
            std::string const XText = FirstWord(Rest, &YText);
            unsigned X = 0;
            unsigned Y = 0;
            if (!ParseUnsigned(XText, &X) || !ParseUnsigned(Trim(YText), &Y))
            {
                *Note = "usage: cursor <x> <y>";
                return false;
            }
            SetClientSoftwareCursor(static_cast<int>(X), static_cast<int>(Y));
            char Text[48];
            sprintf(Text, "cursor=%u,%u", X, Y);
            *Note = Text;
            return true;
        }
        if (Command == "key")
            return DoKey(Rest, Note);
        if (Command == "fire")
            return DoFire(Rest, Note);
        if (Command == "rock")
            return DoRock(Rest, Note);
        if (Command == "select")
            return DoSelect(Rest, Note);
        // Oracle instrumentation (PT10, destroy): the label waits for OracleDestroyPending.
        if (Command == "destroy")
        {
            if (Rest.empty())
            {
                *Note = "usage: destroy <label>";
                return false;
            }
            G.PendingDestroys.push_back(Rest);
            return true;
        }
        // Oracle instrumentation (PT10, shipview): the ship is recorded from the next frame on.
        if (Command == "shipview")
        {
            std::string::size_type const Gap = Rest.find(' ');
            std::string const IdText = Rest.substr(0, Gap);
            std::string FramesText;
            if (Gap != std::string::npos)
                FramesText = Rest.substr(Rest.find_first_not_of(' ', Gap) == std::string::npos
                                             ? Rest.size()
                                             : Rest.find_first_not_of(' ', Gap));
            unsigned Id = 0;
            unsigned Frames = 1;
            // Oracle instrumentation (PT81): "player" is the player's ship as the line runs.
            bool const bPlayer = IdText == "player";
            if (bPlayer)
                Id = GetPlayerShipId();
            if ((!bPlayer && !ParseUnsigned(IdText, &Id)) ||
                (!FramesText.empty() && !ParseUnsigned(FramesText, &Frames)))
            {
                *Note = "usage: shipview <id> [frames]";
                return false;
            }
            G.ShipViews[Id] = G.Frame + Frames;
            if (bPlayer)
            {
                char Text[32];
                sprintf(Text, "id=%u", Id);
                *Note = Text;
            }
            return true;
        }
        // Oracle instrumentation (PT10, psitrace): the next frames' simulation-unit PSIs.
        if (Command == "psitrace")
        {
            unsigned Frames = 0;
            if (!ParseUnsigned(Rest, &Frames))
            {
                *Note = "usage: psitrace <frames>";
                return false;
            }
            G.PsiFrom = G.Frame + 1;
            G.PsiUntil = G.Frame + Frames;
            GOracleSimHooks.OnSimUnitPsi = OracleSimUnitPsi;
            return true;
        }
        // Oracle instrumentation (D87, solidtrace): the next frames' phantom states and contacts.
        if (Command == "solidtrace")
        {
            unsigned Frames = 0;
            if (!ParseUnsigned(Rest, &Frames))
            {
                *Note = "usage: solidtrace <frames>";
                return false;
            }
            G.SolidFrom = G.Frame + 1;
            G.SolidUntil = G.Frame + Frames;
            GOracleSimHooks.OnSolid = OracleSolid;
            GOracleSimHooks.OnContact = OracleContact;
            return true;
        }
        // Oracle instrumentation (buzztrace): the next frames' ticks of the attack run.
        if (Command == "buzztrace")
        {
            unsigned Frames = 0;
            if (!ParseUnsigned(Rest, &Frames))
            {
                *Note = "usage: buzztrace <frames>";
                return false;
            }
            G.BuzzFrom = G.Frame + 1;
            G.BuzzUntil = G.Frame + Frames;
            GOracleSimHooks.OnBuzz = OracleBuzz;
            return true;
        }
        // Oracle instrumentation (PT48, debrisview): recorded from the next frame on.
        if (Command == "debrisview")
        {
            unsigned Frames = 1;
            if (!Rest.empty() && !ParseUnsigned(Rest, &Frames))
            {
                *Note = "usage: debrisview [frames]";
                return false;
            }
            G.DebrisViewUntil = G.Frame + Frames;
            return true;
        }
        if (Command == "click")
            return DoClick(Rest, Note);
        if (Command == "clickat")
            return DoClickAt(Rest, Note);
        if (Command == "clickchar")
            return DoClickChar(Rest, Note);
        if (Command == "charpos")
            return DoCharPos(Note);
        if (Command == "row")
            return DoRow(Rest, Note);
        if (Command == "state")
        {
            unsigned Id = 0;
            if (!ParseUnsigned(Rest, &Id))
            {
                *Note = "bad state id";
                return false;
            }
            G_PendingClientStateId = static_cast<int>(Id);
            return true;
        }
        // Oracle instrumentation (D1425, srand)
        if (Command == "srand")
        {
            unsigned Seed = 0;
            if (!ParseUnsigned(Rest, &Seed))
            {
                *Note = "usage: srand <seed>";
                return false;
            }
            srand(Seed);
            return true;
        }
        if (Command == "display") // read before the first frame, by OracleForceDisplayMode
            return true;
        if (Command == "log")
            return true;
        if (Command == "quit")
        {
            Quit("script");
            return true;
        }
        *Note = "unknown command";
        return false;
    }

    void RunScript()
    {
        while (!G.bDone)
        {
            if (G.Frame < G.WaitUntil)
                return;
            if (G.bWaitScreen)
            {
                unsigned const* const Last = LastScreenOf(G.WaitKind);
                bool const bMatch = Last != nullptr && *Last == G.WaitId;
                if (!bMatch && G.Frame < G.WaitDeadline)
                    return;
                G.bWaitScreen = false;
                FOracleJson J;
                Head(J, "waitscreen");
                J.Uint("line", G.WaitLine);
                J.Str("result", bMatch ? "matched" : "timeout");
                Session(J);
            }
            // Oracle instrumentation (D1724, waitflash): the light the frame before drew with.
            if (G.bWaitFlash)
            {
                unsigned const Flash = (G.FlashFrame + 1 == G.Frame) ? G.FlashByte : 0u;
                bool const bLit = Flash >= kOracleFlashByte;
                if (!bLit && G.Frame < G.WaitDeadline)
                    return;
                G.bWaitFlash = false;
                FOracleJson J;
                Head(J, "waitflash");
                J.Uint("line", G.WaitLine);
                J.Str("result", bLit ? "lit" : "timeout");
                J.Uint("byte", Flash);
                Session(J);
            }
            if (G.NextLine >= G.Script.size())
            {
                Quit("end of script");
                return;
            }

            std::string const Line = G.Script[G.NextLine];
            G.NextLine += 1;
            // The line's number before it runs: a click that raises a prompt runs the
            // following lines from the prompt's loop (OracleFrameTick) and moves NextLine.
            unsigned const LineNumber = static_cast<unsigned>(G.NextLine);
            std::string const Text = Trim(Line);
            if (Text.empty() || Text[0] == '#')
                continue;
            std::string Rest;
            std::string const Command = FirstWord(Text, &Rest);
            std::string Note;
            bool const bOk = Execute(Command, Rest, &Note);

            FOracleJson J;
            Head(J, "script");
            J.Uint("line", LineNumber);
            J.Str("text", Text.c_str());
            J.Bool("ok", bOk);
            if (!Note.empty())
                J.Str("note", Note.c_str());
            Session(J);
        }
    }

    // ---- start --------------------------------------------------------------------------

    void Start(char const* ScriptPath, char const* OutDir)
    {
        FILE* const ScriptFile = fopen(ScriptPath, "rt");
        if (ScriptFile == nullptr)
            Fail("cannot read the script", ScriptPath);
        char Buffer[1024];
        while (fgets(Buffer, sizeof(Buffer), ScriptFile) != nullptr)
        {
            size_t Length = strlen(Buffer);
            while (Length > 0 && (Buffer[Length - 1] == '\n' || Buffer[Length - 1] == '\r'))
                Buffer[--Length] = '\0';
            G.Script.push_back(Buffer);
        }
        fclose(ScriptFile);

        if (!CreateDirectoryA(OutDir, nullptr) && GetLastError() != ERROR_ALREADY_EXISTS)
            Fail("cannot create the output folder", OutDir);
        G.OutDir = OutDir;
        while (!G.OutDir.empty() && (G.OutDir.back() == '\\' || G.OutDir.back() == '/'))
            G.OutDir.pop_back();

        InitializeCriticalSection(&G.Lock);
        for (int Stream = 0; Stream < kOracleStreamCount; ++Stream)
        {
            std::string const Path = G.OutDir + "\\" + kStreamFiles[Stream];
            G.Files[Stream] = fopen(Path.c_str(), "wb");
            if (G.Files[Stream] == nullptr)
                Fail("cannot write", Path.c_str());
        }

        G.LastClient = ~0u;
        G.LastMenu = ~0u;
        G.LastRoom = ~0u;
        G.bActive = true;

        FOracleJson J;
        Head(J, "start");
        J.Uint("version", 1);
        J.Str("script", ScriptPath);
        J.Str("out", OutDir);
        J.Uint("lines", static_cast<unsigned>(G.Script.size()));
        J.Double("frame_seconds", kOracleFrameSeconds);
        J.Uint("seed", kOracleRandSeed);
        J.Uint("settle_frames", kOracleSettleFrames);
        Session(J);
    }

    // ---- parsed-file dumps --------------------------------------------------------------

    void Layout(FOracleJson& J)
    {
        OracleWriteRecord(kOracleLayout, J.Finish());
    }

    void PayloadFields(FOracleJson& J, FUiWidgetEntry const* Entry)
    {
        char const* const Type = Entry->TypeName != nullptr ? Entry->TypeName : "";
        void const* const Payload = Entry->Payload;
        if (Payload == nullptr)
        {
            J.Null("payload");
            return;
        }
        J.BeginObject("payload");
        if (strcmp(Type, "UIStaticText") == 0 || strcmp(Type, "UITextEdit") == 0)
        {
            FUiPayloadText const* const P = static_cast<FUiPayloadText const*>(Payload);
            J.Float("right", P->Right);
            J.Float("bottom", P->Bottom);
            J.WStr("caption", P->CaptionUtf16);
        }
        else if (strcmp(Type, "UITextMsgButton") == 0)
        {
            FUiPayloadTextMsgButton const* const P =
                static_cast<FUiPayloadTextMsgButton const*>(Payload);
            J.Float("right", P->Right);
            J.Float("bottom", P->Bottom);
            J.WStr("caption", P->CaptionUtf16);
            J.Int("extra_int", P->ExtraInt);
            J.Int("extra_id", P->ExtraId);
            J.Str("style", P->StyleName);
        }
        else if (strcmp(Type, "UIWinObject") == 0)
        {
            FUiPayloadWinObject const* const P = static_cast<FUiPayloadWinObject const*>(Payload);
            J.Float("right", P->Right);
            J.Float("bottom", P->Bottom);
            J.Str("extra_name", P->ExtraName);
            J.Float("extra_float", P->ExtraFloat);
        }
        else if (strcmp(Type, "UITable") == 0 || strcmp(Type, "UIFastTable") == 0)
        {
            FUiPayloadTable const* const P = static_cast<FUiPayloadTable const*>(Payload);
            J.Float("right", P->Right);
            J.Float("bottom", P->Bottom);
            J.Int("int5", P->Int5);
            J.Int("int6", P->Int6);
        }
        else if (strcmp(Type, "UIScroll") == 0 || strcmp(Type, "UICycle") == 0)
        {
            FUiPayloadScrollCycle const* const P =
                static_cast<FUiPayloadScrollCycle const*>(Payload);
            J.Float("right", P->Right);
            J.Float("bottom", P->Bottom);
            float const Extra[4] = {P->Extra0, P->Extra1, P->Extra2, P->Extra3};
            J.FloatArray("extra", Extra, 4);
            J.Uint("flag", P->Flag);
        }
        else
        {
            // UIListBox, UIWinDeform, UIRichTextWin, UIShipViewControl.
            FUiPayloadBounds const* const P = static_cast<FUiPayloadBounds const*>(Payload);
            J.Float("right", P->Right);
            J.Float("bottom", P->Bottom);
        }
        J.EndObject();
    }

    void KeyRowKey(FOracleJson& J, char const* Name, FKeyRowKey const& Key)
    {
        J.BeginArray(Name);
        J.Str(nullptr, KeyMapGetActionNickname(Key.NicknameId));
        J.Int(nullptr, Key.VirtualKey);
        J.Uint(nullptr, Key.Modifiers);
        J.EndArray();
    }

    void OptRows(char const* Path, char const* Section, std::vector<FPrefOption> const& Rows)
    {
        for (size_t Index = 0; Index < Rows.size(); ++Index)
        {
            FPrefOption const& Row = Rows[Index];
            FOracleJson J;
            Head(J, "opt");
            J.Str("path", RunRelativePath(Path));
            J.Str("section", Section);
            J.Uint("i", static_cast<unsigned>(Index));
            J.Int("id", Row.Id);
            J.Int("info_ids", Row.InfoIds);
            J.Int("default", Row.Default);
            J.Int("min", Row.Min);
            J.Int("max", Row.Max);
            J.Uint("slider", Row.bSlider);
            J.Uint("byte15", Row.Byte15);
            J.Uint("header", Row.bHeader);
            Layout(J);
        }
    }
}

// ---- hooks ----------------------------------------------------------------------------

bool OracleModeActive()
{
    return G.bActive;
}

void OracleParseCommandLine(FClientCommandLine const* CommandLine)
{
    for (unsigned Index = 0; Index < CommandLine->Count; ++Index)
    {
        if (_stricmp(CommandLine->Argv[Index], "+oracle") != 0)
            continue;
        if (Index + 2 >= CommandLine->Count)
            Fail("usage: +oracle <script file> <output folder>", nullptr);
        Start(CommandLine->Argv[Index + 1], CommandLine->Argv[Index + 2]);
        return;
    }
}

double OracleFrameSeconds()
{
    return kOracleFrameSeconds;
}

void OracleForceDisplayMode(DisplaySettings* Mode)
{
    if (!G.bActive)
        return;
    Mode->fullscreen = 0;
    Mode->width = kOracleWidth;
    Mode->height = kOracleHeight;
    // The script's own size: `display <width> <height>`.
    for (std::string const& Line : G.Script)
    {
        std::string Rest;
        if (FirstWord(Trim(Line), &Rest) != "display")
            continue;
        std::string HeightText;
        unsigned Width = 0;
        unsigned Height = 0;
        if (!ParseUnsigned(FirstWord(Rest, &HeightText), &Width) ||
            !ParseUnsigned(HeightText, &Height))
            Fail("usage: display <width> <height>", nullptr);
        Mode->width = static_cast<int>(Width);
        Mode->height = static_cast<int>(Height);
        break;
    }
    Mode->color_bpp = kOracleColorBits;
    FOracleJson J;
    Head(J, "display");
    J.Int("width", Mode->width);
    J.Int("height", Mode->height);
    J.Int("color_bits", Mode->color_bpp);
    J.Int("fullscreen", Mode->fullscreen);
    Session(J);
}

namespace
{
    // ---- rand.jsonl (P5.3, divergence D1421) ---------------------------------------------
    // Every rand() the main thread makes, logged after the CRT's own rand returns: the frame,
    // the draw's number, its value and the caller (its module, the return address's RVA, and
    // the function DbgHelp names when the module's PDB is found). The hook only forwards: it
    // draws nothing itself and changes no order. It is installed when the seed is set: each
    // loaded module's import of rand points at the hook, and so does the CRT's export, which
    // the DLLs loaded later (Server.dll and its kin) bind to.

    typedef int(__cdecl* FRand)();
    FRand G_RealRand = nullptr;
    DWORD G_RandThread = 0;
    unsigned G_RandCount = 0;

    typedef DWORD(WINAPI* FSymSetOptions)(DWORD);
    typedef BOOL(WINAPI* FSymInitialize)(HANDLE, PCSTR, BOOL);
    typedef BOOL(WINAPI* FSymFromAddr)(HANDLE, DWORD64, PDWORD64, void*);
    FSymFromAddr G_SymFromAddr = nullptr;
    std::map<void*, std::pair<std::string, unsigned>> G_RandCallers;

    // The SYMBOL_INFO head DbgHelp fills (dbghelp.h's layout), with room for the name.
    struct FOracleSymbol
    {
        ULONG SizeOfStruct;
        ULONG TypeIndex;
        ULONG64 Reserved[2];
        ULONG Index;
        ULONG Size;
        ULONG64 ModBase;
        ULONG Flags;
        ULONG64 Value;
        ULONG64 Address;
        ULONG Register;
        ULONG Scope;
        ULONG Tag;
        ULONG NameLen;
        ULONG MaxNameLen;
        CHAR Name[512];
    };

    void OracleRandSymbols()
    {
        HMODULE const DbgHelp = LoadLibraryA("dbghelp.dll");
        if (DbgHelp == nullptr)
            return;
        FSymSetOptions const SetOptions =
            reinterpret_cast<FSymSetOptions>(GetProcAddress(DbgHelp, "SymSetOptions"));
        FSymInitialize const Initialize =
            reinterpret_cast<FSymInitialize>(GetProcAddress(DbgHelp, "SymInitialize"));
        FSymFromAddr const FromAddr =
            reinterpret_cast<FSymFromAddr>(GetProcAddress(DbgHelp, "SymFromAddr"));
        if (SetOptions == nullptr || Initialize == nullptr || FromAddr == nullptr)
            return;
        // SYMOPT_UNDNAME | SYMOPT_DEFERRED_LOADS
        SetOptions(0x00000002 | 0x00000004);
        if (Initialize(GetCurrentProcess(), nullptr, TRUE))
            G_SymFromAddr = FromAddr;
    }

    // The caller's function and the return address's offset in it; "" and 0 when unknown.
    std::pair<std::string, unsigned> const& OracleRandCaller(void* Caller)
    {
        std::map<void*, std::pair<std::string, unsigned>>::iterator const Found =
            G_RandCallers.find(Caller);
        if (Found != G_RandCallers.end())
            return Found->second;
        std::pair<std::string, unsigned> Name("", 0u);
        if (G_SymFromAddr != nullptr)
        {
            FOracleSymbol Symbol;
            memset(&Symbol, 0, sizeof(Symbol));
            Symbol.SizeOfStruct = 88; // sizeof(SYMBOL_INFO) without the name's tail
            Symbol.MaxNameLen = sizeof(Symbol.Name);
            DWORD64 Offset = 0;
            if (G_SymFromAddr(GetCurrentProcess(), reinterpret_cast<DWORD64>(Caller), &Offset,
                              &Symbol))
            {
                Name.first.assign(Symbol.Name);
                Name.second = static_cast<unsigned>(Offset);
            }
        }
        return G_RandCallers.insert(std::make_pair(Caller, Name)).first->second;
    }

    void OracleRandRecord(void* Caller, int Value)
    {
        G_RandCount += 1;
        HMODULE Module = nullptr;
        GetModuleHandleExA(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS |
                               GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
                           static_cast<LPCSTR>(Caller), &Module);
        char Path[MAX_PATH] = "";
        if (Module != nullptr)
            GetModuleFileNameA(Module, Path, MAX_PATH);
        char const* Base = strrchr(Path, '\\');
        Base = Base != nullptr ? Base + 1 : Path;
        std::pair<std::string, unsigned> const& Function = OracleRandCaller(Caller);
        FOracleJson J;
        Head(J, "rand");
        J.Uint("i", G_RandCount);
        J.Int("v", Value);
        J.Str("mod", Base);
        J.Uint("rva", static_cast<unsigned>(reinterpret_cast<UINT_PTR>(Caller) -
                                            reinterpret_cast<UINT_PTR>(Module)));
        J.Str("fn", Function.first.c_str());
        J.Uint("off", Function.second);
        OracleWriteRecord(kOracleRand, J.Finish());
    }

    int __cdecl OracleRand()
    {
        int const Value = G_RealRand();
        if (GetCurrentThreadId() == G_RandThread)
            OracleRandRecord(_ReturnAddress(), Value);
        return Value;
    }

    // Each import slot of a loaded module that holds the CRT's rand gets the hook.
    void OracleRandPatchImports(HMODULE Module)
    {
        unsigned char* const Image = reinterpret_cast<unsigned char*>(Module);
        IMAGE_DOS_HEADER const* const Dos = reinterpret_cast<IMAGE_DOS_HEADER const*>(Image);
        if (Dos->e_magic != IMAGE_DOS_SIGNATURE)
            return;
        IMAGE_NT_HEADERS const* const Nt =
            reinterpret_cast<IMAGE_NT_HEADERS const*>(Image + Dos->e_lfanew);
        IMAGE_DATA_DIRECTORY const& Dir =
            Nt->OptionalHeader.DataDirectory[IMAGE_DIRECTORY_ENTRY_IMPORT];
        if (Dir.VirtualAddress == 0)
            return;
        IMAGE_IMPORT_DESCRIPTOR const* Desc =
            reinterpret_cast<IMAGE_IMPORT_DESCRIPTOR const*>(Image + Dir.VirtualAddress);
        for (; Desc->Name != 0; ++Desc)
        {
            IMAGE_THUNK_DATA* Thunk =
                reinterpret_cast<IMAGE_THUNK_DATA*>(Image + Desc->FirstThunk);
            for (; Thunk->u1.Function != 0; ++Thunk)
            {
                if (Thunk->u1.Function != reinterpret_cast<UINT_PTR>(G_RealRand))
                    continue;
                DWORD Old = 0;
                if (VirtualProtect(&Thunk->u1.Function, sizeof(Thunk->u1.Function),
                                   PAGE_READWRITE, &Old))
                {
                    Thunk->u1.Function = reinterpret_cast<UINT_PTR>(&OracleRand);
                    VirtualProtect(&Thunk->u1.Function, sizeof(Thunk->u1.Function), Old, &Old);
                }
            }
        }
    }

    // The CRT's export of rand points at the hook, so modules bound later get it.
    void OracleRandPatchExport()
    {
        HMODULE Crt = nullptr;
        if (!GetModuleHandleExA(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS |
                                    GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
                                reinterpret_cast<LPCSTR>(G_RealRand), &Crt))
            return;
        unsigned char* const Image = reinterpret_cast<unsigned char*>(Crt);
        IMAGE_DOS_HEADER const* const Dos = reinterpret_cast<IMAGE_DOS_HEADER const*>(Image);
        IMAGE_NT_HEADERS const* const Nt =
            reinterpret_cast<IMAGE_NT_HEADERS const*>(Image + Dos->e_lfanew);
        IMAGE_DATA_DIRECTORY const& Dir =
            Nt->OptionalHeader.DataDirectory[IMAGE_DIRECTORY_ENTRY_EXPORT];
        if (Dir.VirtualAddress == 0)
            return;
        IMAGE_EXPORT_DIRECTORY const* const Exports =
            reinterpret_cast<IMAGE_EXPORT_DIRECTORY const*>(Image + Dir.VirtualAddress);
        DWORD* const Functions = reinterpret_cast<DWORD*>(Image + Exports->AddressOfFunctions);
        DWORD const Target = static_cast<DWORD>(reinterpret_cast<UINT_PTR>(G_RealRand) -
                                                reinterpret_cast<UINT_PTR>(Image));
        // Win32: the hook's RVA from the CRT's base wraps modulo 2^32, as the loader adds it.
        DWORD const Hook = static_cast<DWORD>(reinterpret_cast<UINT_PTR>(&OracleRand) -
                                              reinterpret_cast<UINT_PTR>(Image));
        for (DWORD Index = 0; Index < Exports->NumberOfFunctions; ++Index)
        {
            if (Functions[Index] != Target)
                continue;
            DWORD Old = 0;
            if (VirtualProtect(&Functions[Index], sizeof(DWORD), PAGE_READWRITE, &Old))
            {
                Functions[Index] = Hook;
                VirtualProtect(&Functions[Index], sizeof(DWORD), Old, &Old);
            }
        }
    }

    void OracleRandInstall()
    {
        if (G_RealRand != nullptr)
            return;
        // &rand is the CRT's own function under /MD (the import slot's value).
        G_RealRand = &rand;
        G_RandThread = GetCurrentThreadId();
        OracleRandSymbols();
        HANDLE const Snapshot =
            CreateToolhelp32Snapshot(TH32CS_SNAPMODULE, GetCurrentProcessId());
        if (Snapshot != INVALID_HANDLE_VALUE)
        {
            MODULEENTRY32 Entry;
            Entry.dwSize = sizeof(Entry);
            for (BOOL More = Module32First(Snapshot, &Entry); More;
                 More = Module32Next(Snapshot, &Entry))
                OracleRandPatchImports(Entry.hModule);
            CloseHandle(Snapshot);
        }
        OracleRandPatchExport();
    }
}

namespace
{
    // Oracle instrumentation (o1d's lane exit at f2893, record-only): the server's
    // Ship::slot_60 (a request's cancel), go_tradelane and stop_tradelane as they begin, which
    // Server.dll reports through GOracleSimHooks.OnAffect (slots 24, 25 and 26,
    // include/oracle_sim_hooks.h): one "affect" record each into layout.jsonl with the frame,
    // the object's id, the slot, the int argument and the values as passed (the ids as float
    // bit patterns), or null. The other slots are not written.
    void __cdecl OracleOnAffect(unsigned int ObjectId, int Slot, int IntArg, float const* Values,
                                int Count)
    {
        if (Slot != OracleSimAffectCancelRequest && Slot != OracleSimAffectGoTradeLane &&
            Slot != OracleSimAffectStopTradeLane)
            return;
        FOracleJson J;
        J.Uint("frame", OracleFrameNumber());
        J.Str("rec", "affect");
        J.Uint("id", ObjectId);
        J.Int("slot", Slot);
        J.Int("i", IntArg);
        if (Values != nullptr)
            J.FloatArray("v", Values, static_cast<unsigned>(Count));
        else
            J.Null("v");
        OracleWriteRecord(kOracleLayout, J.Finish());
    }
}

void OracleSeedRandom()
{
    if (!G.bActive)
        return;
    srand(kOracleRandSeed);
    OracleRandInstall();
    // The in-process server on the oracle's clock (Phase 5, design/adr/0009-game-client.md
    // question 3): the scenario oracle's hooks in Common.dll (include/oracle_sim_hooks.h),
    // which only Oracle.exe sim set until now. Under them IServerImpl::ElapseTime adds the
    // fixed frame to the server time instead of the real clock's delta, IServerImpl::Startup
    // seeds rand() from StartupSeed instead of timeGetTime() (twice, as for the harness), and
    // the server's damage times read ClockSeconds (server_gameobject.cpp). The hooks' callbacks
    // stay null but OnAffect's, which only writes records (OracleOnAffect). OracleFrameTick
    // advances ClockSeconds.
    GOracleSimHooks.bFixedClock = true;
    GOracleSimHooks.OnAffect = OracleOnAffect;
    GOracleSimHooks.StartupSeed = kOracleRandSeed;
    GOracleSimHooks.FrameSeconds = kOracleFrameSeconds;
    GOracleSimHooks.ClockSeconds = kOracleServerClockStart;
    FOracleJson J;
    Head(J, "seed");
    J.Uint("seed", kOracleRandSeed);
    J.Uint("server_seed", GOracleSimHooks.StartupSeed);
    J.Double("server_clock", GOracleSimHooks.ClockSeconds);
    Session(J);
}

namespace
{
    // The in-process server's clock (g_ElapsedTimeAccum + GServerTimeBase) through Server.dll's
    // export `int pub::GetRwTime(double&)`, found by name so the client needs no import of it;
    // nothing before Server.dll is loaded.
    void OracleServerClock()
    {
        typedef int(__cdecl * FGetRwTime)(double&);
        HMODULE const Server = GetModuleHandleA("Server.dll");
        if (Server == nullptr)
            return;
        FGetRwTime const GetRwTime =
            reinterpret_cast<FGetRwTime>(GetProcAddress(Server, "?GetRwTime@pub@@YAHAAN@Z"));
        if (GetRwTime == nullptr)
            return;
        double Seconds = 0.0;
        GetRwTime(Seconds);
        FOracleJson J;
        Head(J, "clock");
        J.Double("t", Seconds);
        OracleWriteRecord(kOracleServer, J.Finish());
    }

    // The live mission trace (Gate G5.1's run o1, the owner's M01A launch, 2026-12-04): once
    // Content.dll is loaded in-process, its export OracleMissionTraceLive, found by name so the
    // client needs no import of it, writes every mission script's trigger records to
    // <out>\mission.jsonl with the frame this counter holds. Asked once; a session `mtrace` record
    // says whether it took.
    void OracleMissionTrace()
    {
        if (G.bMissionTrace)
            return;
        HMODULE const Content = GetModuleHandleA("Content.dll");
        if (Content == nullptr)
            return;
        G.bMissionTrace = true;
        typedef int(__cdecl * FTraceLive)(char const*, unsigned int const volatile*);
        FTraceLive const TraceLive =
            reinterpret_cast<FTraceLive>(GetProcAddress(Content, "OracleMissionTraceLive"));
        int Result = -2;
        if (TraceLive != nullptr)
        {
            std::string const Path = G.OutDir + "\\mission.jsonl";
            Result = TraceLive(Path.c_str(), &G.Frame);
        }
        FOracleJson J;
        Head(J, "mtrace");
        J.Int("result", Result);
        Session(J);
    }

    // Oracle instrumentation (PT10, destroy): the labels the `destroy` lines queued, each handed to
    // Content.dll's export OracleDestroyMissionLabel (found by name, as OracleMissionTrace finds
    // its export, so the client needs no import of it), then a session `destroy` record of the
    // label and the number it destroyed; -2 without Content.dll or the export.
    void OracleDestroyPending()
    {
        if (G.PendingDestroys.empty())
            return;
        std::vector<std::string> Labels;
        Labels.swap(G.PendingDestroys);
        typedef int(__cdecl * FDestroyLabel)(char const*);
        HMODULE const Content = GetModuleHandleA("Content.dll");
        FDestroyLabel const DestroyLabel =
            Content == nullptr
                ? nullptr
                : reinterpret_cast<FDestroyLabel>(GetProcAddress(Content, "OracleDestroyMissionLabel"));
        for (size_t Index = 0; Index < Labels.size(); ++Index)
        {
            int const Count = DestroyLabel != nullptr ? DestroyLabel(Labels[Index].c_str()) : -2;
            FOracleJson J;
            Head(J, "destroy");
            J.Str("label", Labels[Index].c_str());
            J.Int("count", Count);
            Session(J);
        }
    }

    // The player engine's cruise state as a frame begins, when it changed (P5.7, D2008):
    // whether the cruise is on (CEEngine +0x54) and the charge time so far (+0x50), the
    // fields HUD_CruiseProgress reads. Nothing without the player's ship or its engine.
    void OracleCruise()
    {
        static int LastActive = -1;
        static float LastElapsed = 0.0f;
        IObjRW* const Player = static_cast<IObjRW*>(GetPlayerObjRW());
        if (Player == nullptr)
            return;
        CObject* const Object = const_cast<CObject*>(Player->cobject());
        if (Object == nullptr || (static_cast<unsigned>(Object->ObjectClass) & 0x503u) != 0x503u)
            return;
        CEEngine* const Engine =
            CEEngine::cast(static_cast<CEqObj*>(Object)->EquipManager.FindFirst(0x20000));
        if (Engine == nullptr)
            return;
        int const Active = Engine->bCruiseActive != 0 ? 1 : 0;
        float const Elapsed = Engine->CruiseChargeTimeElapsed;
        if (Active == LastActive && memcmp(&Elapsed, &LastElapsed, sizeof(Elapsed)) == 0)
            return;
        LastActive = Active;
        LastElapsed = Elapsed;
        FOracleJson J;
        Head(J, "cruise");
        J.Bool("active", Active != 0);
        J.Float("elapsed", Elapsed);
        OracleWriteRecord(kOracleServer, J.Finish());
    }

    // The player ship's behaviour manager as a frame begins, when it changed (P5.7, D2008's
    // tick phase): the current behaviour (+0xC0), BehaviorTimerA (+0xD0), BehaviorTimerB
    // (+0xD4) and BehaviorDirty (+0xD8). Nothing without the player's ship or its manager.
    void OracleBehavior()
    {
        static bool bLogged = false;
        static int LastBehavior = 0;
        static float LastTimers[2] = {};
        static int LastDirty = 0;
        IObjRW* const Player = static_cast<IObjRW*>(GetPlayerObjRW());
        if (Player == nullptr)
            return;
        CObject* const Object = const_cast<CObject*>(Player->cobject());
        if (Object == nullptr || (static_cast<unsigned>(Object->ObjectClass) & 0x503u) != 0x503u)
            return;
        IBehaviorManager const* const Manager = static_cast<CEqObj*>(Object)->get_behavior_interface();
        if (Manager == nullptr)
            return;
        float const Timers[2] = {Manager->BehaviorTimerA, Manager->BehaviorTimerB};
        int const Dirty = Manager->BehaviorDirty != 0 ? 1 : 0;
        if (bLogged && Manager->CurrentBehaviorIndex == LastBehavior &&
            memcmp(Timers, LastTimers, sizeof(Timers)) == 0 && Dirty == LastDirty)
            return;
        bLogged = true;
        LastBehavior = Manager->CurrentBehaviorIndex;
        memcpy(LastTimers, Timers, sizeof(Timers));
        LastDirty = Dirty;
        FOracleJson J;
        Head(J, "behavior");
        J.Int("index", LastBehavior);
        J.Float("timer_a", Timers[0]);
        J.Float("timer_b", Timers[1]);
        J.Bool("dirty", Dirty != 0);
        OracleWriteRecord(kOracleServer, J.Finish());
    }

    // Every ship's behaviour manager as a frame begins (PT31: which behaviour, directive and
    // thrusters the NPCs fly with), one "ai" record per ship of the client's ship bucket (1)
    // with a manager, in id order, into ai.jsonl: every 15 frames, and in between when the
    // behaviour, the state graph, the directive, the in-sights target, the thrust manager's
    // flags or the thrusters changed. The fields are OracleAiReadManager's (`ai_in`'s names),
    // the thrusters whether any thruster is active, the ship's throttle (CShip +0x29c), its
    // position, get_velocity and get_target's id (0 for none).
    void OracleAi()
    {
        struct FKey
        {
            int Behavior;
            int StateGraph;
            unsigned int Directive[3];
            unsigned int InSights;
            int Thrust;
            int Thrusters;
        };
        struct FRow
        {
            unsigned int Id;
            FKey Key;
            float Timers[3];
            float Throttle;
            float Position[3];
            float Velocity[3];
            unsigned int Target;
        };
        static std::map<unsigned int, FKey> Last;
        static FOracleAiManager M;
        bool const bPeriodic = (G.Frame % 15u) == 0u;
        std::vector<FRow> Rows;
        int const Kind = 1;
        for (FClientGameobj* Go = ClientObjDb_GetKindHead(&Kind); Go != nullptr; Go = Go->ListNext)
        {
            CObject* const Object = Go->GetObject();
            if (Object == nullptr || (static_cast<unsigned>(Object->ObjectClass) & 0x503u) != 0x503u)
                continue;
            CShip* const Ship = static_cast<CShip*>(Object);
            IBehaviorManager const* const Manager = Ship->get_behavior_interface();
            if (Manager == nullptr || !OracleAiReadManager(Manager, M))
                continue;
            FRow Row = {};
            Row.Id = Go->get_id();
            Row.Key.Behavior = M.BehaviorIndex;
            Row.Key.StateGraph = M.StateGraphId;
            memcpy(Row.Key.Directive, M.Directive, sizeof(Row.Key.Directive));
            Row.Key.InSights = M.InSightsTargetId;
            Row.Key.Thrust = M.ThrustFlags;
            CEquipTraverser Walk(EquipTypeThruster);
            for (CEquip* Thruster = Ship->EquipManager.Traverse(Walk); Thruster != nullptr;
                 Thruster = Ship->EquipManager.Traverse(Walk))
            {
                if (Thruster->IsActive())
                {
                    Row.Key.Thrusters = 1;
                    break;
                }
            }
            Row.Timers[0] = M.TimerA;
            Row.Timers[1] = M.TimerB;
            Row.Timers[2] = M.TimerC;
            Row.Throttle = Ship->Throttle;
            Vector const& Position = Ship->get_position();
            Vector const Velocity = Ship->get_velocity();
            Row.Position[0] = Position.x;
            Row.Position[1] = Position.y;
            Row.Position[2] = Position.z;
            Row.Velocity[0] = Velocity.x;
            Row.Velocity[1] = Velocity.y;
            Row.Velocity[2] = Velocity.z;
            IObjRW const* const Target = Ship->get_target();
            Row.Target = Target != nullptr ? Target->get_id() : 0u;
            Rows.push_back(Row);
        }
        std::sort(Rows.begin(), Rows.end(),
                  [](FRow const& A, FRow const& B) { return A.Id < B.Id; });
        for (FRow const& Row : Rows)
        {
            std::map<unsigned int, FKey>::iterator const It = Last.find(Row.Id);
            bool const bChanged = It == Last.end() || memcmp(&It->second, &Row.Key, sizeof(FKey)) != 0;
            if (!bChanged && !bPeriodic)
                continue;
            Last[Row.Id] = Row.Key;
            FOracleJson J;
            Head(J, "ai");
            J.Uint("id", Row.Id);
            J.Int("behavior", Row.Key.Behavior);
            J.Int("state_graph", Row.Key.StateGraph);
            J.BeginArray("directive");
            for (unsigned int Word : Row.Key.Directive)
                J.Uint(nullptr, Word);
            J.EndArray();
            J.Uint("in_sights", Row.Key.InSights);
            J.Int("thrust", Row.Key.Thrust);
            J.Bool("thrusters", Row.Key.Thrusters != 0);
            J.Float("throttle", Row.Throttle);
            J.FloatArray("timers", Row.Timers, 3);
            J.FloatArray("pos", Row.Position, 3);
            J.FloatArray("vel", Row.Velocity, 3);
            J.Uint("target", Row.Target);
            OracleWriteRecord(kOracleAi, J.Finish());
        }
    }

    // Oracle instrumentation (PT10, shipview): as a frame begins, after the ai records, one
    // "shipview" record per watched ship of the client's ship bucket (1), in id order, into
    // ai.jsonl: get_position, get_orientation (row order), get_velocity, the body's
    // object-space angular velocity (PhySys::GetAngularVelocityOS, zero without a body), and
    // what the ship was last told: get_throttle, get_axis_throttle, get_nudge_vec,
    // get_strafe_dir and get_thrust_power. A watch past its last frame is dropped.
    void OracleShipViews()
    {
        if (G.ShipViews.empty())
            return;
        int const Kind = 1;
        for (std::map<unsigned, unsigned>::iterator It = G.ShipViews.begin(); It != G.ShipViews.end();)
        {
            if (G.Frame > It->second)
            {
                It = G.ShipViews.erase(It);
                continue;
            }
            unsigned const Id = It->first;
            ++It;
            for (FClientGameobj* Go = ClientObjDb_GetKindHead(&Kind); Go != nullptr; Go = Go->ListNext)
            {
                if (Go->get_id() != Id)
                    continue;
                CObject* const Object = Go->GetObject();
                if (Object == nullptr || (static_cast<unsigned>(Object->ObjectClass) & 0x503u) != 0x503u)
                    break;
                CShip* const Ship = static_cast<CShip*>(Object);
                Vector const Velocity = Ship->get_velocity();
                Vector const Angular = Ship->BodyPtr != nullptr ? PhySys::GetAngularVelocityOS(Ship)
                                                               : Vector{0.0f, 0.0f, 0.0f};
                Vector const Nudge = Ship->get_nudge_vec();
                FOracleJson J;
                Head(J, "shipview");
                J.Uint("id", Id);
                J.FloatArray("pos", &Ship->get_position().x, 3);
                J.FloatArray("orient", &Ship->get_orientation().E[0][0], 9);
                J.FloatArray("vel", &Velocity.x, 3);
                J.FloatArray("angvel_os", &Angular.x, 3);
                J.Float("throttle", Ship->get_throttle());
                J.FloatArray("axis_throttle", &Ship->get_axis_throttle().x, 3);
                J.FloatArray("nudge", &Nudge.x, 3);
                J.Int("strafe", static_cast<int>(Ship->get_strafe_dir()));
                J.Float("thrust_power", Ship->get_thrust_power());
                // The body's core: the low byte of its movement state (2 and up damps 0.1
                // harder, IVP_Core::damp_velocities), and its environment's movement-check
                // countdown and IVP_FastRandomFloat's seed (-1 and 0 without a core).
                IVP_Core* const Core = OracleSimCoreOf(Ship);
                FOracleSimCore CoreIn = {};
                FOracleSimEnv EnvIn = {};
                bool const bCore = OracleSimReadCore(Core, CoreIn);
                OracleSimReadEnv(OracleSimEnvOfCore(Core), EnvIn);
                J.Int("movement", bCore ? static_cast<int>(static_cast<signed char>(CoreIn.MovementState & 0xffu)) : -1);
                J.Int("movement_check", bCore ? EnvIn.MovementCheck : -1);
                J.Uint("ivp_seed", bCore ? EnvIn.IvpSeed : 0u);
                OracleWriteRecord(kOracleAi, J.Finish());
                break;
            }
        }
    }

    // Oracle instrumentation (PT48, debrisview): as a frame begins, after the shipview records,
    // one "debrisview" record per object of ObjDB kind 10 in link order, into ai.jsonl: its
    // engine instance (get_index) and that instance's position, the object's get_position,
    // get_orientation (row order) and get_velocity, and its body's damping (the core's
    // SpeedDamp and RotSpeedDamp, -1 without a body).
    // Oracle instrumentation (PT10, psitrace): IVP_Simulation_Unit_Process_One_Psi_Step's
    // OnSimUnitPsi. Phase 0 keeps the unit's core objects (the unit is only an identity at
    // phase 1); phase 1 writes one "psiunit" record into ai.jsonl: its number in the frame,
    // the objects' ids, whether the movement check came to the unit, the first core's movement
    // byte (signed) and whether it is asleep (8 and up), then the environment's countdown and
    // IVP_FastRandomFloat's seed after the unit.
    std::vector<CObject*> GPsiObjects;
    void __cdecl OracleSimUnitPsi(IVP_Environment* Environment, IVP_Simulation_Unit* Unit,
                                  int Phase, bool bMovementCheck)
    {
        if (G.PsiUntil == 0 || G.Frame < G.PsiFrom || G.Frame > G.PsiUntil)
            return;
        if (Phase == 0)
        {
            GPsiObjects.clear();
            int const Count = OracleSimUnitCoreCount(Unit);
            for (int I = 0; I < Count; ++I)
            {
                CObject* const Obj = OracleSimUnitCoreObject(Unit, I);
                if (Obj != nullptr)
                    GPsiObjects.push_back(Obj);
            }
            return;
        }
        if (G.PsiNFrame != G.Frame)
        {
            G.PsiNFrame = G.Frame;
            G.PsiN = 0;
        }
        FOracleSimEnv EnvIn = {};
        OracleSimReadEnv(Environment, EnvIn);
        int Movement = -1;
        FOracleSimCore CoreIn = {};
        bool bCore = false;
        if (!GPsiObjects.empty())
        {
            bCore = OracleSimReadCore(OracleSimCoreOf(GPsiObjects[0]), CoreIn);
            if (bCore)
                Movement = static_cast<signed char>(CoreIn.MovementState & 0xffu);
        }
        FOracleJson J;
        Head(J, "psiunit");
        J.Uint("n", G.PsiN++);
        J.BeginArray("ids");
        for (CObject* const Obj : GPsiObjects)
            J.Uint(nullptr, static_cast<CSimple*>(Obj)->Id);
        J.EndArray();
        J.Bool("check", bMovementCheck);
        J.Int("movement", Movement);
        J.Bool("slept", Movement >= 8);
        J.Int("count", EnvIn.MovementCheck);
        J.Uint("seed", EnvIn.IvpSeed);
        // The core's times of last motion and last long motion, the environment's time and
        // the core's position, then the first object's class (a non-CSimple object's id above
        // is not its id).
        J.FloatArray("tlm", CoreIn.TimeOfLastMotion, 2);
        J.FloatArray("tllm", CoreIn.TimeOfLastLongMotion, 2);
        J.FloatArray("now", EnvIn.Time, 2);
        J.FloatArray("pos", CoreIn.Pos, 3);
        J.Int("class", GPsiObjects.empty() ? -1 : static_cast<int>(GPsiObjects[0]->ObjectClass));
        OracleWriteRecord(kOracleAi, J.Finish());
    }

    // Oracle instrumentation (D87, solidtrace): one object of a solid or contact record, its
    // fields named with Prefix: its class (ObjectClass; an id is one of a CSimple only), its id
    // and its archetype's nickname id, 0 without them.
    void SolidObject(FOracleJson& J, char const* Prefix, CObject const* Obj)
    {
        std::string const P = Prefix;
        int const Class = Obj != nullptr ? static_cast<int>(Obj->ObjectClass) : -1;
        bool const bSimple = Obj != nullptr && (Class & CObject::ClassSimple) == CObject::ClassSimple;
        J.Int((P + "class").c_str(), Class);
        J.Uint((P + "id").c_str(), bSimple ? static_cast<CSimple const*>(Obj)->Id : 0u);
        J.Uint((P + "arch").c_str(),
               Obj != nullptr && Obj->Archetype != nullptr ? Obj->Archetype->get_id() : 0u);
    }

    // Oracle instrumentation (D87, solidtrace): PhyCollisionStateManager's OnSolid, one "solid"
    // record into ai.jsonl as it happens.
    void __cdecl OracleSolid(FOracleSimSolid const& Solid)
    {
        if (G.SolidUntil == 0 || G.Frame < G.SolidFrom || G.Frame > G.SolidUntil)
            return;
        static char const* const kWhat[] = {"enable", "disable", "wait", "convert", "enter", "leave"};
        FOracleJson J;
        Head(J, "solid");
        J.Str("what", kWhat[Solid.What]);
        SolidObject(J, "", Solid.Object);
        J.Int("count", Solid.Count);
        J.Bool("phantom", Solid.bPhantom);
        J.Bool("phantom_physics", Solid.bPhantomPhysics);
        J.Int("convex", Solid.Convex);
        if (Solid.What == OracleSimSolidEnter || Solid.What == OracleSimSolidLeave)
        {
            SolidObject(J, "o", Solid.Other);
            J.Int("oconvex", Solid.OtherConvex);
            J.Int("recursive", Solid.Recursive);
        }
        J.FloatArray("pos", &Solid.Object->get_position().x, 3);
        OracleWriteRecord(kOracleAi, J.Finish());
    }

    // Oracle instrumentation (D87, solidtrace): PhysicalSystem::event_pre_collision's OnContact,
    // one "contact" record into ai.jsonl per contact it reports to the game.
    void __cdecl OracleContact(CObject const* ObjectA, CObject const* ObjectB, unsigned int PartIdA,
                               unsigned int PartIdB, Vector const& Point, Vector const& Normal,
                               Vector const& RelativeVelocity)
    {
        if (G.SolidUntil == 0 || G.Frame < G.SolidFrom || G.Frame > G.SolidUntil)
            return;
        FOracleJson J;
        Head(J, "contact");
        SolidObject(J, "a", ObjectA);
        J.Uint("apart", PartIdA);
        SolidObject(J, "b", ObjectB);
        J.Uint("bpart", PartIdB);
        J.FloatArray("point", &Point.x, 3);
        J.FloatArray("normal", &Normal.x, 3);
        J.FloatArray("vel", &RelativeVelocity.x, 3);
        OracleWriteRecord(kOracleAi, J.Finish());
    }

    // Oracle instrumentation (buzztrace): BuzzBehavior::Update's OnBuzz, one "buzz" record
    // into ai.jsonl per tick with a target.
    void __cdecl OracleBuzz(FOracleSimBuzz const& Buzz)
    {
        if (G.BuzzUntil == 0 || G.Frame < G.BuzzFrom || G.Frame > G.BuzzUntil)
            return;
        FOracleSimBehavior Manager = {};
        OracleSimReadBehavior(Buzz.Manager, Manager);
        FOracleJson J;
        Head(J, "buzz");
        J.Uint("id", Manager.ObjectId);
        J.Uint("target", Buzz.TargetId);
        J.Str("graph", Manager.StateGraphName != nullptr ? Manager.StateGraphName : "");
        J.Float("dt", Buzz.Dt);
        J.Int("from", Buzz.StateIn);
        J.Int("state", Buzz.State);
        J.Int("style", Buzz.Style);
        J.Int("pass_style", Buzz.PassStyle);
        J.Int("result", Buzz.Result);
        J.Bool("fast", Buzz.bFast);
        J.Float("turn_distance", Buzz.TurnDistance);
        J.Float("pass_distance", Buzz.PassDistance);
        J.Float("away", Buzz.Away);
        J.Float("distance", Buzz.Distance);
        J.Float("angle", Buzz.Angle);
        J.FloatArray("own", Buzz.OwnPos, 3);
        J.Float("own_radius", Buzz.OwnRadius);
        J.FloatArray("other", Buzz.TargetPos, 3);
        J.Float("other_radius", Buzz.TargetRadius);
        J.FloatArray("own_at", Buzz.OwnAt, 3);
        J.FloatArray("other_at", Buzz.TargetAt, 3);
        J.FloatArray("head", Buzz.Head, 24);
        J.Bool("own_cached", Buzz.bOwnCached);
        J.Bool("other_cached", Buzz.bTargetCached);
        OracleWriteRecord(kOracleAi, J.Finish());
    }

    void OracleDebrisViews()
    {
        if (G.DebrisViewUntil == 0 || G.Frame > G.DebrisViewUntil)
            return;
        int const Kind = 10;
        for (FClientGameobj* Go = ClientObjDb_GetKindHead(&Kind); Go != nullptr; Go = Go->ListNext)
        {
            CObject* const Obj = Go->GetObject();
            if (Obj == nullptr)
                continue;
            long const Inst = Go->get_index();
            Vector const Velocity = Obj->get_velocity();
            FOracleSimCore CoreIn = {};
            bool const bCore = OracleSimReadCore(OracleSimCoreOf(Obj), CoreIn);
            float const Damp[4] = {bCore ? CoreIn.SpeedDamp : -1.0f, bCore ? CoreIn.RotSpeedDamp[0] : -1.0f,
                                   bCore ? CoreIn.RotSpeedDamp[1] : -1.0f, bCore ? CoreIn.RotSpeedDamp[2] : -1.0f};
            FOracleJson J;
            Head(J, "debrisview");
            J.Int("inst", static_cast<int>(Inst));
            if (Inst != -1)
                J.FloatArray("ipos",
                             NeuronRuntime::Engine->GetInstancePosition(
                                 reinterpret_cast<void*>(static_cast<intptr_t>(Inst))),
                             3);
            J.FloatArray("pos", &Obj->get_position().x, 3);
            J.FloatArray("orient", &Obj->get_orientation().E[0][0], 9);
            J.FloatArray("vel", &Velocity.x, 3);
            J.FloatArray("damp", Damp, 4);
            OracleWriteRecord(kOracleAi, J.Finish());
        }
    }

    // The fade to black as a frame begins, when it changed (the owner's black screen after
    // the launch, #443): the level, the target and the colour, as the previous frames left
    // them, into session.jsonl.
    // The HUD's draw gate as the previous frames left it (P5.7, PT17), one "hudgate" record
    // in session.jsonl when it changed: the active space camera (its mode's name, "" outside
    // space), the letterbox amount, the cursor draw flag, whether HudElementListRender ran
    // since the last record, and the target panel's mode (GetMode(false), -1 without it).
    void OracleHudGate()
    {
        static bool bLogged = false;
        static std::string LastCamera;
        static float LastLetterbox = 0.0f;
        static int LastCursor = 0;
        static int LastRendered = 0;
        static int LastTarget = 0;
        char const* Camera = "";
        FSpaceCamera const* const Active = G_SpaceApp.ActiveCamera;
        if (Active == nullptr)
            Camera = "";
        else if (Active == reinterpret_cast<FSpaceCamera const*>(&G_SpaceApp.FirstPerson))
            Camera = "first_person";
        else if (Active == reinterpret_cast<FSpaceCamera const*>(&G_SpaceApp.ThirdPerson))
            Camera = "third_person";
        else if (Active == reinterpret_cast<FSpaceCamera const*>(&G_SpaceApp.Turret))
            Camera = "turret";
        else if (Active == reinterpret_cast<FSpaceCamera const*>(&G_SpaceApp.RearView))
            Camera = "rearview";
        else if (Active == reinterpret_cast<FSpaceCamera const*>(&G_SpaceApp.Death))
            Camera = "death";
        else if (Active == reinterpret_cast<FSpaceCamera const*>(&G_SpaceApp.Script))
            Camera = "script";
        else if (Active == reinterpret_cast<FSpaceCamera const*>(&G_SpaceApp.Static))
            Camera = "static";
        else if (Active == reinterpret_cast<FSpaceCamera const*>(&G_SpaceApp.Docking))
            Camera = "docking";
        else
            Camera = "?";
        float const Letterbox = GetLetterboxAmount();
        int const Cursor = GetClientMouseCursorDrawFlag() != 0 ? 1 : 0;
        int const Rendered = G_OracleHudRenders > 0 ? 1 : 0;
        G_OracleHudRenders = 0;
        int const Target = G_HudTargetPanel != nullptr
                               ? static_cast<HudTarget*>(G_HudTargetPanel)->GetMode(false)
                               : -1;
        if (bLogged && LastCamera == Camera &&
            memcmp(&Letterbox, &LastLetterbox, sizeof(float)) == 0 && Cursor == LastCursor &&
            Rendered == LastRendered && Target == LastTarget)
            return;
        bLogged = true;
        LastCamera = Camera;
        LastLetterbox = Letterbox;
        LastCursor = Cursor;
        LastRendered = Rendered;
        LastTarget = Target;
        FOracleJson J;
        Head(J, "hudgate");
        J.Str("camera", Camera);
        J.Float("letterbox", Letterbox);
        J.Bool("cursor", Cursor != 0);
        J.Bool("hud", Rendered != 0);
        J.Int("target", Target);
        Session(J);
    }

    // The particle module's own random generator as a frame begins, when it moved (a "pfxrand"
    // record, effects.jsonl): the numbers drawn since the module was loaded and the register.
    // Every particle in the run draws from this one sequence, so the first frame whose count
    // differs between two runs is where their particles part.
    void OracleParticleRand()
    {
        static FParticleFxOracleRandState Get = nullptr;
        static unsigned Last = 0;
        if (Get == nullptr)
        {
            HMODULE const Module = GetModuleHandleA("particlefx.dll");
            if (Module == nullptr)
                return;
            Get = reinterpret_cast<FParticleFxOracleRandState>(
                GetProcAddress(Module, PARTICLEFX_ORACLE_RAND_STATE));
            if (Get == nullptr)
                return;
        }
        unsigned Now[2] = {};
        Get(Now);
        if (Now[0] == Last)
            return;
        Last = Now[0];
        FOracleJson J;
        Head(J, "pfxrand");
        J.Uint("draws", Now[0]);
        J.Uint("state", Now[1]);
        OracleWriteRecord(kOracleEffects, J.Finish());
    }

    // IAnimation2::EnumObjects' callback: every typed channel of the playback, into the vector.
    unsigned char __cdecl CollectGunChannel(void* Channel, void* Context)
    {
        static_cast<std::vector<void*>*>(Context)->push_back(Channel);
        return 1;
    }

    // Oracle instrumentation (PT119): the joints the followed launcher playback drives, read as
    // they are now: one "gunanim" record in gunanim.jsonl per joint channel, with the playback,
    // when ("fire" right after the shot started it, "frame" at a frame's start), the joint's
    // instance, the instance at the top of its tree and the joint's first parameter.
    void OracleGunAnimation(char const* When)
    {
        std::vector<void*> Channels;
        NeuronRuntime::Anim->EnumObjects(reinterpret_cast<void*>(&CollectGunChannel),
                                         static_cast<unsigned long>(G.GunAnimation), &Channels);
        FILE* const File = fopen((G.OutDir + "\\gunanim.jsonl").c_str(), "ab");
        if (File == nullptr)
            return;
        for (size_t Index = 0; Index < Channels.size(); ++Index)
        {
            // GetHeader: the bind's kind (0 a joint) first, its instance last.
            unsigned long Header[4] = {};
            NeuronRuntime::Channel->GetHeader(Header,
                                              reinterpret_cast<unsigned long>(Channels[Index]));
            if (Header[0] != 0)
                continue;
            void* const Instance = reinterpret_cast<void*>(Header[3]);
            float Params[16] = {};
            unsigned long const Read = NeuronRuntime::Engine->GetJointParams(Instance, 0, Params);
            void* Top = Instance;
            for (void* Up = NeuronRuntime::Engine->GetInstanceParent(Top);
                 Up != reinterpret_cast<void*>(-1);
                 Up = NeuronRuntime::Engine->GetInstanceParent(Top))
            {
                Top = Up;
            }
            FOracleJson J;
            Head(J, "gunanim");
            J.Int("playback", G.GunAnimation);
            J.Str("when", When);
            J.Uint("instance", static_cast<unsigned>(Header[3]));
            J.Uint("top", static_cast<unsigned>(reinterpret_cast<unsigned long>(Top)));
            J.Uint("read", static_cast<unsigned>(Read));
            J.Float("value", Params[0]);
            std::string const Line = J.Finish();
            fprintf(File, "%s\n", Line.c_str());
        }
        fclose(File);
    }

    // The followed playback at the start of each frame after its shot (PT119).
    void OracleGunAnimationFrame()
    {
        if (G.GunAnimationUntil == 0)
            return;
        OracleGunAnimation("frame");
        if (G.Frame >= G.GunAnimationUntil)
            G.GunAnimationUntil = 0;
    }

    void OracleFade()
    {
        static bool bLogged = false;
        static float Last[5] = {};
        float const* const Colour = GetFadeColour();
        float const Now[5] = {GetFadeLevel(), GetFadeTarget(), Colour[0], Colour[1], Colour[2]};
        if (bLogged && memcmp(Now, Last, sizeof(Now)) == 0)
            return;
        bLogged = true;
        memcpy(Last, Now, sizeof(Now));
        FOracleJson J;
        Head(J, "fade");
        J.Float("level", Now[0]);
        J.Float("target", Now[1]);
        J.FloatArray("colour", Now + 2, 3);
        Session(J);
    }
}

void OracleFrameTick()
{
    if (!G.bActive)
        return;
    G.Frame += 1;
    OracleServerClock(); // the clock the previous frames' ElapseTime calls left
    OracleMissionTrace(); // the live mission trace, once Content.dll is there
    OracleCruise();      // the player's cruise as the previous frames left it
    OracleBehavior();    // the player's behaviour manager as the previous frames left it
    OracleAi();          // every ship's behaviour manager (PT31)
    OracleShipViews();   // the watched ships' flight (PT10)
    OracleDebrisViews(); // the kind-10 objects (PT48)
    OracleGunAnimationFrame(); // the last shot's gun animation (PT119)
    OracleFade();        // the fade as the previous frames left it
    OracleHudGate();     // the HUD's draw gate as the previous frames left it
    OracleParticleRand(); // the particles' random generator as the previous frames left it
    GOracleSimHooks.ClockSeconds = kOracleServerClockStart + G.Frame * kOracleFrameSeconds;
    if (G.AutoDumpFrame != 0 && G.Frame >= G.AutoDumpFrame)
    {
        G.AutoDumpFrame = 0;
        std::string const Label = G.AutoLabel;
        Dump(Label, true, true, "screen");
    }
    RunScript();
    OracleDestroyPending(); // Oracle instrumentation (PT10, destroy): after the frame's lines
}

void OracleNoteScreen(char const* Kind, unsigned Id)
{
    if (!G.bActive)
        return;
    unsigned* const Last = LastScreenOf(Kind);
    if (Last != nullptr)
        *Last = Id;

    FOracleJson J;
    Head(J, "screen");
    J.Str("kind", Kind);
    J.Uint("id", Id);
    Session(J);

    char Label[48];
    sprintf(Label, "%s-%u", Kind, Id);
    G.AutoLabel = Label;
    G.AutoDumpFrame = G.Frame + kOracleSettleFrames;
}

void OracleOnIntroConfig(char const* Path, bool bOpened)
{
    if (!G.bActive)
        return;
    FOracleJson J;
    Head(J, "introcfg");
    J.Str("path", RunRelativePath(Path));
    J.Bool("opened", bOpened);
    Session(J);
}

void OracleOnKeyMapLoaded(char const* Phase, int Result)
{
    if (!G.bActive)
        return;
    std::list<FKeyCmd> const& Commands = KeyMapOracleCommands();
    std::list<FKeyMapGroup> const& Groups = KeyMapOracleGroups();
    std::list<FKeyMapGroup*> const& Active = KeyMapOracleActiveGroups();

    FOracleJson HeadJ;
    Head(HeadJ, "load");
    HeadJ.Str("phase", Phase);
    HeadJ.Int("result", Result);
    HeadJ.Uint("cmds", static_cast<unsigned>(Commands.size()));
    HeadJ.Uint("groups", static_cast<unsigned>(Groups.size()));
    OracleWriteRecord(kOracleKeyMap, HeadJ.Finish());

    std::vector<FKeyCmd const*> Order;
    unsigned Index = 0;
    for (std::list<FKeyCmd>::const_iterator It = Commands.begin(); It != Commands.end();
         ++It, ++Index)
    {
        Order.push_back(&*It);
        FOracleJson J;
        Head(J, "cmd");
        J.Str("phase", Phase);
        J.Uint("i", Index);
        J.Str("nickname", KeyMapGetActionNickname(It->NicknameId));
        J.Uint("id", It->NicknameId);
        J.Uint("ids_name", It->IdsName);
        J.Uint("ids_info", It->IdsInfo);
        J.Uint("state", It->StateMask);
        J.BeginArray("keys");
        for (size_t Key = 0; Key < It->Bindings.size(); ++Key)
        {
            J.BeginArray(nullptr);
            J.Int(nullptr, It->Bindings[Key].VirtualKey);
            J.Uint(nullptr, It->Bindings[Key].Modifiers);
            J.EndArray();
        }
        J.EndArray();
        OracleWriteRecord(kOracleKeyMap, J.Finish());
    }

    Index = 0;
    for (std::list<FKeyMapGroup>::const_iterator It = Groups.begin(); It != Groups.end();
         ++It, ++Index)
    {
        FOracleJson J;
        Head(J, "group");
        J.Str("phase", Phase);
        J.Uint("i", Index);
        J.Str("nickname", It->Nickname.c_str());
        J.BeginArray("cmds");
        for (std::list<FKeyCmd*>::const_iterator Cmd = It->Commands.begin();
             Cmd != It->Commands.end(); ++Cmd)
        {
            int Found = -1;
            for (size_t Search = 0; Search < Order.size(); ++Search)
            {
                if (Order[Search] == *Cmd)
                {
                    Found = static_cast<int>(Search);
                    break;
                }
            }
            J.Int(nullptr, Found);
        }
        J.EndArray();
        OracleWriteRecord(kOracleKeyMap, J.Finish());
    }

    FOracleJson J;
    Head(J, "active");
    J.Str("phase", Phase);
    J.BeginArray("groups");
    for (std::list<FKeyMapGroup*>::const_iterator It = Active.begin(); It != Active.end(); ++It)
        J.Str(nullptr, (*It)->Nickname.c_str());
    J.EndArray();
    OracleWriteRecord(kOracleKeyMap, J.Finish());
}

void OracleOnPageDescLoaded(char const* Path, bool bOk, FUiPageData const* Data)
{
    if (!G.bActive)
        return;
    unsigned Count = 0;
    if (Data != nullptr && Data->Entries != nullptr)
    {
        while (Data->Entries[Count] != nullptr)
            ++Count;
    }

    FOracleJson HeadJ;
    Head(HeadJ, "page");
    HeadJ.Str("path", RunRelativePath(Path));
    HeadJ.Bool("ok", bOk);
    HeadJ.Float("aspect", Data != nullptr ? Data->Aspect : 0.0f);
    HeadJ.Uint("entries", Count);
    Layout(HeadJ);

    for (unsigned Index = 0; Index < Count; ++Index)
    {
        FUiWidgetEntry const* const Entry = Data->Entries[Index];
        FOracleJson J;
        Head(J, "widget");
        J.Str("path", RunRelativePath(Path));
        J.Uint("i", Index);
        J.Str("type", Entry->TypeName);
        J.Str("name", Entry->InstanceName);
        float const Rect[4] = {Entry->Left, Entry->Top, Entry->Right, Entry->Bottom};
        J.FloatArray("rect", Rect, 4);
        PayloadFields(J, Entry);
        Layout(J);
    }
}

void OracleOnWinControlIni(char const* Path, Win3D* Control)
{
    if (!G.bActive || Control == nullptr)
        return;
    std::vector<FNode> Nodes;
    FlattenFrom(Control, -1, 0, true, Nodes);

    FOracleJson HeadJ;
    Head(HeadJ, "winini");
    HeadJ.Str("path", RunRelativePath(Path));
    HeadJ.Uint("nodes", static_cast<unsigned>(Nodes.size()));
    Layout(HeadJ);

    for (size_t Index = 0; Index < Nodes.size(); ++Index)
    {
        FOracleJson J;
        Head(J, "winnode");
        J.Str("path", RunRelativePath(Path));
        NodeFields(J, Nodes[Index], static_cast<int>(Index));
        Layout(J);
    }
}

void OracleOnKeyListLoaded(char const* Path, NnPreferences const* Preferences)
{
    if (!G.bActive || Preferences == nullptr)
        return;
    FOracleJson HeadJ;
    Head(HeadJ, "keylist");
    HeadJ.Str("path", RunRelativePath(Path));
    HeadJ.BeginArray("group_names");
    for (int Group = 0; Group < 3; ++Group)
        HeadJ.Int(nullptr, Preferences->GroupNameIds[Group]);
    HeadJ.EndArray();
    Layout(HeadJ);

    for (int Group = 0; Group < 3; ++Group)
    {
        std::vector<FKeyRow> const& Rows = Preferences->KeyGroups[Group];
        for (size_t Index = 0; Index < Rows.size(); ++Index)
        {
            FKeyRow const& Row = Rows[Index];
            FOracleJson J;
            Head(J, "keyrow");
            J.Str("path", RunRelativePath(Path));
            J.Int("group", Group);
            J.Uint("i", static_cast<unsigned>(Index));
            KeyRowKey(J, "primary", Row.Primary);
            KeyRowKey(J, "alt", Row.Alt);
            J.Int("name_ids", Row.NameIds);
            J.Int("info_ids", Row.InfoIds);
            J.Uint("cmd", Row.CommandId);
            J.Int("kind", Row.BindingKind);
            J.Uint("editable", Row.bEditable);
            Layout(J);
        }
    }
}

void OracleOnOptListLoaded(char const* Path, bool bOpened, NnPreferences const* Preferences)
{
    if (!G.bActive || Preferences == nullptr)
        return;
    FOracleJson HeadJ;
    Head(HeadJ, "optlist");
    HeadJ.Str("path", RunRelativePath(Path));
    HeadJ.Bool("opened", bOpened);
    HeadJ.Uint("seed_mode", Preferences->bSeedMode);
    Layout(HeadJ);
    OptRows(Path, "Interface", Preferences->OptionsA);
    OptRows(Path, "Audio", Preferences->OptionsB);
    OptRows(Path, "Video", Preferences->OptionsC);
}

void OracleOnHudElementsLoaded(char const* Path, HUDItem* Head_, int StaticBlend)
{
    if (!G.bActive)
        return;
    unsigned Count = 0;
    for (HUDItem* Item = Head_; Item != nullptr; Item = Item->Next)
        ++Count;

    FOracleJson HeadJ;
    Head(HeadJ, "hud");
    HeadJ.Str("path", RunRelativePath(Path));
    HeadJ.Int("static_blend", StaticBlend);
    HeadJ.Uint("items", Count);
    Layout(HeadJ);

    unsigned Index = 0;
    for (HUDItem* Item = Head_; Item != nullptr; Item = Item->Next, ++Index)
    {
        FOracleJson J;
        Head(J, "huditem");
        J.Uint("i", Index);
        J.StrN("name", Item->Name.Data, sizeof(Item->Name.Data));
        J.Str("rtti", typeid(*Item).name());
        J.Int("tooltip", Item->ToolTipIds);
        Layout(J);
    }
}

IClient* OracleWrapClientInterface(IClient* Real)
{
    if (!G.bActive || Real == nullptr)
        return Real;
    return OracleClientProxyFor(Real);
}

IChatClient* OracleWrapChatClientInterface(IChatClient* Real)
{
    if (!G.bActive || Real == nullptr)
        return Real;
    return OracleChatClientProxyFor(Real);
}

void OracleWriteRecord(EOracleStream Stream, std::string const& Line)
{
    if (!G.bActive || Stream < 0 || Stream >= kOracleStreamCount)
        return;
    EnterCriticalSection(&G.Lock);
    FILE* const File = G.Files[Stream];
    if (File != nullptr)
    {
        fwrite(Line.data(), 1, Line.size(), File);
        fputc('\n', File);
        fflush(File);
    }
    LeaveCriticalSection(&G.Lock);
}

namespace
{
    // PT47: one "pfxdraw" record per particle draw (oracle_particlefx.h), into the scene's
    // records the next dump writes: the context, the primitive, the counts, the diffuse sums
    // (alpha, red, green, blue), the positions' bounds and the three blend states.
    void __cdecl OracleParticleDraw(FParticleFxOracleDraw const* D)
    {
        // The draws of a space scene (OracleSceneBegin this frame) or, without one, of a room
        // (OracleRoomBegin this frame, D1716: the effects pass), as the port drains them.
        if (!G.bActive || (G.SceneFrame != G.Frame && G.RoomFrame != G.Frame))
            return;
        FOracleJson J;
        J.Uint("frame", OracleFrameNumber());
        J.Str("rec", "pfxdraw");
        J.Uint("context", D->Context);
        J.Uint("prim", D->Prim);
        J.Uint("verts", D->VertCount);
        J.Uint("indices", D->IndexCount);
        J.BeginArray("sums");
        for (unsigned Index = 0; Index < 4; ++Index)
            J.Uint(nullptr, D->Sums[Index]);
        J.EndArray();
        J.FloatArray("min", D->Min, 3);
        J.FloatArray("max", D->Max, 3);
        J.BeginArray("states");
        for (unsigned Index = 0; Index < 3; ++Index)
            J.Int(nullptr, D->States[Index]);
        J.EndArray();
        if (G.SceneFrame == G.Frame)
            OracleSceneRecord(J.Finish());
        else
            OracleRoomRecord(J.Finish());
    }

    // The hook is set once particlefx.dll is loaded, at the first space scene or room after it. Its
    // draws read the context's vertices and three render states, nothing else.
    void OracleInstallParticleDrawHook()
    {
        static bool bInstalled = false;
        if (bInstalled)
            return;
        HMODULE const Module = GetModuleHandleA("particlefx.dll");
        if (Module == nullptr)
            return;
        FParticleFxOracleSetDrawHook const Set = reinterpret_cast<FParticleFxOracleSetDrawHook>(
            GetProcAddress(Module, PARTICLEFX_ORACLE_SET_DRAW_HOOK));
        if (Set == nullptr)
            return;
        Set(&OracleParticleDraw);
        bInstalled = true;
    }
}

void OracleSceneBegin()
{
    if (!G.bActive)
        return;
    OracleInstallParticleDrawHook();
    G.SceneRecords.clear();
    G.SceneFrame = G.Frame;
}

void OracleNoteNebulaFlash(int Red, int Green, int Blue)
{
    if (!G.bActive)
        return;
    int Brightest = Red > Green ? Red : Green;
    if (Blue > Brightest)
        Brightest = Blue;
    if (G.FlashFrame != G.Frame)
        G.FlashByte = 0;
    G.FlashFrame = G.Frame;
    if (static_cast<unsigned>(Brightest) > G.FlashByte)
        G.FlashByte = static_cast<unsigned>(Brightest);
}

void OracleSceneRecord(std::string const& Line)
{
    if (!G.bActive)
        return;
    G.SceneRecords.push_back(Line);
}

void OracleRoomBegin()
{
    if (!G.bActive)
        return;
    OracleInstallParticleDrawHook();
    G.RoomRecords.clear();
    G.RoomFrame = G.Frame;
}

void OracleRoomRecord(std::string const& Line)
{
    if (!G.bActive)
        return;
    G.RoomRecords.push_back(Line);
}

unsigned OracleFrameNumber()
{
    return G.Frame;
}

namespace
{
    // A band blob's values (InitBandBlob, BandParseIni) as an object.
    void OracleAsteroidBand(FOracleJson& J, char const* Name, unsigned char const* Blob)
    {
        float const* const F = reinterpret_cast<float const*>(Blob);
        unsigned const* const U = reinterpret_cast<unsigned const*>(Blob);
        J.BeginObject(Name);
        J.Float("texture_aspect", F[0x10]);
        J.Float("height", F[0x12]);
        J.Bool("offset_percent", Blob[0x74] != 0);
        J.Float("offset", F[0x1e]);
        J.FloatArray("color_shift", F + 9, 3);
        J.FloatArray("fade", F + 0x19, 4);
        J.Uint("vert_increase", U[0x13]);
        J.Uint("render_parts", U[0x16]);
        J.Uint("cull_mode", U[0x14]);
        J.Float("ambient_intensity", F[2]);
        J.EndObject();
    }
}

void OracleOnAsteroidFieldRead(char const* Path, FCliAsteroid const* Field, int Lod, bool bOpened)
{
    if (!G.bActive || Field == nullptr)
        return;
    FOracleJson J;
    Head(J, "asteroidfield");
    J.Str("path", RunRelativePath(Path));
    J.Bool("opened", bOpened);
    J.Int("cube_size", Field->CubeSize);
    J.Int("fill_dist", Field->FillDistAt24);
    J.Int("lod", Lod);
    float const Diffuse[3] = {Field->TintB4, Field->TintB8, Field->TintBC};
    float const Ambient[3] = {Field->TintC0, Field->TintC4, Field->TintC8};
    J.FloatArray("diffuse", Diffuse, 3);
    J.FloatArray("ambient", Ambient, 3);
    J.BeginArray("ambient_increase");
    J.Uint(nullptr, Field->FlagD0);
    J.Uint(nullptr, Field->FlagD1);
    J.Uint(nullptr, Field->FlagD2);
    J.EndArray();
    J.Float("empty_cube_frequency", Field->EmptyCubeFreq);
    J.Float("max_alpha", Field->ScaleCC);
    J.Bool("test_placement", Field->Flag00 != 0);
    J.Bool("fog_zone", Field->FlagD3 != 0);
    if (Field->FlagF8 != 0)
        OracleAsteroidBand(J, "band", Field->BandBlob);
    else
        J.Null("band");
    J.BeginArray("exclusion_bands");
    for (unsigned char* const* It = Field->BandBegin; It != nullptr && It != Field->BandEnd; ++It)
        OracleAsteroidBand(J, nullptr, *It);
    J.EndArray();
    if (Field->Flag198 != 0)
    {
        FAsteroidBillboardBlock const& B = Field->Billboard;
        J.BeginObject("billboards");
        J.Int("count", B.Count);
        float const Size[2] = {B.SizeMin, B.SizeMax};
        J.FloatArray("size", Size, 2);
        J.Float("start_dist", B.StartDist);
        J.Float("fade_dist_percent", B.FadeDistPercent);
        J.Float("ambient_intensity", B.AmbientIntensity);
        float const Shift[3] = {B.ColorShift0, B.ColorShift1, B.ColorShift2};
        J.FloatArray("color_shift", Shift, 3);
        J.EndObject();
    }
    else
    {
        J.Null("billboards");
    }
    J.BeginArray("dynamic");
    for (void* const* It = Field->DynBegin; It != nullptr && It != Field->DynEnd; ++It)
    {
        FCliDynamicAsteroid const* const D = static_cast<FCliDynamicAsteroid const*>(*It);
        J.BeginObject(nullptr);
        J.Int("count", D->CountIni);
        J.Float("placement_radius", D->PlacementRadius);
        J.Float("placement_radius_inner", D->PlacementRadiusInner);
        J.Float("max_velocity", D->MaxVelocity);
        J.Float("max_angular_velocity", D->MaxAngularVelocity);
        float const Shift[3] = {D->ColorShift0, D->ColorShift1, D->ColorShift2};
        J.FloatArray("color_shift", Shift, 3);
        J.EndObject();
    }
    J.EndArray();
    OracleWriteRecord(kOracleLayout, J.Finish());
}

namespace
{
    // The `snd` records' numbers, from 1 (the sound calls are the main thread's).
    unsigned GOracleSoundSeq = 0;
}

void OracleOnSoundCall(char const* Method, unsigned const* Uints, unsigned UintCount,
                       float const* Floats, unsigned FloatCount, int Result)
{
    if (!G.bActive)
        return;
    FOracleJson J;
    Head(J, "snd");
    J.Uint("seq", ++GOracleSoundSeq);
    J.Str("m", Method);
    J.BeginArray("a");
    for (unsigned Index = 0; Index < UintCount; ++Index)
        J.Uint(nullptr, Uints[Index]);
    for (unsigned Index = 0; Index < FloatCount; ++Index)
        J.Float(nullptr, Floats[Index]);
    J.EndArray();
    if (Result < 0)
        J.Null("r");
    else
        J.Bool("r", Result != 0);
    OracleWriteRecord(kOracleAudio, J.Finish());
}

void OracleOnLocationAudio(unsigned LocationId, bool bKeepAudio)
{
    if (!G.bActive)
        return;
    FOracleJson J;
    Head(J, "locaudio");
    J.Uint("loc", LocationId);
    J.Bool("keep", bKeepAudio);
    OracleWriteRecord(kOracleAudio, J.Finish());
}

void OracleOnSourceStart(unsigned ArchId, bool bSpatial, bool bLooping, int Offset)
{
    if (!G.bActive)
        return;
    FOracleJson J;
    Head(J, "srcstart");
    J.Uint("arch", ArchId);
    J.Bool("spatial", bSpatial);
    J.Bool("loop", bLooping);
    J.Int("offset", Offset);
    OracleWriteRecord(kOracleSources, J.Finish());
}

void OracleOnGunAnimation(int Id)
{
    // The first gun of a `fire` command only: the player's ship, which outlives the frames
    // followed.
    if (!G.bActive || !G.bScriptFires || G.GunAnimationUntil != 0)
        return;
    G.GunAnimation = Id;
    G.GunAnimationUntil = G.Frame + 12;
    OracleGunAnimation("fire");
}

void OracleOnBoltFired(unsigned Barrel, unsigned OwnerId, bool bUseLook, float const* Pos3,
                       float const* Orient9, float const* Vel3, float ProgressDenom)
{
    if (!G.bActive)
        return;
    FOracleJson J;
    Head(J, "bolt");
    J.Uint("barrel", Barrel);
    J.Uint("owner", OwnerId);
    J.Bool("look", bUseLook);
    J.FloatArray("pos", Pos3, 3);
    J.FloatArray("ori", Orient9, 9);
    J.FloatArray("vel", Vel3, 3);
    J.Float("denom", ProgressDenom);
    OracleWriteRecord(kOracleEffects, J.Finish());
}

void OracleOnAleLoad(char const* AleName)
{
    if (!G.bActive)
        return;
    std::string File(AleName);
    for (size_t Index = 0; Index < File.size(); ++Index)
    {
        if (File[Index] >= 'A' && File[Index] <= 'Z')
            File[Index] = static_cast<char>(File[Index] - 'A' + 'a');
    }
    FOracleJson J;
    Head(J, "aleload");
    J.Str("file", File.c_str());
    OracleWriteRecord(kOracleEffects, J.Finish());
}

void OracleOnNebulaRead(char const* Path, FNebulaEffect const* Nebula, bool bOpened)
{
    if (!G.bActive || Nebula == nullptr)
        return;
    unsigned char const* const B = reinterpret_cast<unsigned char const*>(Nebula);
    float const* const F = reinterpret_cast<float const*>(B);
    int const* const I = reinterpret_cast<int const*>(B);
    FOracleJson J;
    Head(J, "nebula");
    J.Str("path", RunRelativePath(Path));
    J.Bool("opened", bOpened);
    J.BeginObject("exterior");
    J.Float("bit_radius", F[0xa4 / 4]);
    J.FloatArray("color", F + 0xa8 / 4, 3);
    J.Int("shapes", I[0xa0 / 4]);
    J.FloatArray("shape_weights", F + 0x80 / 4, 8);
    J.Int("plane_slices", I[0xbc / 4]);
    J.Int("min_bits", I[0xc0 / 4]);
    J.Int("max_bits", I[0xc4 / 4]);
    J.FloatArray("bit_radius_range", F + 0xc8 / 4, 2);
    J.Float("equator_bias", F[0xd0 / 4]);
    J.Float("move_bit_percent", F[0xd4 / 4]);
    J.Float("opacity", F[0xb4 / 4]);
    J.EndObject();
    J.BeginObject("fog");
    J.Float("distance", Nebula->FogDistance);
    J.Float("near", Nebula->FogNear);
    J.FloatArray("color", F + 0x2a0 / 4, 3);
    J.EndObject();
    J.BeginObject("background_lightning");
    J.Float("gap", F[0x250 / 4]);
    J.Float("duration", F[0x254 / 4]);
    J.FloatArray("color", F + 0x25c / 4, 3);
    J.Float("intensity", F[0x268 / 4]);
    J.EndObject();
    J.BeginObject("dynamic_lightning");
    J.Float("gap", F[0x274 / 4]);
    J.Float("duration", F[0x278 / 4]);
    J.FloatArray("color", F + 0x280 / 4, 3);
    J.Float("ambient_intensity", F[0x28c / 4]);
    J.Float("intensity_increase", F[0x290 / 4]);
    J.EndObject();
    J.BeginObject("light");
    if (B[0x2cc] != 0)
    {
        J.BeginArray("ambient");
        J.Uint(nullptr, B[0x2cd]);
        J.Uint(nullptr, B[0x2ce]);
        J.Uint(nullptr, B[0x2cf]);
        J.EndArray();
    }
    else
    {
        J.Null("ambient");
    }
    J.Float("sun_burnthrough_intensity", F[0x2c4 / 4]);
    J.Float("sun_burnthrough_scaler", F[0x2c8 / 4]);
    J.EndObject();
    J.BeginArray("clouds");
    FNebulaCloudsListNode const* const Sentinel = Nebula->Clouds.Sentinel;
    for (FNebulaCloudsListNode const* Node = Sentinel != nullptr ? Sentinel->Next : nullptr;
         Node != nullptr && Node != Sentinel; Node = Node->Next)
    {
        unsigned char const* const R = Node->Clouds->Raw;
        float const* const CF = reinterpret_cast<float const*>(R);
        int const* const CI = reinterpret_cast<int const*>(R);
        J.BeginObject(nullptr);
        J.Int("puff_count", CI[4 / 4]);
        J.Float("puff_radius", CF[0xa8 / 4]);
        J.Int("puff_shapes", CI[0x68 / 4]);
        J.FloatArray("puff_weights", CF + 0x48 / 4, 8);
        J.Float("puff_max_alpha", CF[0xb4 / 4]);
        J.Float("puff_drift", CF[0xb0 / 4]);
        J.Float("lightning_duration", CF[0xa0 / 4]);
        J.Float("lightning_size", CF[0xa4 / 4]);
        J.Float("lightning_intensity", CF[0xdc / 4]);
        J.Float("llight_range", CF[0xc8 / 4]);
        J.Float("max_distance", CF[0xc0 / 4]);
        J.FloatArray("near_fade", CF + 0xe4 / 4, 2);
        J.Int("no_cloud_blend", CI[0x110 / 4]);
        J.Int("zwrite_clouds", CI[0x114 / 4]);
        J.Int("disable_clouds", CI[0x118 / 4]);
        J.Int("disable_lightning_flash", CI[0x124 / 4]);
        J.Int("disable_lightning_bolts", CI[0x120 / 4]);
        J.EndObject();
    }
    J.EndArray();
    OracleWriteRecord(kOracleLayout, J.Finish());
}

unsigned OracleNextIClientSeq()
{
    return static_cast<unsigned>(InterlockedIncrement(&G.IClientSeq));
}

// ---- rooms (P5.9) ------------------------------------------------------------------------

namespace
{
    // A Csys as twelve floats: the position, then the 3x3 row by row.
    void CsysFields(FOracleJson& J, char const* Name, Csys const& Frame)
    {
        float Words[12] = {Frame.Pos.x, Frame.Pos.y, Frame.Pos.z};
        for (unsigned Cell = 0; Cell < 9; ++Cell)
            Words[3 + Cell] = Frame.Orient.E[Cell / 3][Cell % 3];
        J.FloatArray(Name, Words, 12);
    }

    void VectorField(FOracleJson& J, char const* Name, Vector const& Value)
    {
        float const Words[3] = {Value.x, Value.y, Value.z};
        J.FloatArray(Name, Words, 3);
    }

    // The head of one record of the room's file: the frame, the kind, the room and the index.
    void RoomHead(FOracleJson& J, char const* Rec, RoomData const* Room, size_t Index)
    {
        Head(J, Rec);
        J.Uint("room", Room->RoomId);
        J.Uint("i", static_cast<unsigned>(Index));
    }
}

void OracleOnRoomLoaded(RoomData const* Room)
{
    if (!G.bActive || Room == nullptr)
        return;

    FOracleJson HeadJ;
    Head(HeadJ, "room");
    HeadJ.Uint("room", Room->RoomId);
    HeadJ.Uint("base", Room->BaseId);
    HeadJ.Str("nickname", Room->Nickname);
    HeadJ.Str("file", Room->File);
    HeadJ.BeginArray("animations");
    for (int Index = 0; Index < Room->AnimationCount && Index < 0x20; ++Index)
    {
        HeadJ.BeginObject(nullptr);
        HeadJ.Str("name", Room->Animations[Index]);
        HeadJ.Bool("loop", Room->AnimationLoop[Index]);
        HeadJ.EndObject();
    }
    HeadJ.EndArray();
    HeadJ.Str("goodscart", Room->GoodscartScript);
    HeadJ.Uint("goodscart_priority", Room->GoodscartPriorityId);
    HeadJ.Bool("cutoff_on", Room->bCutoffShadowZ);
    HeadJ.Float("cutoff", Room->CutoffShadowZ);
    HeadJ.Float("extra_shadow", Room->ExtraShadowHeightOffset);
    HeadJ.Uint("music", Room->Music.Id);
    HeadJ.Bool("music_loop", Room->bMusicLoop);
    HeadJ.Uint("ambient", Room->Ambient.Id);
    HeadJ.Bool("ambient_loop", Room->bAmbientLoop);
    VectorField(HeadJ, "ambient_color", Room->AmbientColor);
    HeadJ.BeginObject("shadow");
    HeadJ.Bool("on", Room->bShadowLight);
    HeadJ.Bool("dir_on", Room->bShadowLightWorldSpaceDir);
    VectorField(HeadJ, "pos", Room->ShadowLightPosition);
    VectorField(HeadJ, "dir", Room->ShadowLightDirection);
    VectorField(HeadJ, "color", Room->ShadowLightColor);
    HeadJ.EndObject();
    HeadJ.BeginObject("glare");
    HeadJ.Bool("on", Room->bGlareLight);
    HeadJ.Bool("dir_on", Room->bGlareLightWorldSpaceDir);
    VectorField(HeadJ, "pos", Room->GlareLightPosition);
    VectorField(HeadJ, "dir", Room->GlareLightDirection);
    VectorField(HeadJ, "color", Room->GlareLightColor);
    HeadJ.EndObject();
    HeadJ.Str("camera", Room->CameraName);
    HeadJ.Uint("cameras", static_cast<unsigned>(Room->Cameras.size()));
    HeadJ.Uint("lights", static_cast<unsigned>(Room->Lights.size()));
    HeadJ.Uint("props", static_cast<unsigned>(Room->Props.size()));
    HeadJ.Uint("setpoints", static_cast<unsigned>(Room->Setpoints.size()));
    HeadJ.Uint("chars", static_cast<unsigned>(Room->CharacterPlacements.size()));
    HeadJ.Uint("ships", static_cast<unsigned>(Room->ShipPlacements.size()));
    HeadJ.Uint("hotspots", static_cast<unsigned>(Room->Hotspots.size()));
    HeadJ.Uint("flashlights", static_cast<unsigned>(Room->FlashLightSets.size()));
    HeadJ.Uint("scenes", static_cast<unsigned>(Room->AmbientScripts.size()));
    Layout(HeadJ);

    for (size_t Index = 0; Index < Room->Cameras.size(); ++Index)
    {
        RoomCameraInfo const* const Camera = Room->Cameras[Index];
        FOracleJson J;
        RoomHead(J, "roomcam", Room, Index);
        J.Str("name", Camera->Name);
        CsysFields(J, "csys", Camera->Frame);
        J.Float("fov", Camera->Fov);
        J.Float("near", Camera->NearPlane);
        J.Float("far", Camera->FarPlane);
        Layout(J);
    }
    for (size_t Index = 0; Index < Room->Lights.size(); ++Index)
    {
        RoomLightInfo const* const Light = Room->Lights[Index];
        FOracleJson J;
        RoomHead(J, "roomlight", Room, Index);
        CsysFields(J, "csys", Light->Frame);
        J.FloatArray("dir", Light->Direction, 3);
        // The D3DLIGHT8 words from +0x3c (the type, the colour and the opaque tail).
        J.Bytes("d3d", &Light->Mode, 0x1a * sizeof(unsigned));
        J.Uint("type", Light->Type);
        Layout(J);
    }
    for (size_t Index = 0; Index < Room->Props.size(); ++Index)
    {
        RoomPropInfo const* const Prop = Room->Props[Index];
        FOracleJson J;
        RoomHead(J, "roomprop", Room, Index);
        J.Str("template", Prop->Template);
        J.Str("name", Prop->Name);
        J.Int("category", Prop->Category);
        CsysFields(J, "csys", Prop->Frame);
        J.Bool("visible", Prop->bVisible);
        J.Bool("lit", Prop->bLit);
        J.Bool("fog", Prop->bFog);
        J.Bool("main", Prop->bRoomMain);
        J.Uint("light_group", Prop->LightGroup);
        J.Uint("layer", Prop->Layer);
        J.Uint("render", Prop->RenderType);
        J.Str("loadout", Prop->Loadout);
        J.Uint("priority", Prop->PriorityId);
        J.Bool("running_lights", Prop->bRunningLights);
        Layout(J);
    }
    for (size_t Index = 0; Index < Room->Setpoints.size(); ++Index)
    {
        SetpointInfo const* const Setpoint = Room->Setpoints[Index];
        FOracleJson J;
        RoomHead(J, "roomsetpoint", Room, Index);
        J.Str("name", Setpoint->Name);
        CsysFields(J, "csys", Setpoint->Frame);
        SetpointProperties const& Props = Setpoint->Props;
        J.Bool("valid", Props.bValid != 0);
        J.Bool("zs", Props.bZoneScript != 0);
        J.Int("char_type", Props.CharType);
        J.Str("segment", Props.Segment);
        J.Int("zone", Props.Zone);
        J.StrN("pname", Props.NameBuffer, sizeof(Props.NameBuffer));
        J.Int("posture", Props.Posture);
        Layout(J);
    }
    for (size_t Index = 0; Index < Room->CharacterPlacements.size(); ++Index)
    {
        CharPlaceInfo const* const Place = Room->CharacterPlacements[Index];
        FOracleJson J;
        RoomHead(J, "roomchar", Room, Index);
        J.Str("name", Place->Name);
        CsysFields(J, "csys", Place->Frame);
        J.Int("char_type", Place->CharType);
        J.Int("posture", Place->Posture);
        J.Bool("zs", Place->bZoneScript != 0);
        J.Str("start_script", Place->StartScript);
        Layout(J);
    }
    for (size_t Index = 0; Index < Room->ShipPlacements.size(); ++Index)
    {
        ShipPlaceInfo const* const Place = Room->ShipPlacements[Index];
        FOracleJson J;
        RoomHead(J, "roomship", Room, Index);
        J.Str("name", Place->Nickname);
        CsysFields(J, "csys", Place->Frame);
        J.Bool("player", Place->bIsPlayerShip);
        J.Bool("for_sale", Place->bIsForSale);
        J.Str("landing", Place->LandingScript);
        J.Str("launching", Place->LaunchingScript);
        Layout(J);
    }
    for (size_t Index = 0; Index < Room->Hotspots.size(); ++Index)
    {
        RoomButtonInfo const* const Button = Room->Hotspots[Index];
        FOracleJson J;
        RoomHead(J, "roomhotspot", Room, Index);
        J.Str("name", Button->Name);
        J.Str("room_switch", Button->RoomSwitch);
        J.Str("virtual_room", Button->VirtualRoom);
        J.Str("set_virtual_room", Button->SetVirtualRoom);
        J.Int("behavior", Button->Behavior);
        J.Uint("state_send", Button->StateSend);
        J.Uint("state_read", Button->StateRead);
        J.BeginArray("transitions");
        for (int Slot = 0; Slot < 4; ++Slot)
            J.Str(nullptr, Button->StateTransition[Slot]);
        J.EndArray();
        Layout(J);
    }
    for (size_t Index = 0; Index < Room->FlashLightSets.size(); ++Index)
    {
        FlashLightSetInfo const* const Set = Room->FlashLightSets[Index];
        FOracleJson J;
        RoomHead(J, "roomflash", Room, Index);
        float const Params[7] = {Set->Param0, Set->Param1, Set->Param2, Set->Param3,
                                 Set->Param4, Set->Param5, Set->Param6};
        J.FloatArray("params", Params, 7);
        J.Int("mode", static_cast<int>(Set->Mode));
        J.Int("numlights", static_cast<int>(Set->NumLights));
        J.Int("numlights_alt", static_cast<int>(Set->NumLightsAlt));
        long const Count = Set->NumLights < 0 ? 0 : (Set->NumLights > 64 ? 64 : Set->NumLights);
        J.BeginArray("hardpoints");
        for (long Slot = 0; Slot < Count; ++Slot)
            J.Str(nullptr, Set->HardpointNames[Slot]);
        J.EndArray();
        J.BeginArray("setpoints");
        for (long Slot = 0; Slot < Count; ++Slot)
            J.Str(nullptr, Set->SetpointNames[Slot]);
        J.EndArray();
        Layout(J);
    }
    for (size_t Index = 0; Index < Room->AmbientScripts.size(); ++Index)
    {
        AmbientScriptInfo const* const Script = Room->AmbientScripts[Index];
        FOracleJson J;
        RoomHead(J, "roomscene", Room, Index);
        J.Int("type", Script->Type);
        J.Str("path", RunRelativePath(Script->Path));
        J.Uint("priority", Script->Priority);
        Layout(J);
    }
}
