/* rust_hooks.cpp -- recompiled functions replaced by Rust (../rust).
 *
 * CMakeLists.txt renames the recompiled definition of each function here to
 * recomp_<name>, so all callers land in this file: indirect ones through the
 * function tables, and direct ones inside the recompiled code.
 *
 *   PORT_RUST=0        use the recompiled function
 *   PORT_RUST=check    compare the two on every call, keep the original's result
 *   anything else      use Rust
 *
 * A check never runs both versions on the game's memory unless the function
 * only reads it. For one that writes, the memory it may write is copied, the
 * original runs once on the game, Rust runs on the copy, and registers and
 * copy are compared with what the original left. A write anywhere else is a
 * difference too. So is another thread writing the same memory meanwhile: a
 * rare difference in a block that threads share need not be Rust's.
 *
 * Rust leaves the scratch registers of the audio's, the cameras', the input
 * managers', the challenges', the checkpoints' and the fights' functions alone. No caller
 * reads those, so a check leaves them out.
 *
 * Functions that call the engine are not checked, only counted: a second run
 * would send every message, kill the hero and pay every reward twice. What they
 * call is. AudioMgr's and the mixer's are such functions. The audio's sums are
 * checked: they call nothing but powers and sines, and what turns the speakers,
 * which only the original may (call_from_audio).
 *
 *   PORT_RUST_STATS=n  every n seconds, print how often each function was
 *                      called and from where (check: every 10 unless set)
 *   PORT_RUST_AUDIO=1  the sound device is Rust's, whatever PORT_RUST says;
 *                      with PS3_AUDIO_DISABLED=1 it is a silent clock
 *
 * The SPURS jobs are apart from these: they are SPU programs, and the runtime asks
 * for them (spurs_rust_hook.h). PORT_RUST does not matter to them.
 *
 *   PORT_RUST_SPURS=0  only the recompiled jobs. The runtime is not even asked to ask
 *   PORT_RUST_SPURS=1  the default: all seventeen on ARM64. Elsewhere the ten
 *                      that need no vector unit to be fast
 *   PORT_RUST_SPURS=all                      all seventeen anywhere
 *   PORT_RUST_SPURS=only:8BA47F48,84AB28AB   these, by the first 8 digits
 *   PORT_RUST_SPURS_LOG=1  print the counts every 10 seconds, not only at the end.
 *                          Any other number: every so many seconds */
#include "ppu_recomp.h"
#include "port_extension.h"
#include "shattered_ppu_bridge.hpp"
#include "shattered_spurs.h"
#include "spurs_rust_hook.h"
#pragma GCC diagnostic push
#pragma GCC diagnostic ignored "-Wmissing-field-initializers"
#include "vm.h"
#pragma GCC diagnostic pop
#include <atomic>
#include <chrono>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <pthread.h>
#include <thread>
#include <unistd.h>
#include <vector>
#if __has_include(<SDL2/SDL.h>)
#include <SDL2/SDL.h>
#define RUST_AUDIO_SDL 1
#endif

extern "C" {
void recomp_func_004BDE18(ppu_context* ctx);
void recomp_func_0024C718(ppu_context* ctx);
void recomp_func_004BA4AC(ppu_context* ctx);
void recomp_func_004DECCC(ppu_context* ctx);
void recomp_func_004DEDA0(ppu_context* ctx);
void recomp_func_004D522C(ppu_context* ctx);
void recomp_func_004D5640(ppu_context* ctx);
void recomp_func_004D50D8(ppu_context* ctx);
void recomp_func_004D547C(ppu_context* ctx);
void recomp_func_004BF8EC(ppu_context* ctx);
void recomp_func_00474FF0(ppu_context* ctx);
void recomp_func_002ACB48(ppu_context* ctx);
void recomp_func_00094768(ppu_context* ctx);
void recomp_func_000947E0(ppu_context* ctx);
void recomp_func_00073218(ppu_context* ctx);
void recomp_func_000738B8(ppu_context* ctx);
void recomp_func_00073848(ppu_context* ctx);
void recomp_func_000720C0(ppu_context* ctx);
void recomp_func_00081AA4(ppu_context* ctx);
void recomp_func_00071F50(ppu_context* ctx);
void recomp_func_0007E868(ppu_context* ctx);
void recomp_func_0008A7C0(ppu_context* ctx);
void recomp_func_003E5130(ppu_context* ctx);
void recomp_func_0007CD98(ppu_context* ctx);
void recomp_func_0007CF10(ppu_context* ctx);
void recomp_func_0007ECC8(ppu_context* ctx);
void recomp_func_0007D238(ppu_context* ctx);
void recomp_func_0007D2D0(ppu_context* ctx);
void recomp_func_0007D3C0(ppu_context* ctx);
void recomp_func_0007D470(ppu_context* ctx);
void recomp_func_0007D500(ppu_context* ctx);
void recomp_func_00077768(ppu_context* ctx);
void recomp_func_0008AAD8(ppu_context* ctx);
void recomp_func_003E519C(ppu_context* ctx);
void recomp_func_0007E4D8(ppu_context* ctx);
void recomp_func_0007E3B8(ppu_context* ctx);
void recomp_func_0006F5D0(ppu_context* ctx);
void recomp_func_0006F4B4(ppu_context* ctx);
void recomp_func_0006F388(ppu_context* ctx);
void recomp_func_000709E0(ppu_context* ctx);
void recomp_func_00070968(ppu_context* ctx);
void recomp_func_00087A04(ppu_context* ctx);
void recomp_func_00089C94(ppu_context* ctx);
void recomp_func_00089CB4(ppu_context* ctx);
void recomp_func_00089CD4(ppu_context* ctx);
void recomp_func_00089CF4(ppu_context* ctx);
void recomp_func_00089D14(ppu_context* ctx);
void recomp_func_00089D34(ppu_context* ctx);
void recomp_func_00089E8C(ppu_context* ctx);
void recomp_func_00096444(ppu_context* ctx);
void recomp_func_0008A02C(ppu_context* ctx);
void recomp_func_00090868(ppu_context* ctx);
void recomp_func_0008DF60(ppu_context* ctx);
void recomp_func_005036BC(ppu_context* ctx);
void recomp_func_00503808(ppu_context* ctx);
void recomp_func_0050A160(ppu_context* ctx);
void recomp_func_00510644(ppu_context* ctx);
void recomp_func_00090380(ppu_context* ctx);
void recomp_func_00090010(ppu_context* ctx);
void recomp_func_00090194(ppu_context* ctx);
void recomp_func_00090314(ppu_context* ctx);
void recomp_func_00090358(ppu_context* ctx);
void recomp_func_00095CF0(ppu_context* ctx);
void recomp_func_004FBA78(ppu_context* ctx);
void recomp_func_004FBC60(ppu_context* ctx);
void recomp_func_004FDA6C(ppu_context* ctx);
void recomp_func_004FBF40(ppu_context* ctx);
void recomp_func_005ACFD8(ppu_context* ctx);
void recomp_func_005AD078(ppu_context* ctx);
void recomp_func_005AD098(ppu_context* ctx);
void recomp_func_005ACFF8(ppu_context* ctx);
void recomp_func_005AD058(ppu_context* ctx);
void recomp_func_005AD018(ppu_context* ctx);
void recomp_func_005AD038(ppu_context* ctx);
void recomp_gl_func_3054ADD8(ppu_context* ctx);
void recomp_gl_func_3054AE14(ppu_context* ctx);
void recomp_gl_func_3054AE4C(ppu_context* ctx);
void recomp_gl_func_3054AE70(ppu_context* ctx);
void recomp_gl_func_3054AF48(ppu_context* ctx);
void recomp_gl_func_3054C280(ppu_context* ctx);
void recomp_gl_func_3054C528(ppu_context* ctx);
void recomp_gl_func_3054C8E0(ppu_context* ctx);
void recomp_gl_func_3054CEB0(ppu_context* ctx);
void recomp_gl_func_3054D1BC(ppu_context* ctx);
void recomp_gl_func_3054D210(ppu_context* ctx);
void recomp_gl_func_3054D5C4(ppu_context* ctx);
void recomp_gl_func_3054DBE4(ppu_context* ctx);
void recomp_gl_func_30861958(ppu_context* ctx);
void recomp_gl_func_30874D60(ppu_context* ctx);
void recomp_gl_func_30874EB0(ppu_context* ctx);
void recomp_gl_func_30874EF4(ppu_context* ctx);
void recomp_gl_func_30878E88(ppu_context* ctx);
void recomp_gl_func_30899F98(ppu_context* ctx);
void recomp_gl_func_3087D548(ppu_context* ctx);
void recomp_gl_func_308732D4(ppu_context* ctx);
void recomp_gl_func_30873388(ppu_context* ctx);
void recomp_gl_func_308750F4(ppu_context* ctx);
void recomp_gl_func_30879FC0(ppu_context* ctx);
void recomp_gl_func_3087A634(ppu_context* ctx);
void recomp_gl_func_30871F10(ppu_context* ctx);
void recomp_gl_func_308FC858(ppu_context* ctx);
void recomp_gl_func_30871860(ppu_context* ctx);
void recomp_gl_func_30881F7C(ppu_context* ctx);
void recomp_gl_func_308FD7B8(ppu_context* ctx);
void recomp_gl_func_30753DB8(ppu_context* ctx);
void recomp_gl_func_307550C4(ppu_context* ctx);
void recomp_gl_func_30753E78(ppu_context* ctx);
void recomp_gl_func_30755830(ppu_context* ctx);
void recomp_gl_func_30754C40(ppu_context* ctx);
void recomp_gl_func_30754BC0(ppu_context* ctx);
void recomp_gl_func_30754C0C(ppu_context* ctx);
void recomp_gl_func_30752760(ppu_context* ctx);
void recomp_gl_func_30844868(ppu_context* ctx);
void recomp_gl_func_307527A4(ppu_context* ctx);
void recomp_gl_func_30751E58(ppu_context* ctx);
void recomp_gl_func_308433CC(ppu_context* ctx);
void recomp_gl_func_30844A98(ppu_context* ctx);
void recomp_gl_func_3075D284(ppu_context* ctx);
void recomp_gl_func_3084EFC0(ppu_context* ctx);
void recomp_gl_func_3087A820(ppu_context* ctx);
void recomp_gl_func_30427608(ppu_context* ctx);
void recomp_gl_func_308F4E40(ppu_context* ctx);
void recomp_gl_func_308F4EA8(ppu_context* ctx);
void recomp_gl_func_308F4FE4(ppu_context* ctx);
void recomp_gl_func_308F50D4(ppu_context* ctx);
void recomp_gl_func_308F5174(ppu_context* ctx);
void recomp_gl_func_308F5214(ppu_context* ctx);
void recomp_gl_func_308F5310(ppu_context* ctx);
void recomp_gl_func_308F53BC(ppu_context* ctx);
void recomp_gl_func_308F5430(ppu_context* ctx);
void recomp_gl_func_308F56A4(ppu_context* ctx);
void recomp_gl_func_308F62C0(ppu_context* ctx);
void recomp_gl_func_308F63E8(ppu_context* ctx);
void recomp_gl_func_308F69C4(ppu_context* ctx);
void recomp_gl_func_308F6AB4(ppu_context* ctx);
void recomp_gl_func_308F6B28(ppu_context* ctx);
void recomp_gl_func_308F6B9C(ppu_context* ctx);
void recomp_gl_func_308F6C10(ppu_context* ctx);
void recomp_gl_func_308F6C74(ppu_context* ctx);
void recomp_gl_func_308F6CAC(ppu_context* ctx);
void recomp_gl_func_308F6D20(ppu_context* ctx);
void recomp_gl_func_308F6DC0(ppu_context* ctx);
void recomp_gl_func_308F7008(ppu_context* ctx);
void recomp_gl_func_308F70C8(ppu_context* ctx);
void recomp_gl_func_308F71E0(ppu_context* ctx);
void recomp_gl_func_308F73D0(ppu_context* ctx);
void recomp_gl_func_308F7E1C(ppu_context* ctx);
void recomp_gl_func_308F869C(ppu_context* ctx);
void recomp_gl_func_308F88A4(ppu_context* ctx);
void recomp_gl_func_308F97E0(ppu_context* ctx);
void recomp_gl_func_3073384C(ppu_context* ctx);
void recomp_gl_func_307341E8(ppu_context* ctx);
void recomp_gl_func_307347EC(ppu_context* ctx);
void recomp_gl_func_307355D4(ppu_context* ctx);
void recomp_gl_func_3082FEFC(ppu_context* ctx);
void recomp_gl_func_30830D4C(ppu_context* ctx);
void recomp_gl_func_3083428C(ppu_context* ctx);
void recomp_gl_func_3084C9D4(ppu_context* ctx);
void recomp_gl_func_3084CE6C(ppu_context* ctx);
void recomp_gl_func_3084D048(ppu_context* ctx);
void recomp_gl_func_3084D188(ppu_context* ctx);
void recomp_gl_func_3084D8D4(ppu_context* ctx);
void recomp_gl_func_308BBCF0(ppu_context* ctx);
void recomp_gl_func_308BBD64(ppu_context* ctx);
void recomp_gl_func_308BBEB8(ppu_context* ctx);
void recomp_gl_func_308BBED0(ppu_context* ctx);
void recomp_gl_func_308BBEF8(ppu_context* ctx);
void recomp_gl_func_308BBF44(ppu_context* ctx);
void recomp_gl_func_308BBFE4(ppu_context* ctx);
void recomp_gl_func_308BC1CC(ppu_context* ctx);
void recomp_gl_func_308BC29C(ppu_context* ctx);
void recomp_gl_func_308BC594(ppu_context* ctx);
void recomp_gl_func_308BC664(ppu_context* ctx);
void recomp_gl_func_308BC6A4(ppu_context* ctx);
void recomp_gl_func_308BC77C(ppu_context* ctx);
void recomp_gl_func_308BCE08(ppu_context* ctx);
void recomp_gl_func_30871438(ppu_context* ctx);
void recomp_gl_func_30874FD0(ppu_context* ctx);
void recomp_gl_func_3087500C(ppu_context* ctx);
void recomp_gl_func_30877144(ppu_context* ctx);
void recomp_gl_func_30877364(ppu_context* ctx);
void recomp_gl_func_30877908(ppu_context* ctx);
void recomp_gl_func_30878130(ppu_context* ctx);
void recomp_gl_func_30876854(ppu_context* ctx);
void recomp_gl_func_30876A98(ppu_context* ctx);
void recomp_gl_func_308764A8(ppu_context* ctx);
void recomp_gl_func_30876C5C(ppu_context* ctx);
void recomp_gl_func_30877C00(ppu_context* ctx);
void recomp_gl_func_30878394(ppu_context* ctx);
void recomp_gl_func_30878D90(ppu_context* ctx);
void recomp_gl_func_308793D8(ppu_context* ctx);
void recomp_gl_func_3089A144(ppu_context* ctx);
void recomp_gl_func_3089A1BC(ppu_context* ctx);
void recomp_gl_func_3089EB58(ppu_context* ctx);
void recomp_gl_func_3089F674(ppu_context* ctx);
void recomp_gl_func_308FC568(ppu_context* ctx);
void recomp_gl_func_3087DE98(ppu_context* ctx);
void recomp_gl_func_3087E378(ppu_context* ctx);
void recomp_gl_func_3087D2C0(ppu_context* ctx);
void recomp_gl_func_3087DC5C(ppu_context* ctx);
void recomp_gl_func_3087E1D0(ppu_context* ctx);
void recomp_gl_func_3088C6EC(ppu_context* ctx);
void recomp_gl_func_30754320(ppu_context* ctx);
void recomp_gl_func_30754CAC(ppu_context* ctx);
void recomp_gl_func_30753154(ppu_context* ctx);
void recomp_gl_func_30844414(ppu_context* ctx);
void recomp_gl_func_30753A00(ppu_context* ctx);
void recomp_gl_func_30844890(ppu_context* ctx);
void recomp_gl_func_3050E1B4(ppu_context* ctx);
void recomp_gl_func_304DAD04(ppu_context* ctx);
void recomp_gl_func_307CD558(ppu_context* ctx);
void recomp_gl_func_304DAD34(ppu_context* ctx);
void recomp_gl_func_307CCF04(ppu_context* ctx);
void recomp_gl_func_307CCEC8(ppu_context* ctx);
void recomp_gl_func_3084CAF8(ppu_context* ctx);
void recomp_gl_func_3084CAD4(ppu_context* ctx);
void recomp_gl_func_3084CD18(ppu_context* ctx);
void recomp_gl_func_3084DAC8(ppu_context* ctx);
void recomp_gl_func_3084D350(ppu_context* ctx);
void recomp_gl_func_30787458(ppu_context* ctx);
void recomp_gl_func_30787450(ppu_context* ctx);
void recomp_gl_func_307874E0(ppu_context* ctx);
void recomp_gl_func_307CF3C8(ppu_context* ctx);
void recomp_gl_func_307CD3F0(ppu_context* ctx);
void recomp_gl_func_304E8268(ppu_context* ctx);
void recomp_gl_func_304DAEE4(ppu_context* ctx);
void recomp_gl_func_304679A0(ppu_context* ctx);
void recomp_gl_func_304678B4(ppu_context* ctx);
void recomp_gl_func_30466F08(ppu_context* ctx);
void recomp_gl_func_30466F74(ppu_context* ctx);
void recomp_gl_func_30466FDC(ppu_context* ctx);
void recomp_gl_func_30467044(ppu_context* ctx);
void recomp_gl_func_30467294(ppu_context* ctx);
void recomp_gl_func_30463DB0(ppu_context* ctx);
void recomp_gl_func_30464284(ppu_context* ctx);
void recomp_gl_func_304651E8(ppu_context* ctx);
void recomp_gl_func_3046455C(ppu_context* ctx);
void recomp_gl_func_3084CB28(ppu_context* ctx);
void recomp_gl_func_3084DDCC(ppu_context* ctx);
void recomp_gl_func_3084D370(ppu_context* ctx);
void recomp_gl_func_306B20C0(ppu_context* ctx);
void recomp_gl_func_3018C620(ppu_context* ctx);
void recomp_gl_func_30244F50(ppu_context* ctx);
void recomp_gl_func_30244B70(ppu_context* ctx);
void recomp_gl_func_3024ADD4(ppu_context* ctx);
void recomp_gl_func_309569F0(ppu_context* ctx);
void recomp_gl_func_30207618(ppu_context* ctx);
void recomp_gl_func_304F8364(ppu_context* ctx);
void recomp_gl_func_307873F4(ppu_context* ctx);
void recomp_gl_func_307872C4(ppu_context* ctx);
}

namespace {
enum class Mode { Rust, Recompiled, Check };
Mode mode = Mode::Rust;                    /* set before the guest starts */
bool counting = false;

typedef void (*Recompiled)(ppu_context*);
typedef void (*Rust)(ppu_context*, const ShatteredGuestMemory*);

/* The frame clock also reads the timebase and sleeps. */
void rust_frame_time(ppu_context* ctx, const ShatteredGuestMemory* memory)
{
    shattered_ppu_00474ff0(ctx, memory, &shattered::kSystemOps);
}

/* Streaming leaves zones that there are not to the originals. That is worth
 * knowing: the game itself has no reason to ask for one. */
void call_original(ppu_context* ctx, uint32_t address)
{
    static std::atomic<unsigned> calls{0};
    if (calls.fetch_add(1, std::memory_order_relaxed) < 10)
        fprintf(stderr, "[rust] %08X(%08X, %08X, %08X) is left to the recompiled function, lr=%08X\n", address,
                (uint32_t)ctx->gpr[3], (uint32_t)ctx->gpr[4], (uint32_t)ctx->gpr[5], (uint32_t)ctx->lr);
    shattered::call_original(ctx, address);
}
constexpr ShatteredCallOps kCallOps = { shattered::call_indirect, shattered::call_direct, call_original };

/* The managers and the cameras call the engine and the rest of the game. */
template <void (*F)(ppu_context*, const ShatteredGuestMemory*, const ShatteredCallOps*)>
void calling(ppu_context* ctx, const ShatteredGuestMemory* memory) { F(ctx, memory, &kCallOps); }

/* AudioMgr's and the mixer's also sleep, and signal the SPUs. */
template <void (*F)(ppu_context*, const ShatteredGuestMemory*, const ShatteredCallOps*, const ShatteredSystemOps*)>
void calling_system(ppu_context* ctx, const ShatteredGuestMemory* memory) { F(ctx, memory, &kCallOps, &shattered::kSystemOps); }

/* The audio's sums only call the EBOOT. */
void call_from_audio(ppu_context* ctx, uint32_t address);
constexpr ShatteredCallOps kAudioCallOps = { shattered::call_indirect, call_from_audio, call_original };
template <void (*F)(ppu_context*, const ShatteredGuestMemory*, const ShatteredCallOps*)>
void calling_audio(ppu_context* ctx, const ShatteredGuestMemory* memory) { F(ctx, memory, &kAudioCallOps); }

/* How a function is checked. */
enum class Kind {
    ReadOnly,   /* both versions run on the game's memory */
    Words,      /* works on the 32-bit words at r3 + offset[], and nothing else */
    Writes,     /* writes what writes_of() says, reads anything */
    Vblank,     /* adds one to kVblankCount, under a reservation */
    Calls,      /* calls the engine: not checked, the original runs alone */
};
constexpr uint32_t kVblankCount = 0x007071E4u;

/* Which registers have to be the original's afterwards. */
enum class Registers {
    All,
    Kept,       /* the ones the ABI keeps */
    KeptR3,     /* and the result */
    KeptF1,
};

enum Id {
    kStrlen, kVblank, kMemcpy, kMemset, kMemcmp, kStrcpy, kStrncpy, kStrcmp, kStrncmp, kWcslen, kFrameTime, kPadData,
    kReadScalar, kReadFlag, kIncrementWord, kCopyScalar,
    kBarSubtract, kBarAdd, kBarSetCurrent, kBarDrain, kBarUpdate,
    kHealthInit, kHealthHeal, kHealthUpdate, kHealthRegenUpgrade, kHealthEnterState1, kHealthSetTotal, kHealthDamage, kHealthMessage,
    kStepOrient, kWrapYaw, kClampPitch, kCombatDistance, kRubberBandDistance, kCrawlNormal,
    kCameraLoad, kCameraReset, kCamera3rdReset, kLooseReset, kTransitionReset,
    kFocusOffset, kCrawlFocusOffset, kReplaceFive, kCrawlDropStart, kFinisherNo,
    kAddBinding, kAddBindingGroup, kSetEntryMask, kClearBindings, kButtonText, kReleasePads, kBaseBindingValue,
    kMenuButton, kGameButton, kPadHasInput, kMainMasks, kGameMasks, kMapGameplay,
    kSkillsLoadRows, kSkillsStoreRows, kSkillsSyncRecords, kSkillsSetTracked, kSkillsResetLevel, kSkillsIsTracked,
    kSkillsIsTrackedHere, kSkillsIsCharacterUpgrade, kSkillsUpgradeTier, kSkillsSetState, kSkillsUpdate,
    kSkillsCommit, kSkillsRevert, kSkillsExport, kSkillsLoadSave, kSkillsResetAll, kSkillsAwardVideos,
    kSkillsFormatProgress, kSkillsSendCancelAll, kSkillsSendAddProgress, kSkillsSendResetProgress,
    kSkillsSendSetState, kSkillsSendEndTimer, kSkillsSendPauseTimer, kSkillsSendResetTimer, kSkillsSendCancelTimer,
    kSkillsSendStartTimer, kSkillsMessage, kSkillsSendSetUpgrade, kSkillsAwardGallery,
    kStreamingGetCheckpoint, kStreamingGetCheckpointOrZero, kStreamingHasCheckpoint, kStreamingSetMainControl,
    kStreamingSetHudFlag, kStreamingSetLevelInfo, kStreamingClearStats, kStreamingStoreCheckpointStats,
    kStreamingStoreBothStats, kStreamingRestoreCheckpointStats, kStreamingRestoreLevelStats, kStreamingOnMessage,
    kStreamingEnterZone, kStreamingStartLoads, kStreamingOnPackageLoaded, kStreamingSetCheckpoint,
    kStreamingCheckpointForArea, kStreamingUpdateTriggers, kStreamingRemoveTriggers, kStreamingUpdateRangeObjects,
    kStreamingSetStart, kStreamingRestartLevel, kStreamingResetCheckpoints, kStreamingReloadCheckpoint,
    kStreamingSendCheckpointReached, kStreamingBroadcastCheckpoint,
    kReadStick, kYawTo, kPitchTo, kOrientTo, kTakeInput, kSetOrientation, kTrack, kFollowYaw, kFollowPitch, kRoll,
    kLoadThird, kThirdMessage, kThirdUpdate, kCombatMessage, kCombatUpdate, kRubberBandMessage, kRubberBandUpdate,
    kSwingLimits, kWebSwingUpdate, kSmoothNormal, kCrawlAlign, kCrawlStart, kCrawlPlace, kCrawlAim, kCrawlUpdate,
    kFocusUpdate, kInputTick, kInputBaseMessage, kInputMenuMessage, kInputGameMessage, kMenuBindingValue,
    kGameBindingValue,
    kAudioDryMatrixDiagonal, kAudioWetVectorFill, kAudioSpeakerPan, kAudioCurveEvaluate, kAudioBlendPaths,
    kAudioNearestPortal, kAudioPortalDistances, kAudioFindListenerEnvironment, kAudioCueAudibleGain, kAudioStreamGain,
    kAudioCategoryVolume, kAudioCueDoppler, kAudioCueVelocity, kAudioCueSetVelocity, kAudioCuePitchSum,
    kAudioCueVolumeProduct, kAudioEnvelopeEvaluate, kAudioEnvelopePitchStep, kAudioEnvelopeVolumeStep, kAudioCueFade,
    kAudioStreamPitch, kAudioCategoryPitch, kAudioCueGetVariable, kAudioCueSetVariable, kAudioFindCue,
    kAudioSetAllVolume, kAudioSetCategoryVolume, kAudioSetCueVolume, kAudioSetCuePitch, kAudioPushVolumePitch,
    kAudioStreamSet98, kAudioStreamSet9C, kAudioStreamSetA0, kAudioStreamSetB4, kAudioStreamSetB8, kAudioStreamSetBC,
    kAudioSelectRegion, kAudioPlayPositionDelta, kAudioNextSyncPoint, kAudioStreamsInStep, kAudioVoicePriority,
    kAudioRouteClear, kAudioRouteSet, kAudioSpuImageLayout, kAudioClampFloat,
    kAudioInitialize, kAudioThreadRun, kAudioDestructor, kAudioDeletingDestructor, kAudioDestroy,
    kAudioApplyStreamGains, kMixerConfigurePort, kMixerNeededMemory, kMixerSignalSpu,
    kMixerGenerateCallbacks,
    /* Fights: damage, statistics, the Scorpion, combos, and states. First what is checked. */
    kFightApplyModifier, kFightScaleDamage, kFightBeginRound, kFightRoundValue, kFightOneShotValue,
    kFightPickAttack, kFightBestRank, kFightSetComboHandle, kFightClearBlock, kFightResetStats,
    kFightStoreEssence, kFightCurrentState, kFightRequestedState, kFightRequestedStateToo,
    kFightScorpionOnHit, kFightCountDamage, kFightScorpionBaseOnHit, kFightSendAround,
    kFightScorerOnMessage, kFightFinishSequence, kFightPushMove, kFightClearSequence, kFightScoreSequence,
    kFightResetWeights, kFightMarkLanded, kFightEndCombo, kFightRefreshCombo, kFightMeterOnMessage,
    kFightIsMoveBlocked, kFightUpdateRank, kFightLandHit, kFightCollectEmblem, kFightDamageMetro,
    kFightIsAttackerAllowed, kFightSandOnHit, kFightRefreshSand, kFightHeavySandOnHit, kFightHeroOnHit,
    kFightWorkerOnHit, kFightSurvivorOnHit, kFightSetState, kFightStateOnMessage,
    kFunctions
};
const struct Function {
    const char* name; uint32_t address; Recompiled recompiled; Rust rust; Kind kind; int words; uint32_t offset[2];
    Registers registers = Registers::All;
} kFunction[kFunctions] = {
    { "strlen",         0x004BDE18u, recomp_func_004BDE18,    shattered_ppu_004bde18, Kind::ReadOnly, 0, {} },
    { "vblank",         0x0024C718u, recomp_func_0024C718,    shattered_ppu_0024c718, Kind::Vblank,   0, {} },
    { "memcpy",         0x004BA4ACu, recomp_func_004BA4AC,    shattered_ppu_004ba4ac, Kind::Writes,   0, {} },
    { "memset",         0x004DECCCu, recomp_func_004DECCC,    shattered_ppu_004deccc, Kind::Writes,   0, {} },
    { "memcmp",         0x004DEDA0u, recomp_func_004DEDA0,    shattered_ppu_004deda0, Kind::ReadOnly, 0, {} },
    { "strcpy",         0x004D522Cu, recomp_func_004D522C,    shattered_ppu_004d522c, Kind::Writes,   0, {} },
    { "strncpy",        0x004D5640u, recomp_func_004D5640,    shattered_ppu_004d5640, Kind::Writes,   0, {} },
    { "strcmp",         0x004D50D8u, recomp_func_004D50D8,    shattered_ppu_004d50d8, Kind::ReadOnly, 0, {} },
    { "strncmp",        0x004D547Cu, recomp_func_004D547C,    shattered_ppu_004d547c, Kind::ReadOnly, 0, {} },
    { "wcslen",         0x004BF8ECu, recomp_func_004BF8EC,    shattered_ppu_004bf8ec, Kind::ReadOnly, 0, {} },
    { "frame_time",     0x00474FF0u, recomp_func_00474FF0,    rust_frame_time,        Kind::Writes,   0, {} },
    { "pad_data",       0x002ACB48u, recomp_func_002ACB48,    shattered_ppu_002acb48, Kind::Writes,   0, {} },
    { "read_scalar",    0x30861958u, recomp_gl_func_30861958, shattered_ppu_30861958, Kind::ReadOnly, 0, {} },
    { "read_flag",      0x3075D284u, recomp_gl_func_3075D284, shattered_ppu_3075d284, Kind::ReadOnly, 0, {} },
    { "increment_word", 0x3084EFC0u, recomp_gl_func_3084EFC0, shattered_ppu_3084efc0, Kind::Words,    1, { 0x350 } },
    { "copy_scalar",    0x3087A820u, recomp_gl_func_3087A820, shattered_ppu_3087a820, Kind::Words,    2, { 0x1D8, 0x90 } },
    { "bar_subtract",   0x3054ADD8u, recomp_gl_func_3054ADD8, shattered_ppu_3054add8, Kind::Words,    2, { 0xC, 0x18 } },
    { "bar_add",        0x3054AE14u, recomp_gl_func_3054AE14, shattered_ppu_3054ae14, Kind::Words,    2, { 0x4, 0xC } },
    { "bar_set",        0x3054AE4Cu, recomp_gl_func_3054AE4C, shattered_ppu_3054ae4c, Kind::Words,    2, { 0x4, 0xC } },
    { "bar_drain",      0x3054AE70u, recomp_gl_func_3054AE70, shattered_ppu_3054ae70, Kind::Writes,   0, {} },
    { "bar_update",     0x3054AF48u, recomp_gl_func_3054AF48, shattered_ppu_3054af48, Kind::Writes,   0, {} },
    { "health_init",    0x3054C280u, recomp_gl_func_3054C280, calling<shattered_ppu_3054c280>, Kind::Calls, 0, {} },
    { "health_heal",    0x3054C528u, recomp_gl_func_3054C528, calling<shattered_ppu_3054c528>, Kind::Calls, 0, {} },
    { "health_update",  0x3054C8E0u, recomp_gl_func_3054C8E0, calling<shattered_ppu_3054c8e0>, Kind::Calls, 0, {} },
    { "health_regen",   0x3054CEB0u, recomp_gl_func_3054CEB0, calling<shattered_ppu_3054ceb0>, Kind::Calls, 0, {} },
    { "health_enter",   0x3054D1BCu, recomp_gl_func_3054D1BC, calling<shattered_ppu_3054d1bc>, Kind::Calls, 0, {} },
    { "health_set",     0x3054D210u, recomp_gl_func_3054D210, calling<shattered_ppu_3054d210>, Kind::Calls, 0, {} },
    { "health_damage",  0x3054D5C4u, recomp_gl_func_3054D5C4, calling<shattered_ppu_3054d5c4>, Kind::Calls, 0, {} },
    { "health_message", 0x3054DBE4u, recomp_gl_func_3054DBE4, calling<shattered_ppu_3054dbe4>, Kind::Calls, 0, {} },
    { "cam_step_orient",0x30874D60u, recomp_gl_func_30874D60, shattered_ppu_30874d60, Kind::Writes, 0, {}, Registers::Kept },
    { "cam_wrap_yaw",   0x30874EB0u, recomp_gl_func_30874EB0, shattered_ppu_30874eb0, Kind::Writes, 0, {}, Registers::Kept },
    { "cam_clamp_pitch",0x30874EF4u, recomp_gl_func_30874EF4, shattered_ppu_30874ef4, Kind::Writes, 0, {}, Registers::Kept },
    { "cam_combat_dist",0x30878E88u, recomp_gl_func_30878E88, shattered_ppu_30878e88, Kind::Writes, 0, {}, Registers::Kept },
    { "cam_rubber_dist",0x30899F98u, recomp_gl_func_30899F98, shattered_ppu_30899f98, Kind::Writes, 0, {}, Registers::Kept },
    { "cam_crawl_normal",0x3087D548u, recomp_gl_func_3087D548, shattered_ppu_3087d548, Kind::Writes, 0, {}, Registers::Kept },
    { "cam_load",       0x308732D4u, recomp_gl_func_308732D4, shattered_ppu_308732d4, Kind::Writes, 0, {}, Registers::Kept },
    { "cam_reset",      0x30873388u, recomp_gl_func_30873388, shattered_ppu_30873388, Kind::Writes, 0, {}, Registers::Kept },
    { "cam_reset_3rd",  0x308750F4u, recomp_gl_func_308750F4, shattered_ppu_308750f4, Kind::Writes, 0, {}, Registers::Kept },
    { "cam_reset_loose",0x30879FC0u, recomp_gl_func_30879FC0, shattered_ppu_30879fc0, Kind::Writes, 0, {}, Registers::Kept },
    { "cam_reset_trans",0x3087A634u, recomp_gl_func_3087A634, shattered_ppu_3087a634, Kind::Writes, 0, {}, Registers::Kept },
    { "cam_focus",      0x30871F10u, recomp_gl_func_30871F10, shattered_ppu_30871f10, Kind::Writes, 0, {}, Registers::Kept },
    { "cam_focus_crawl",0x308FC858u, recomp_gl_func_308FC858, shattered_ppu_308fc858, Kind::Writes, 0, {}, Registers::Kept },
    { "cam_five",       0x30871860u, recomp_gl_func_30871860, shattered_ppu_30871860, Kind::Writes, 0, {}, Registers::Kept },
    { "cam_drop_start", 0x30881F7Cu, recomp_gl_func_30881F7C, shattered_ppu_30881f7c, Kind::Writes, 0, {}, Registers::Kept },
    { "cam_finisher_no",0x308FD7B8u, recomp_gl_func_308FD7B8, shattered_ppu_308fd7b8, Kind::ReadOnly, 0, {}, Registers::KeptR3 },
    { "in_add_binding", 0x30753DB8u, recomp_gl_func_30753DB8, shattered_ppu_30753db8, Kind::Writes, 0, {}, Registers::Kept },
    { "in_add_group",   0x307550C4u, recomp_gl_func_307550C4, shattered_ppu_307550c4, Kind::Writes, 0, {}, Registers::Kept },
    { "in_set_mask",    0x30753E78u, recomp_gl_func_30753E78, shattered_ppu_30753e78, Kind::Writes, 0, {}, Registers::Kept },
    { "in_clear",       0x30755830u, recomp_gl_func_30755830, shattered_ppu_30755830, Kind::Writes, 0, {}, Registers::Kept },
    { "in_button_text", 0x30754C40u, recomp_gl_func_30754C40, shattered_ppu_30754c40, Kind::Writes, 0, {}, Registers::KeptR3 },
    { "in_release_pads",0x30754BC0u, recomp_gl_func_30754BC0, shattered_ppu_30754bc0, Kind::Writes, 0, {}, Registers::Kept },
    { "in_base_value",  0x30754C0Cu, recomp_gl_func_30754C0C, shattered_ppu_30754c0c, Kind::ReadOnly, 0, {}, Registers::KeptF1 },
    { "in_menu_button", 0x30752760u, recomp_gl_func_30752760, shattered_ppu_30752760, Kind::ReadOnly, 0, {}, Registers::KeptR3 },
    { "in_game_button", 0x30844868u, recomp_gl_func_30844868, shattered_ppu_30844868, Kind::ReadOnly, 0, {}, Registers::KeptR3 },
    { "in_pad_input",   0x307527A4u, recomp_gl_func_307527A4, shattered_ppu_307527a4, Kind::ReadOnly, 0, {}, Registers::KeptR3 },
    { "in_main_masks",  0x30751E58u, recomp_gl_func_30751E58, shattered_ppu_30751e58, Kind::Writes, 0, {}, Registers::Kept },
    { "in_game_masks",  0x308433CCu, recomp_gl_func_308433CC, shattered_ppu_308433cc, Kind::Writes, 0, {}, Registers::Kept },
    { "in_map_gameplay",0x30844A98u, recomp_gl_func_30844A98, shattered_ppu_30844a98, Kind::Writes, 0, {}, Registers::Kept },
    { "skills_load",      0x308F4EA8u, recomp_gl_func_308F4EA8, shattered_ppu_308f4ea8, Kind::Writes, 0, {}, Registers::Kept },
    { "skills_store",     0x308F4FE4u, recomp_gl_func_308F4FE4, shattered_ppu_308f4fe4, Kind::Writes, 0, {}, Registers::Kept },
    { "skills_sync",      0x308F63E8u, recomp_gl_func_308F63E8, shattered_ppu_308f63e8, Kind::Writes, 0, {}, Registers::Kept },
    { "skills_set_track", 0x308F6C10u, recomp_gl_func_308F6C10, shattered_ppu_308f6c10, Kind::Writes, 0, {}, Registers::Kept },
    { "skills_reset_lvl", 0x308F6DC0u, recomp_gl_func_308F6DC0, shattered_ppu_308f6dc0, Kind::Writes, 0, {}, Registers::Kept },
    { "skills_is_track",  0x308F6C74u, recomp_gl_func_308F6C74, shattered_ppu_308f6c74, Kind::ReadOnly, 0, {}, Registers::KeptR3 },
    { "skills_is_here",   0x308F6CACu, recomp_gl_func_308F6CAC, shattered_ppu_308f6cac, Kind::ReadOnly, 0, {}, Registers::KeptR3 },
    { "skills_is_char",   0x308F62C0u, recomp_gl_func_308F62C0, shattered_ppu_308f62c0, Kind::ReadOnly, 0, {}, Registers::KeptR3 },
    { "skills_tier",      0x308F69C4u, recomp_gl_func_308F69C4, shattered_ppu_308f69c4, Kind::ReadOnly, 0, {}, Registers::KeptR3 },
    { "skills_set_state", 0x308F73D0u, recomp_gl_func_308F73D0, calling<shattered_ppu_308f73d0>, Kind::Calls, 0, {} },
    { "skills_update",    0x308F869Cu, recomp_gl_func_308F869C, calling<shattered_ppu_308f869c>, Kind::Calls, 0, {} },
    { "skills_commit",    0x308F7008u, recomp_gl_func_308F7008, calling<shattered_ppu_308f7008>, Kind::Calls, 0, {} },
    { "skills_revert",    0x308F70C8u, recomp_gl_func_308F70C8, calling<shattered_ppu_308f70c8>, Kind::Calls, 0, {} },
    { "skills_export",    0x308F50D4u, recomp_gl_func_308F50D4, calling<shattered_ppu_308f50d4>, Kind::Calls, 0, {} },
    { "skills_load_save", 0x308F7E1Cu, recomp_gl_func_308F7E1C, calling<shattered_ppu_308f7e1c>, Kind::Calls, 0, {} },
    { "skills_reset_all", 0x308F71E0u, recomp_gl_func_308F71E0, calling<shattered_ppu_308f71e0>, Kind::Calls, 0, {} },
    { "skills_videos",    0x30427608u, recomp_gl_func_30427608, calling<shattered_ppu_30427608>, Kind::Calls, 0, {} },
    { "skills_format",    0x308F5430u, recomp_gl_func_308F5430, calling<shattered_ppu_308f5430>, Kind::Calls, 0, {} },
    { "skills_tx_3f2",    0x308F4E40u, recomp_gl_func_308F4E40, calling<shattered_ppu_308f4e40>, Kind::Calls, 0, {} },
    { "skills_tx_3e8",    0x308F5174u, recomp_gl_func_308F5174, calling<shattered_ppu_308f5174>, Kind::Calls, 0, {} },
    { "skills_tx_3e9",    0x308F5214u, recomp_gl_func_308F5214, calling<shattered_ppu_308f5214>, Kind::Calls, 0, {} },
    { "skills_tx_3ef",    0x308F5310u, recomp_gl_func_308F5310, calling<shattered_ppu_308f5310>, Kind::Calls, 0, {} },
    { "skills_tx_3ee",    0x308F53BCu, recomp_gl_func_308F53BC, calling<shattered_ppu_308f53bc>, Kind::Calls, 0, {} },
    { "skills_tx_3ec",    0x308F6AB4u, recomp_gl_func_308F6AB4, calling<shattered_ppu_308f6ab4>, Kind::Calls, 0, {} },
    { "skills_tx_3eb",    0x308F6B28u, recomp_gl_func_308F6B28, calling<shattered_ppu_308f6b28>, Kind::Calls, 0, {} },
    { "skills_tx_3ed",    0x308F6B9Cu, recomp_gl_func_308F6B9C, calling<shattered_ppu_308f6b9c>, Kind::Calls, 0, {} },
    { "skills_tx_3ea",    0x308F6D20u, recomp_gl_func_308F6D20, calling<shattered_ppu_308f6d20>, Kind::Calls, 0, {} },
    { "skills_message",   0x308F88A4u, recomp_gl_func_308F88A4, calling<shattered_ppu_308f88a4>, Kind::Calls, 0, {} },
    { "skills_tx_3f0",    0x308F56A4u, recomp_gl_func_308F56A4, calling<shattered_ppu_308f56a4>, Kind::Calls, 0, {} },
    { "skills_gallery",   0x308F97E0u, recomp_gl_func_308F97E0, calling<shattered_ppu_308f97e0>, Kind::Calls, 0, {} },
    { "ckpt_get",          0x308BBED0u, recomp_gl_func_308BBED0, shattered_ppu_308bbed0, Kind::ReadOnly, 0, {}, Registers::KeptR3 },
    { "ckpt_get_or_0",     0x308BC664u, recomp_gl_func_308BC664, shattered_ppu_308bc664, Kind::ReadOnly, 0, {}, Registers::KeptR3 },
    { "ckpt_has",          0x308BBEF8u, recomp_gl_func_308BBEF8, shattered_ppu_308bbef8, Kind::ReadOnly, 0, {}, Registers::KeptR3 },
    { "ckpt_control",      0x308BBEB8u, recomp_gl_func_308BBEB8, shattered_ppu_308bbeb8, Kind::Writes, 0, {}, Registers::Kept },
    { "ckpt_hud_flag",     0x308BBF44u, recomp_gl_func_308BBF44, shattered_ppu_308bbf44, Kind::Writes, 0, {}, Registers::Kept },
    { "level_info",        0x3082FEFCu, recomp_gl_func_3082FEFC, shattered_ppu_3082fefc, Kind::Writes, 0, {}, Registers::Kept },
    { "stats_clear",       0x3084C9D4u, recomp_gl_func_3084C9D4, shattered_ppu_3084c9d4, Kind::Writes, 0, {}, Registers::Kept },
    { "stats_store",       0x3084D188u, recomp_gl_func_3084D188, shattered_ppu_3084d188, Kind::Writes, 0, {}, Registers::Kept },
    { "stats_store_both",  0x3084D8D4u, recomp_gl_func_3084D8D4, shattered_ppu_3084d8d4, Kind::Writes, 0, {}, Registers::Kept },
    { "stats_restore",     0x3084D048u, recomp_gl_func_3084D048, shattered_ppu_3084d048, Kind::Writes, 0, {}, Registers::Kept },
    { "stats_restore_lvl", 0x3084CE6Cu, recomp_gl_func_3084CE6C, shattered_ppu_3084ce6c, Kind::Writes, 0, {}, Registers::Kept },
    { "zones_message",     0x307355D4u, recomp_gl_func_307355D4, calling<shattered_ppu_307355d4>, Kind::Calls, 0, {} },
    { "zones_enter",       0x307341E8u, recomp_gl_func_307341E8, calling<shattered_ppu_307341e8>, Kind::Calls, 0, {} },
    { "zones_start_loads", 0x3073384Cu, recomp_gl_func_3073384C, calling<shattered_ppu_3073384c>, Kind::Calls, 0, {} },
    { "zones_loaded",      0x307347ECu, recomp_gl_func_307347EC, calling<shattered_ppu_307347ec>, Kind::Calls, 0, {} },
    { "ckpt_set",          0x308BC77Cu, recomp_gl_func_308BC77C, calling<shattered_ppu_308bc77c>, Kind::Calls, 0, {} },
    { "ckpt_for_area",     0x308BCE08u, recomp_gl_func_308BCE08, calling<shattered_ppu_308bce08>, Kind::Calls, 0, {} },
    { "ckpt_triggers",     0x308BBFE4u, recomp_gl_func_308BBFE4, calling<shattered_ppu_308bbfe4>, Kind::Calls, 0, {} },
    { "ckpt_untrigger",    0x308BC1CCu, recomp_gl_func_308BC1CC, calling<shattered_ppu_308bc1cc>, Kind::Calls, 0, {} },
    { "ckpt_ranges",       0x308BC29Cu, recomp_gl_func_308BC29C, calling<shattered_ppu_308bc29c>, Kind::Calls, 0, {} },
    { "level_set_start",   0x30830D4Cu, recomp_gl_func_30830D4C, calling<shattered_ppu_30830d4c>, Kind::Calls, 0, {} },
    { "level_restart",     0x308BC594u, recomp_gl_func_308BC594, calling<shattered_ppu_308bc594>, Kind::Calls, 0, {} },
    { "ckpt_reset",        0x308BC6A4u, recomp_gl_func_308BC6A4, calling<shattered_ppu_308bc6a4>, Kind::Calls, 0, {} },
    { "ckpt_reload",       0x3083428Cu, recomp_gl_func_3083428C, calling<shattered_ppu_3083428c>, Kind::Calls, 0, {} },
    { "ckpt_tx_reached",   0x308BBCF0u, recomp_gl_func_308BBCF0, calling<shattered_ppu_308bbcf0>, Kind::Calls, 0, {} },
    { "ckpt_broadcast",    0x308BBD64u, recomp_gl_func_308BBD64, calling<shattered_ppu_308bbd64>, Kind::Calls, 0, {} },
    { "cam_read_stick",    0x30871438u, recomp_gl_func_30871438, calling<shattered_ppu_30871438>, Kind::Calls, 0, {} },
    { "cam_yaw_to",        0x30874FD0u, recomp_gl_func_30874FD0, calling<shattered_ppu_30874fd0>, Kind::Calls, 0, {} },
    { "cam_pitch_to",      0x3087500Cu, recomp_gl_func_3087500C, calling<shattered_ppu_3087500c>, Kind::Calls, 0, {} },
    { "cam_orient_to",     0x30877144u, recomp_gl_func_30877144, calling<shattered_ppu_30877144>, Kind::Calls, 0, {} },
    { "cam_take_input",    0x30877364u, recomp_gl_func_30877364, calling<shattered_ppu_30877364>, Kind::Calls, 0, {} },
    { "cam_set_orient",    0x30877908u, recomp_gl_func_30877908, calling<shattered_ppu_30877908>, Kind::Calls, 0, {} },
    { "cam_track",         0x30878130u, recomp_gl_func_30878130, calling<shattered_ppu_30878130>, Kind::Calls, 0, {} },
    { "cam_follow_yaw",    0x30876854u, recomp_gl_func_30876854, calling<shattered_ppu_30876854>, Kind::Calls, 0, {} },
    { "cam_follow_pitch",  0x30876A98u, recomp_gl_func_30876A98, calling<shattered_ppu_30876a98>, Kind::Calls, 0, {} },
    { "cam_roll",          0x308764A8u, recomp_gl_func_308764A8, calling<shattered_ppu_308764a8>, Kind::Calls, 0, {} },
    { "cam_load_3rd",      0x30876C5Cu, recomp_gl_func_30876C5C, calling<shattered_ppu_30876c5c>, Kind::Calls, 0, {} },
    { "cam_message",       0x30877C00u, recomp_gl_func_30877C00, calling<shattered_ppu_30877c00>, Kind::Calls, 0, {} },
    { "cam_update_3rd",    0x30878394u, recomp_gl_func_30878394, calling<shattered_ppu_30878394>, Kind::Calls, 0, {} },
    { "cam_message_cmbt",  0x30878D90u, recomp_gl_func_30878D90, calling<shattered_ppu_30878d90>, Kind::Calls, 0, {} },
    { "cam_update_combat", 0x308793D8u, recomp_gl_func_308793D8, calling<shattered_ppu_308793d8>, Kind::Calls, 0, {} },
    { "cam_message_band",  0x3089A144u, recomp_gl_func_3089A144, calling<shattered_ppu_3089a144>, Kind::Calls, 0, {} },
    { "cam_update_band",   0x3089A1BCu, recomp_gl_func_3089A1BC, calling<shattered_ppu_3089a1bc>, Kind::Calls, 0, {} },
    { "cam_swing_limits",  0x3089EB58u, recomp_gl_func_3089EB58, calling<shattered_ppu_3089eb58>, Kind::Calls, 0, {} },
    { "cam_update_swing",  0x3089F674u, recomp_gl_func_3089F674, calling<shattered_ppu_3089f674>, Kind::Calls, 0, {} },
    { "cam_smooth_normal", 0x308FC568u, recomp_gl_func_308FC568, calling<shattered_ppu_308fc568>, Kind::Calls, 0, {} },
    { "cam_crawl_align",   0x3087DE98u, recomp_gl_func_3087DE98, calling<shattered_ppu_3087de98>, Kind::Calls, 0, {} },
    { "cam_crawl_start",   0x3087E378u, recomp_gl_func_3087E378, calling<shattered_ppu_3087e378>, Kind::Calls, 0, {} },
    { "cam_crawl_place",   0x3087D2C0u, recomp_gl_func_3087D2C0, calling<shattered_ppu_3087d2c0>, Kind::Calls, 0, {} },
    { "cam_crawl_aim",     0x3087DC5Cu, recomp_gl_func_3087DC5C, calling<shattered_ppu_3087dc5c>, Kind::Calls, 0, {} },
    { "cam_update_crawl",  0x3087E1D0u, recomp_gl_func_3087E1D0, calling<shattered_ppu_3087e1d0>, Kind::Calls, 0, {} },
    { "cam_update_focus",  0x3088C6ECu, recomp_gl_func_3088C6EC, calling<shattered_ppu_3088c6ec>, Kind::Calls, 0, {} },
    { "in_tick",           0x30754320u, recomp_gl_func_30754320, calling<shattered_ppu_30754320>, Kind::Calls, 0, {} },
    { "in_message_base",   0x30754CACu, recomp_gl_func_30754CAC, calling<shattered_ppu_30754cac>, Kind::Calls, 0, {} },
    { "in_message_menu",   0x30753154u, recomp_gl_func_30753154, calling<shattered_ppu_30753154>, Kind::Calls, 0, {} },
    { "in_message_game",   0x30844414u, recomp_gl_func_30844414, calling<shattered_ppu_30844414>, Kind::Calls, 0, {} },
    { "in_menu_value",     0x30753A00u, recomp_gl_func_30753A00, calling<shattered_ppu_30753a00>, Kind::Calls, 0, {} },
    { "in_game_value",     0x30844890u, recomp_gl_func_30844890, calling<shattered_ppu_30844890>, Kind::Calls, 0, {} },
    { "au_dry_matrix_diagonal", 0x00094768u, recomp_func_00094768, shattered_ppu_00094768, Kind::Writes, 0, {}, Registers::Kept },
    { "au_wet_vector_fill", 0x000947E0u, recomp_func_000947E0, shattered_ppu_000947e0, Kind::Writes, 0, {}, Registers::Kept },
    { "au_speaker_pan", 0x00073218u, recomp_func_00073218, calling_audio<shattered_ppu_00073218>, Kind::Writes, 0, {}, Registers::Kept },
    { "au_curve_evaluate", 0x000738B8u, recomp_func_000738B8, shattered_ppu_000738b8, Kind::Writes, 0, {}, Registers::KeptF1 },
    { "au_blend_paths", 0x00073848u, recomp_func_00073848, shattered_ppu_00073848, Kind::Writes, 0, {}, Registers::Kept },
    { "au_nearest_portal", 0x000720C0u, recomp_func_000720C0, shattered_ppu_000720c0, Kind::Writes, 0, {}, Registers::KeptR3 },
    { "au_portal_distances", 0x00081AA4u, recomp_func_00081AA4, shattered_ppu_00081aa4, Kind::Writes, 0, {}, Registers::Kept },
    { "au_find_listener_environment", 0x00071F50u, recomp_func_00071F50, shattered_ppu_00071f50, Kind::Writes, 0, {}, Registers::KeptR3 },
    { "au_cue_audible_gain", 0x0007E868u, recomp_func_0007E868, shattered_ppu_0007e868, Kind::ReadOnly, 0, {}, Registers::KeptF1 },
    { "au_stream_gain", 0x0008A7C0u, recomp_func_0008A7C0, shattered_ppu_0008a7c0, Kind::Writes, 0, {}, Registers::KeptR3 },
    { "au_category_volume", 0x003E5130u, recomp_func_003E5130, shattered_ppu_003e5130, Kind::Writes, 0, {}, Registers::KeptR3 },
    { "au_cue_doppler", 0x0007CD98u, recomp_func_0007CD98, shattered_ppu_0007cd98, Kind::Writes, 0, {}, Registers::Kept },
    { "au_cue_velocity", 0x0007CF10u, recomp_func_0007CF10, shattered_ppu_0007cf10, Kind::Writes, 0, {}, Registers::Kept },
    { "au_cue_set_velocity", 0x0007ECC8u, recomp_func_0007ECC8, shattered_ppu_0007ecc8, Kind::Writes, 0, {}, Registers::Kept },
    { "au_cue_pitch_sum", 0x0007D238u, recomp_func_0007D238, shattered_ppu_0007d238, Kind::Writes, 0, {}, Registers::Kept },
    { "au_cue_volume_product", 0x0007D2D0u, recomp_func_0007D2D0, calling_audio<shattered_ppu_0007d2d0>, Kind::Writes, 0, {}, Registers::Kept },
    { "au_envelope_evaluate", 0x0007D3C0u, recomp_func_0007D3C0, shattered_ppu_0007d3c0, Kind::Writes, 0, {}, Registers::KeptF1 },
    { "au_envelope_pitch_step", 0x0007D470u, recomp_func_0007D470, shattered_ppu_0007d470, Kind::Writes, 0, {}, Registers::Kept },
    { "au_envelope_volume_step", 0x0007D500u, recomp_func_0007D500, shattered_ppu_0007d500, Kind::Writes, 0, {}, Registers::Kept },
    { "au_cue_fade", 0x00077768u, recomp_func_00077768, calling_audio<shattered_ppu_00077768>, Kind::Writes, 0, {}, Registers::KeptR3 },
    { "au_stream_pitch", 0x0008AAD8u, recomp_func_0008AAD8, calling_audio<shattered_ppu_0008aad8>, Kind::Writes, 0, {}, Registers::KeptR3 },
    { "au_category_pitch", 0x003E519Cu, recomp_func_003E519C, shattered_ppu_003e519c, Kind::Writes, 0, {}, Registers::KeptR3 },
    { "au_cue_get_variable", 0x0007E4D8u, recomp_func_0007E4D8, shattered_ppu_0007e4d8, Kind::ReadOnly, 0, {}, Registers::KeptF1 },
    { "au_cue_set_variable", 0x0007E3B8u, recomp_func_0007E3B8, shattered_ppu_0007e3b8, Kind::Writes, 0, {}, Registers::Kept },
    { "au_find_cue", 0x0006F5D0u, recomp_func_0006F5D0, shattered_ppu_0006f5d0, Kind::ReadOnly, 0, {}, Registers::KeptR3 },
    { "au_set_all_volume", 0x0006F4B4u, recomp_func_0006F4B4, shattered_ppu_0006f4b4, Kind::Writes, 0, {}, Registers::Kept },
    { "au_set_category_volume", 0x0006F388u, recomp_func_0006F388, shattered_ppu_0006f388, Kind::Writes, 0, {}, Registers::Kept },
    { "au_set_cue_volume", 0x000709E0u, recomp_func_000709E0, shattered_ppu_000709e0, Kind::Writes, 0, {}, Registers::Kept },
    { "au_set_cue_pitch", 0x00070968u, recomp_func_00070968, shattered_ppu_00070968, Kind::Writes, 0, {}, Registers::Kept },
    { "au_push_volume_pitch", 0x00087A04u, recomp_func_00087A04, shattered_ppu_00087a04, Kind::Writes, 0, {}, Registers::Kept },
    { "au_stream_set_98", 0x00089C94u, recomp_func_00089C94, shattered_ppu_00089c94, Kind::Writes, 0, {}, Registers::Kept },
    { "au_stream_set_9c", 0x00089CB4u, recomp_func_00089CB4, shattered_ppu_00089cb4, Kind::Writes, 0, {}, Registers::Kept },
    { "au_stream_set_a0", 0x00089CD4u, recomp_func_00089CD4, shattered_ppu_00089cd4, Kind::Writes, 0, {}, Registers::Kept },
    { "au_stream_set_b4", 0x00089CF4u, recomp_func_00089CF4, shattered_ppu_00089cf4, Kind::Writes, 0, {}, Registers::Kept },
    { "au_stream_set_b8", 0x00089D14u, recomp_func_00089D14, shattered_ppu_00089d14, Kind::Writes, 0, {}, Registers::Kept },
    { "au_stream_set_bc", 0x00089D34u, recomp_func_00089D34, shattered_ppu_00089d34, Kind::Writes, 0, {}, Registers::Kept },
    { "au_select_region", 0x00089E8Cu, recomp_func_00089E8C, shattered_ppu_00089e8c, Kind::Writes, 0, {}, Registers::Kept },
    { "au_play_position_delta", 0x00096444u, recomp_func_00096444, shattered_ppu_00096444, Kind::Writes, 0, {}, Registers::KeptR3 },
    { "au_next_sync_point", 0x0008A02Cu, recomp_func_0008A02C, shattered_ppu_0008a02c, Kind::ReadOnly, 0, {}, Registers::KeptR3 },
    { "au_streams_in_step", 0x00090868u, recomp_func_00090868, shattered_ppu_00090868, Kind::Writes, 0, {}, Registers::KeptR3 },
    { "au_voice_priority", 0x0008DF60u, recomp_func_0008DF60, shattered_ppu_0008df60, Kind::ReadOnly, 0, {}, Registers::KeptR3 },
    { "au_route_clear", 0x005036BCu, recomp_func_005036BC, shattered_ppu_005036bc, Kind::Writes, 0, {}, Registers::Kept },
    { "au_route_set", 0x00503808u, recomp_func_00503808, shattered_ppu_00503808, Kind::Writes, 0, {}, Registers::Kept },
    { "au_spu_image_layout", 0x0050A160u, recomp_func_0050A160, shattered_ppu_0050a160, Kind::Writes, 0, {}, Registers::KeptR3 },
    { "au_clamp_float", 0x00510644u, recomp_func_00510644, shattered_ppu_00510644, Kind::ReadOnly, 0, {}, Registers::KeptF1 },
    { "au_mgr_initialize", 0x00090380u, recomp_func_00090380, calling<shattered_ppu_00090380>, Kind::Calls, 0, {} },
    { "au_mgr_thread_run", 0x00090010u, recomp_func_00090010, calling_system<shattered_ppu_00090010>, Kind::Calls, 0, {} },
    { "au_mgr_destructor", 0x00090194u, recomp_func_00090194, calling_system<shattered_ppu_00090194>, Kind::Calls, 0, {} },
    { "au_mgr_delete", 0x00090314u, recomp_func_00090314, calling<shattered_ppu_00090314>, Kind::Calls, 0, {} },
    { "au_mgr_destroy", 0x00090358u, recomp_func_00090358, calling<shattered_ppu_00090358>, Kind::Calls, 0, {} },
    { "au_apply_gains", 0x00095CF0u, recomp_func_00095CF0, calling<shattered_ppu_00095cf0>, Kind::Calls, 0, {} },
    { "ms_configure_port", 0x004FBA78u, recomp_func_004FBA78, calling<shattered_ppu_004fba78>, Kind::Calls, 0, {} },
    { "ms_needed_memory", 0x004FBC60u, recomp_func_004FBC60, calling<shattered_ppu_004fbc60>, Kind::Calls, 0, {} },
    { "ms_signal_spu", 0x004FDA6Cu, recomp_func_004FDA6C, calling_system<shattered_ppu_004fda6c>, Kind::Calls, 0, {} },
    { "ms_callbacks", 0x004FBF40u, recomp_func_004FBF40, calling_system<shattered_ppu_004fbf40>, Kind::Calls, 0, {} },
    { "apply_mod", 0x3050E1B4u, recomp_gl_func_3050E1B4, shattered_ppu_3050e1b4, Kind::Writes, 0, {}, Registers::Kept },
    { "scorp_scale", 0x304DAD04u, recomp_gl_func_304DAD04, shattered_ppu_304dad04, Kind::ReadOnly, 0, {}, Registers::KeptR3 },
    { "scorp_round", 0x307CD558u, recomp_gl_func_307CD558, shattered_ppu_307cd558, Kind::Writes, 0, {}, Registers::Kept },
    { "scorp_value", 0x304DAD34u, recomp_gl_func_304DAD34, shattered_ppu_304dad34, Kind::ReadOnly, 0, {}, Registers::KeptF1 },
    { "scorp_one_shot", 0x307CCF04u, recomp_gl_func_307CCF04, shattered_ppu_307ccf04, Kind::Writes, 0, {}, Registers::KeptF1 },
    { "scorp_attack", 0x307CCEC8u, recomp_gl_func_307CCEC8, shattered_ppu_307ccec8, Kind::Writes, 0, {}, Registers::KeptR3 },
    { "stat_best_rank", 0x3084CAF8u, recomp_gl_func_3084CAF8, shattered_ppu_3084caf8, Kind::Writes, 0, {}, Registers::Kept },
    { "stat_handle", 0x3084CAD4u, recomp_gl_func_3084CAD4, shattered_ppu_3084cad4, Kind::Writes, 0, {}, Registers::Kept },
    { "stat_clear_copy", 0x3084CD18u, recomp_gl_func_3084CD18, shattered_ppu_3084cd18, Kind::Writes, 0, {}, Registers::Kept },
    { "stat_reset", 0x3084DAC8u, recomp_gl_func_3084DAC8, shattered_ppu_3084dac8, Kind::Writes, 0, {}, Registers::Kept },
    { "stat_essence", 0x3084D350u, recomp_gl_func_3084D350, shattered_ppu_3084d350, Kind::Writes, 0, {}, Registers::Kept },
    { "state_current", 0x30787458u, recomp_gl_func_30787458, shattered_ppu_30787458, Kind::ReadOnly, 0, {}, Registers::KeptR3 },
    { "state_requested", 0x30787450u, recomp_gl_func_30787450, shattered_ppu_30787450, Kind::ReadOnly, 0, {}, Registers::KeptR3 },
    { "state_requested_2", 0x307874E0u, recomp_gl_func_307874E0, shattered_ppu_307874e0, Kind::ReadOnly, 0, {}, Registers::KeptR3 },
    { "scorp_hit", 0x307CF3C8u, recomp_gl_func_307CF3C8, calling<shattered_ppu_307cf3c8>, Kind::Calls, 0, {} },
    { "scorp_count", 0x307CD3F0u, recomp_gl_func_307CD3F0, calling<shattered_ppu_307cd3f0>, Kind::Calls, 0, {} },
    { "scorp_base_hit", 0x304E8268u, recomp_gl_func_304E8268, calling<shattered_ppu_304e8268>, Kind::Calls, 0, {} },
    { "scorp_message", 0x304DAEE4u, recomp_gl_func_304DAEE4, calling<shattered_ppu_304daee4>, Kind::Calls, 0, {} },
    { "score_message", 0x304679A0u, recomp_gl_func_304679A0, calling<shattered_ppu_304679a0>, Kind::Calls, 0, {} },
    { "score_finish", 0x304678B4u, recomp_gl_func_304678B4, calling<shattered_ppu_304678b4>, Kind::Calls, 0, {} },
    { "score_push", 0x30466F08u, recomp_gl_func_30466F08, calling<shattered_ppu_30466f08>, Kind::Calls, 0, {} },
    { "score_clear", 0x30466F74u, recomp_gl_func_30466F74, calling<shattered_ppu_30466f74>, Kind::Calls, 0, {} },
    { "score_pay", 0x30466FDCu, recomp_gl_func_30466FDC, calling<shattered_ppu_30466fdc>, Kind::Calls, 0, {} },
    { "score_weights", 0x30467044u, recomp_gl_func_30467044, calling<shattered_ppu_30467044>, Kind::Calls, 0, {} },
    { "score_landed", 0x30467294u, recomp_gl_func_30467294, calling<shattered_ppu_30467294>, Kind::Calls, 0, {} },
    { "combo_end", 0x30463DB0u, recomp_gl_func_30463DB0, calling<shattered_ppu_30463db0>, Kind::Calls, 0, {} },
    { "combo_refresh", 0x30464284u, recomp_gl_func_30464284, calling<shattered_ppu_30464284>, Kind::Calls, 0, {} },
    { "combo_message", 0x304651E8u, recomp_gl_func_304651E8, calling<shattered_ppu_304651e8>, Kind::Calls, 0, {} },
    { "combo_blocked", 0x3046455Cu, recomp_gl_func_3046455C, calling<shattered_ppu_3046455c>, Kind::Calls, 0, {} },
    { "combo_rank", 0x3084CB28u, recomp_gl_func_3084CB28, calling<shattered_ppu_3084cb28>, Kind::Calls, 0, {} },
    { "combo_land_hit", 0x3084DDCCu, recomp_gl_func_3084DDCC, calling<shattered_ppu_3084ddcc>, Kind::Calls, 0, {} },
    { "emblem_collect", 0x3084D370u, recomp_gl_func_3084D370, calling<shattered_ppu_3084d370>, Kind::Calls, 0, {} },
    { "hit_metro", 0x306B20C0u, recomp_gl_func_306B20C0, calling<shattered_ppu_306b20c0>, Kind::Calls, 0, {} },
    { "hit_allowed", 0x3018C620u, recomp_gl_func_3018C620, calling<shattered_ppu_3018c620>, Kind::Calls, 0, {} },
    { "hit_sand", 0x30244F50u, recomp_gl_func_30244F50, calling<shattered_ppu_30244f50>, Kind::Calls, 0, {} },
    { "sand_looks", 0x30244B70u, recomp_gl_func_30244B70, calling<shattered_ppu_30244b70>, Kind::Calls, 0, {} },
    { "hit_heavy_sand", 0x3024ADD4u, recomp_gl_func_3024ADD4, calling<shattered_ppu_3024add4>, Kind::Calls, 0, {} },
    { "hit_hero", 0x309569F0u, recomp_gl_func_309569F0, calling<shattered_ppu_309569f0>, Kind::Calls, 0, {} },
    { "hit_worker", 0x30207618u, recomp_gl_func_30207618, calling<shattered_ppu_30207618>, Kind::Calls, 0, {} },
    { "hit_survivor", 0x304F8364u, recomp_gl_func_304F8364, calling<shattered_ppu_304f8364>, Kind::Calls, 0, {} },
    { "state_set", 0x307873F4u, recomp_gl_func_307873F4, calling<shattered_ppu_307873f4>, Kind::Calls, 0, {} },
    { "state_message", 0x307872C4u, recomp_gl_func_307872C4, calling<shattered_ppu_307872c4>, Kind::Calls, 0, {} },
};

/* ---- the sound device --------------------------------------------------- */
/* The game never asks whether there is one: it waits for the read index, and that
 * comes from the thread here. SDL only takes what the thread has ready. */
std::atomic<bool> rust_audio{false};       /* set before the guest starts */
std::atomic<bool> audio_running{false};
pthread_t audio_thread;

void print_audio()
{
    static std::atomic<uint64_t> last_blocks{0};
    static std::atomic<int64_t> last_time{0};
    const int64_t now = std::chrono::duration_cast<std::chrono::milliseconds>(std::chrono::steady_clock::now().time_since_epoch()).count();
    const uint64_t blocks = shattered_audio_blocks(), before = last_blocks.exchange(blocks);
    const int64_t ms = now - last_time.exchange(now);
    fprintf(stderr, "[rust audio] %llu blocks, %.1f a second, read index %u, loudest %.4f\n", (unsigned long long)blocks,
            before && ms > 0 ? (double)(blocks - before) * 1000.0 / (double)ms : 0.0,
            blocks ? (uint32_t)vm_read64(VM_AUDIO_BASE + 0x100000u) : 0u, (double)shattered_audio_take_peak());
}

void* audio_pump(void*)
{
#if defined(__APPLE__)
    pthread_setname_np("port rust audio");
    pthread_set_qos_class_self_np(QOS_CLASS_USER_INTERACTIVE, 0);
#endif
    while (audio_running.load(std::memory_order_acquire)) {
        const ShatteredGuestMemory memory = shattered::guest_memory();
        const auto now = std::chrono::steady_clock::now().time_since_epoch();
        const uint64_t wait = shattered_audio_pump(&memory, (uint64_t)std::chrono::duration_cast<std::chrono::nanoseconds>(now).count());
        if (wait) std::this_thread::sleep_for(std::chrono::nanoseconds(wait));
    }
    return nullptr;
}

#if RUST_AUDIO_SDL
SDL_AudioDeviceID audio_device = 0;
void audio_open()
{
    if (getenv("PS3_AUDIO_DISABLED")) return;
    SDL_AudioSpec want{};
    want.freq = 48000; want.format = AUDIO_F32SYS; want.channels = 2; want.samples = 256;
    want.callback = [](void*, Uint8* out, int bytes) { shattered_audio_read((float*)out, (uint32_t)bytes / 8); };
    if (SDL_InitSubSystem(SDL_INIT_AUDIO) == 0) audio_device = SDL_OpenAudioDevice(nullptr, 0, &want, nullptr, 0);
    if (!audio_device) { fprintf(stderr, "[rust audio] no device: %s\n", SDL_GetError()); return; }
    shattered_audio_set_device(1);
    SDL_PauseAudioDevice(audio_device, 0);
}
void audio_close()
{
    shattered_audio_set_device(0);
    if (audio_device) SDL_CloseAudioDevice(audio_device);      /* waits for the callback */
    audio_device = 0;
}
bool audio_has_device() { return audio_device != 0; }
#else
void audio_open() {}
void audio_close() {}
bool audio_has_device() { return false; }
#endif

uint32_t audio_init()
{
    /* All ports at once: which one is next is Rust's to know. */
    if (vm_commit(VM_AUDIO_BASE, VM_AUDIO_SIZE) != 0) {
        fprintf(stderr, "[rust audio] no memory for the rings: the runtime's own is used\n");
        rust_audio = false;
        return 1;
    }
    const uint32_t result = shattered_audio_init();
    if (result) return result;
    audio_open();
    audio_running = true;
    if (pthread_create(&audio_thread, nullptr, audio_pump, nullptr) != 0) {
        fprintf(stderr, "[rust audio] no thread: the runtime's own is used\n");
        audio_running = false;
        audio_close();
        shattered_audio_quit();
        rust_audio = false;
        return 1;
    }
    fprintf(stderr, "[rust audio] started, %s\n", audio_has_device() ? "with a device" : "silent");
    return 0;
}
uint32_t audio_quit()
{
    if (audio_running.exchange(false)) pthread_join(audio_thread, nullptr);
    audio_close();
    print_audio();
    const uint32_t result = shattered_audio_quit();
    fprintf(stderr, "[rust audio] ended\n");
    return result;
}

/* One of the seven imports. The game reads r2 back from its stack after an import,
 * and leaves it to the import to put it there. */
template <typename Call>
void audio_import(ppu_context* ctx, Recompiled recompiled, Call call)
{
    if (rust_audio) {
        const ShatteredGuestMemory memory = shattered::guest_memory();
        const uint32_t result = call(&memory, (uint32_t)ctx->gpr[3], (uint32_t)ctx->gpr[4]);
        if (rust_audio) {
            ctx->gpr[3] = (uint64_t)(int64_t)(int32_t)result;
            vm_write64((uint32_t)ctx->gpr[1] + 0x28, ctx->gpr[2]);
            return;
        }
    }
    recompiled(ctx);
}

/* ---- counts ------------------------------------------------------------- */
constexpr int kCallers = 4;
struct Stats {
    std::atomic<uint64_t> calls{0}, checked{0}, different{0};
    /* Return addresses: a direct call in the recompiled code sets lr first. */
    std::atomic<uint32_t> caller[kCallers]{};
    std::atomic<uint64_t> from[kCallers]{}, elsewhere{0};
} stats[kFunctions];

void count(Id id, const ppu_context* ctx)
{
    Stats& s = stats[id];
    s.calls.fetch_add(1, std::memory_order_relaxed);
    const uint32_t lr = (uint32_t)ctx->lr;
    for (int i = 0; i < kCallers; i++) {
        uint32_t seen = s.caller[i].load(std::memory_order_relaxed);
        if (!seen && s.caller[i].compare_exchange_strong(seen, lr, std::memory_order_relaxed)) seen = lr;
        if (seen == lr) { s.from[i].fetch_add(1, std::memory_order_relaxed); return; }
    }
    s.elsewhere.fetch_add(1, std::memory_order_relaxed);
}

void print_stats()
{
    for (int id = 0; id < kFunctions; id++) {
        const Stats& s = stats[id];
        char line[400];
        int n = snprintf(line, sizeof line, "[rust] %08X %s: %llu calls", kFunction[id].address, kFunction[id].name,
                         (unsigned long long)s.calls.load());
        if (mode == Mode::Check)
            n += snprintf(line + n, sizeof line - n, ", %llu checked, %llu different",
                          (unsigned long long)s.checked.load(), (unsigned long long)s.different.load());
        for (int i = 0; i < kCallers && s.caller[i].load(); i++)
            n += snprintf(line + n, sizeof line - n, "%s lr=%08X: %llu", i ? "," : "; from", s.caller[i].load(),
                          (unsigned long long)s.from[i].load());
        if (s.elsewhere.load()) snprintf(line + n, sizeof line - n, ", elsewhere: %llu", (unsigned long long)s.elsewhere.load());
        fprintf(stderr, "%s\n", line);
    }
    if (rust_audio) print_audio();
}

void* stats_thread(void* seconds)
{
#if defined(__APPLE__)
    pthread_setname_np("port rust stats");
#elif defined(__linux__)
    pthread_setname_np(pthread_self(), "port rust stats");   /* 15 characters, the most there can be */
#endif
    for (;;) { sleep((unsigned)(uintptr_t)seconds); print_stats(); }
    return nullptr;
}

/* ---- checks ------------------------------------------------------------- */

/* What the two register files differ in, for the report. */
const char* differing(const ppu_context& rust, const ppu_context& recompiled, char* text, size_t size)
{
    char name[24] = "another register";
    uint64_t a = 0, b = 0;
    const auto differ = [&](const char* format, int i, const void* x, const void* y, size_t bytes) {
        if (!memcmp(x, y, bytes)) return false;
        snprintf(name, sizeof name, format, i);
        memcpy(&a, x, bytes);
        memcpy(&b, y, bytes);
        return true;
    };
    bool found = false;
    for (int i = 0; i < 32 && !found; i++)
        found = differ("r%d", i, &rust.gpr[i], &recompiled.gpr[i], 8) || differ("f%d", i, &rust.fpr[i], &recompiled.fpr[i], 8);
    found = found || differ("cr", 0, &rust.cr, &recompiled.cr, 4) || differ("xer", 0, &rust.xer, &recompiled.xer, 4) ||
            differ("lr", 0, &rust.lr, &recompiled.lr, 8) || differ("ctr", 0, &rust.ctr, &recompiled.ctr, 8) ||
            differ("reserve_addr", 0, &rust.reserve_addr, &recompiled.reserve_addr, 8) ||
            differ("reserve_value", 0, &rust.reserve_value, &recompiled.reserve_value, 8);
    snprintf(text, size, found ? "%s (Rust %llX, recompiled %llX)" : "%s", name, (unsigned long long)a, (unsigned long long)b);
    return text;
}

/* Gives Rust's registers the scratch values of the original, if the function is
 * one of those where they are not compared. */
void forget_scratch(Id id, ppu_context* ours, const ppu_context& theirs)
{
    const Registers registers = kFunction[id].registers;
    if (registers == Registers::All) return;
    const uint64_t r3 = ours->gpr[3];
    const double f1 = ours->fpr[1];
    ours->gpr[0] = theirs.gpr[0];
    memcpy(&ours->gpr[3], &theirs.gpr[3], 10 * sizeof ours->gpr[0]);   /* r3 to r12 */
    memcpy(&ours->fpr[0], &theirs.fpr[0], 14 * sizeof ours->fpr[0]);   /* f0 to f13 */
    ours->cr = (ours->cr & 0x00FFF000u) | (theirs.cr & 0xFF000FFFu);
    ours->ctr = theirs.ctr;
    ours->xer = theirs.xer;
    if (registers == Registers::KeptR3) ours->gpr[3] = r3;
    if (registers == Registers::KeptF1) memcpy(&ours->fpr[1], &f1, sizeof f1);
}

struct Arguments {
    uint32_t r3, r4, r5;
    explicit Arguments(const ppu_context* c) : r3((uint32_t)c->gpr[3]), r4((uint32_t)c->gpr[4]), r5((uint32_t)c->gpr[5]) {}
};

void checked(Id id, const char* difference, const Arguments& a, const ppu_context& rust, const ppu_context* ctx)
{
    Stats& s = stats[id];
    s.checked.fetch_add(1, std::memory_order_relaxed);
    if (difference && s.different.fetch_add(1) < 20)
        fprintf(stderr, "[rust] %s(%08X, %08X, %08X) DIFFERS in %s: Rust r3=%llX, recompiled r3=%llX, lr=%08X\n", kFunction[id].name,
                a.r3, a.r4, a.r5, difference, (unsigned long long)rust.gpr[3], (unsigned long long)ctx->gpr[3], (uint32_t)ctx->lr);
}

/* Runs the original, and returns the registers as it left them. At any time,
 * another thread that stores to a word this one has reserved marks the
 * reservation as broken (PPU_RESV_INVALID in the runtime): in ctx, so that must
 * not be looked at again later. If it is marked by now, that is not the
 * function's doing, and Rust gets the mark too. */
ppu_context run_original(Id id, ppu_context* ctx, ppu_context* ours)
{
    constexpr uint64_t kBroken = 0x100000000ull;
    kFunction[id].recompiled(ctx);
    ppu_context theirs;
    memcpy(&theirs, ctx, sizeof theirs);
    if (theirs.reserve_addr == kBroken) ours->reserve_addr = kBroken;
    return theirs;
}

/* For functions that do not write guest memory: both versions run on it. */
void check_read_only(Id id, ppu_context* ctx)
{
    ppu_context ours;
    memcpy(&ours, ctx, sizeof ours);
    const Arguments arguments(ctx);
    const ShatteredGuestMemory memory = shattered::guest_memory();
    kFunction[id].rust(&ours, &memory);
    const ppu_context theirs = run_original(id, ctx, &ours);
    forget_scratch(id, &ours, theirs);
    char text[120];
    checked(id, memcmp(&ours, &theirs, sizeof ours) ? differing(ours, theirs, text, sizeof text) : nullptr, arguments, ours, ctx);
}

/* Copies of the parts of guest memory a function writes. Rust runs on these
 * while such a function is checked, so the game's memory is only written once,
 * by the original. Writes elsewhere are counted as stray and dropped; reads
 * elsewhere see the game's memory, or are stray and read 0 if it is closed. */
struct Window { uint32_t address; uint64_t size; bool written; std::vector<uint8_t> copy; };
struct Shadow {
    std::vector<Window> windows;
    bool closed = false;
    unsigned stray = 0;
    /* What the timebase says while the frame clock is checked. */
    uint64_t times[2]{};
    int looks = 0;
};
/* Only set while Rust runs on it: the original may call into the game again. */
thread_local Shadow* shadow;

uint8_t* shadow_byte(uint32_t address)
{
    for (Window& w : shadow->windows)
        if (address - w.address < w.size) return &w.copy[address - w.address];
    return nullptr;
}
/* Byte by byte, as an access can cross the edge of a window. */
template <class T> T shadow_read(uint64_t address)
{
    T value = 0;
    for (unsigned i = 0; i < sizeof(T); i++) {
        const uint32_t at = (uint32_t)address + i;
        const uint8_t* b = shadow_byte(at);
        if (!b && shadow->closed) shadow->stray++;
        value = (T)((uint64_t)value << 8 | (b ? *b : shadow->closed ? 0 : vm_read8(at)));
    }
    return value;
}
template <class T> void shadow_write(uint64_t address, T value)
{
    for (unsigned i = 0; i < sizeof(T); i++) {
        if (uint8_t* b = shadow_byte((uint32_t)address + i)) *b = (uint8_t)(value >> 8 * (sizeof(T) - 1 - i));
        else shadow->stray++;
    }
}
int shadow_store_conditional32(uint64_t address, uint32_t expected, uint32_t value)
{
    if (!shadow_byte((uint32_t)address)) { shadow->stray++; return 1; }   /* "succeeds", so nothing loops */
    if (shadow_read<uint32_t>(address) != expected) return 0;
    shadow_write(address, value);
    return 1;
}
constexpr ShatteredMemoryOps kShadowOps = {
    shadow_read<uint8_t>, shadow_read<uint16_t>, shadow_read<uint32_t>, shadow_read<uint64_t>,
    shadow_write<uint8_t>, shadow_write<uint16_t>, shadow_write<uint32_t>, shadow_write<uint64_t>,
    shadow_store_conditional32,
};
/* No direct ranges: every access goes through the functions above. */
constexpr ShatteredGuestMemory kShadowMemory = { nullptr, 0, 0, 0, 0, &kShadowOps, shattered::kStoreGuards };

/* The times the original saw, and no second sleep. */
uint64_t shadow_timebase() { return shadow->times[shadow->looks++ ? 1 : 0]; }
void shadow_syscall(ppu_context* ctx) { ctx->gpr[3] = 0; }
constexpr ShatteredSystemOps kShadowSystem = { shadow_timebase, shadow_syscall };

/* Powers and sines have no effect, so both versions may ask for them. Turning the
 * speakers has one: the original has done that by now, and said so in the flag
 * Rust looks at. If it is set again, somebody else did in between. */
void call_from_audio(ppu_context* ctx, uint32_t address)
{
    constexpr uint32_t kUpdateSpeakers = 0x00072C58u;
    Shadow* const s = shadow;
    if (s && address == kUpdateSpeakers) { s->stray++; return; }
    shadow = nullptr;                       /* it is the game's own code again */
    shattered::call_direct(ctx, address);
    shadow = s;
}

void run_on_shadow(Id id, Shadow* s, ppu_context* ours)
{
    shadow = s;
    if (id == kFrameTime) shattered_ppu_00474ff0(ours, &kShadowMemory, &kShadowSystem);
    else kFunction[id].rust(ours, &kShadowMemory);
    shadow = nullptr;
}

/* Where the cameras' functions write, from r3. */
struct Span { uint32_t offset, size; };
std::vector<Span> camera_writes(Id id)
{
    /* What every reset writes. */
    constexpr Span kReset = { 0xB8, 0x2C }, kKeepsPitch = { 0x2BD, 1 }, kOrbit = { 0x238, 0x24 }, kDistance = { 0x1D0, 0x14 };
    switch (id) {
    case kStepOrient:         return { { 0x274, 0xC }, { 0x288, 4 }, { 0x2BC, 1 }, { 0x2BE, 1 } };
    case kWrapYaw:            return { { 0x274, 4 } };
    case kClampPitch:         return { { 0x278, 4 }, { 0x284, 4 } };
    case kCombatDistance:     return { kDistance };
    case kRubberBandDistance: return { kDistance, { 0x2E0, 4 } };
    case kCrawlNormal:        return { { 0x164, 0x30 } };
    case kCameraLoad:         return { kReset, { 0x90, 0xC } };
    case kCameraReset:        return { kReset };
    case kCamera3rdReset:     return { kReset, kKeepsPitch, kOrbit };
    case kLooseReset:         return { kReset, kKeepsPitch, kOrbit, { 0x2D0, 0xC } };
    case kTransitionReset:    return { kReset, kKeepsPitch, kOrbit, { 0x2C8, 4 } };
    case kCrawlDropStart:     return { { 0x90, 4 }, { 0x9C, 4 }, { 0x2C4, 0x30 } };
    default:                  return {};
    }
}

/* The input managers' tables. */
constexpr uint32_t kInputState = 0x30A9AA38u, kInputLayouts = 0x30AA0204u;
void input_writes(Id id, const ppu_context* ctx, std::vector<Window>* w)
{
    const uint32_t count = vm_read32(kInputState + 4), players = vm_read32(kInputState + 8);
    const uint32_t only = (uint32_t)ctx->gpr[id == kMapGameplay ? 4 : 3];
    const bool everyone = id == kSetEntryMask || id == kMainMasks || id == kGameMasks;
    if (id == kReleasePads) {
        w->push_back({ players, (uint64_t)count * 0x10, true, {} });
        return;
    }
    for (uint32_t player = 0; player < count && player < 8; player++)
        if (everyone || player == only)
            w->push_back({ vm_read32(players + 0x10 * player + 0xC), 0x4F * 0x30, true, {} });
    if (!everyone) w->push_back({ kInputState + 0x34, 4 + 800 * 0x1C, true, {} });   /* how many bindings, and all of them */
    if (id == kMapGameplay) w->push_back({ kInputLayouts + 4 * only, 4, true, {} });
}

/* The skills manager: its challenges and upgrades, and both records of them. */
void skills_writes(Id id, const ppu_context* ctx, std::vector<Window>* w)
{
    constexpr uint32_t kRecords = 0x30AB4BB8u, kCheckpoint = 0x30AB8128u, kRecordsSize = 180 * 0xC;
    constexpr uint32_t kChallenges = 0x30AB5428u, kChallengesSize = 180 * 0x40;
    constexpr uint32_t kUpgrades = 0x30AB8998u, kUpgradesSize = 109 * 0x1C;
    const uint32_t challenge = (uint32_t)ctx->gpr[3];
    if (id == kSkillsStoreRows || id == kSkillsSyncRecords) w->push_back({ kRecords, kRecordsSize, true, {} });
    if (id == kSkillsSyncRecords) w->push_back({ kCheckpoint, kRecordsSize, true, {} });
    if (id == kSkillsLoadRows || id == kSkillsResetLevel) w->push_back({ kChallenges, kChallengesSize, true, {} });
    if (id == kSkillsResetLevel) w->push_back({ kUpgrades, kUpgradesSize, true, {} });
    if (id == kSkillsSetTracked && challenge != 0xFFFFFFFFu) w->push_back({ kChallenges + 0x40 * challenge + 4, 1, true, {} });
}

/* Checkpoints: the statistics, now, at the checkpoint and at the start of the
 * level, and a few words. */
void streaming_writes(Id id, const ppu_context* ctx, std::vector<Window>* w)
{
    constexpr uint32_t kLive = 0x30AAF9A0u, kStart = 0x30AAFD2Cu, kCheckpoint = 0x30AB00A8u, kSize = 0x37C;
    constexpr uint32_t kEssence = 0x30AB0424u, kSavedHealth = 0x30A2AF3Cu, kCounts = 0x30AB05C8u;
    const uint32_t r3 = (uint32_t)ctx->gpr[3];
    const auto writes = [w](uint32_t base, std::initializer_list<Span> spans) {
        for (const Span& s : spans) w->push_back({ base + s.offset, s.size, true, {} });
    };
    switch (id) {
    case kStreamingSetMainControl: writes(0x30A2B3A0u, { { 0, 4 } }); break;
    case kStreamingSetLevelInfo:   writes(0x30AA6E1Cu, { { 0, 6 } }); break;
    case kStreamingSetHudFlag:
        writes(0x30AB05DCu, { { 0, 1 } });
        writes(vm_read32(0x30A24E5Cu) > 10 ? vm_read32(0x30AA0404u) : 0u - 10 * 0xAC, { { 10 * 0xAC + 0xA4, 1 } });
        break;
    case kStreamingStoreBothStats: writes(kStart, { { 0, kSize } }); [[fallthrough]];
    case kStreamingStoreCheckpointStats: writes(kCheckpoint, { { 0, kSize } }); break;
    case kStreamingRestoreLevelStats:
        writes(kCheckpoint, { { 0, kSize } });
        writes(kLive, { { 0xC, 0x324 }, { 0x350, 4 }, { 0x368, 0x10 }, { 0x37C, 8 } });
        writes(kCounts, { { 0, 0xC } });
        [[fallthrough]];
    case kStreamingRestoreCheckpointStats:
        writes(kEssence, { { 0, 4 } });
        writes(kSavedHealth, { { 0, 4 } });
        writes(kLive, { { 0x330, 25 }, { 0x34C, 4 }, { 0x384, 8 } });
        break;
    case kStreamingClearStats:   /* always called with 0: the first of one */
        writes(kSavedHealth + 4 * r3, { { 0, 8 } });
        writes(kLive + 0x324 * r3, { { 0xC, 0x324 } });
        writes(kLive + 0x19 * r3, { { 0x330, 25 } });
        writes(kLive + 4 * r3, { { 0x34C, 0x14 }, { 0x368, 0x24 } });
        writes(kLive, { { 0x360, 8 } });
        writes(kCounts, { { 0, 0xC } });
        break;
    default: break;
    }
}

/* Fights: an actor's numbers, the Scorpion, and the level's statistics. */
void fight_writes(Id id, const ppu_context* ctx, std::vector<Window>* w)
{
    constexpr uint32_t kLive = 0x30AAF9A0u, kLevelState = 0x30A2AF30u, kLevelTime = 0x30AB05C8u;
    const uint32_t r3 = (uint32_t)ctx->gpr[3], r4 = (uint32_t)ctx->gpr[4];
    const auto writes = [w](uint32_t base, std::initializer_list<Span> spans) {
        for (const Span& s : spans) w->push_back({ base + s.offset, s.size, true, {} });
    };
    switch (id) {
    case kFightApplyModifier:  writes(r4, { { 0, 0x4C } }); break;
    case kFightBeginRound:
        writes(r3, { { 0x57C, 8 }, { 0x588, 0x10 }, { 0x1160, 4 }, { 0x1290, 4 }, { 0x1298, 4 }, { 0x12AC, 4 }, { 0x1304, 4 }, { 0x1334, 4 } });
        break;
    case kFightOneShotValue:   writes(r3, { { 0x1334, 4 } }); break;
    case kFightPickAttack:     writes(r3, { { 0x570, 4 } }); break;
    case kFightBestRank:       writes(kLive + 0x350 + 4 * r4, { { 0, 4 } }); break;
    case kFightSetComboHandle: writes(kLevelState + 0x14 + 4 * r4, { { 0, 4 } }); break;
    case kFightClearBlock:     writes(r3, { { 0, 0x37C } }); break;
    case kFightResetStats:
        writes(kLive, { { 0, 0x38C }, { 0xA84, 4 } });
        writes(kLevelState, { { 0, 0x1C } });
        writes(kLevelTime, { { 0, 0xC } });
        break;
    case kFightStoreEssence:   writes(kLive, { { 0x38C, 4 }, { 0x708, 4 } }); break;
    default: break;
    }
}

/* The audio: a few fields of what the arguments point at. */
void audio_writes(Id id, const ppu_context* ctx, std::vector<Window>* w)
{
    uint32_t r[10];
    for (int i = 0; i < 10; i++) r[i] = (uint32_t)ctx->gpr[i];
    const uint32_t object = r[3];
    const auto writes = [w](uint32_t base, std::initializer_list<Span> spans) {
        for (const Span& s : spans) {
            bool known = false;             /* an object can be there twice */
            for (const Window& other : *w) known |= other.address == base + s.offset;
            if (!known) w->push_back({ base + s.offset, s.size, true, {} });
        }
    };
    /* The frames of Rust's and of what it calls. */
    const auto stack = [&] { w->push_back({ r[1] - 0x100, 0x120, false, {} }); };
    const auto list = [](uint32_t first, uint32_t next, auto&& use) {
        for (int i = 0; first && i < 100000; i++, first = vm_read32(first + next)) use(first);
    };
    const auto cues = [&](auto&& use) {     /* of the manager at r3 */
        const uint32_t buckets = vm_read32(object + 0x38), count = vm_read32(object + 0x3C);
        for (uint32_t i = 0; i < count && i < 100000; i++) list(vm_read32(buckets + 4 * i), 0x1C, use);
    };
    const auto category = [](uint32_t stream) -> uint32_t {
        const uint32_t cue = vm_read32(stream + 0x40), first = cue ? vm_read32(cue + 0x1E0) : 0, second = cue ? vm_read32(cue + 0x120) : 0;
        const uint32_t found = first ? vm_read32(first + 8) : 0;
        return found || !second ? found : vm_read32(second + 0x58);
    };
    switch (id) {
    case kAudioDryMatrixDiagonal: writes(object, { { 0, 0x100 } }); break;
    case kAudioWetVectorFill:     writes(object, { { 0, 0x20 } }); break;
    case kAudioSpeakerPan:        writes(r[4], { { 0, 4 * (r[7] < 7 ? 7 : r[7]) } }); stack(); break;
    case kAudioCurveEvaluate:     writes(r[5], { { 0, 4 } }); break;
    case kAudioBlendPaths:        writes(r[7], { { 0, 0xC } }); writes(r[8], { { 0, 4 } }); break;
    case kAudioNearestPortal:     writes(r[7], { { 0, 4 } }); writes(r[8], { { 0, 0xC } }); writes(r[9], { { 0, 4 } }); break;
    case kAudioPortalDistances: {
        const uint32_t nodes = vm_read32(object + 0x18), size = 0x2C * vm_read32(object + 0x24);
        writes(nodes, { { 0, size + 0x2C } });
        list(vm_read32(nodes + size + 0x28), 0xC, [&](uint32_t edge) { writes(edge, { { 4, 4 } }); });
        break;
    }
    case kAudioFindListenerEnvironment: writes(r[4], { { 0, 4 } }); break;
    case kAudioStreamGain:
        writes(object, { { 0x1C, 0xC }, { 0x34, 8 } });
        if (const uint32_t c = category(object)) writes(c, { { 0x40, 2 }, { 0x50, 4 }, { 0x58, 4 }, { 0x70, 4 } });
        break;
    case kAudioStreamPitch:
        writes(object, { { 0x28, 8 }, { 0x3C, 4 } });
        if (const uint32_t c = category(object)) writes(c, { { 0x64, 2 }, { 0x6C, 4 } });
        stack();
        break;
    case kAudioCategoryVolume:    writes(object, { { 0x40, 2 }, { 0x50, 4 }, { 0x58, 4 } }); break;
    case kAudioCategoryPitch:     writes(object, { { 0x64, 2 }, { 0x6C, 4 } }); break;
    case kAudioCueDoppler:        writes(object, { { 0xE8, 2 }, { 0xF8, 4 } }); break;
    case kAudioCueVelocity:       writes(object, { { 0, 4 }, { 0x68, 0x18 } }); break;
    case kAudioCueSetVelocity:    writes(object, { { 0, 4 }, { 0x74, 0xC }, { 0x1DC, 4 } }); break;
    case kAudioCuePitchSum:       writes(object, { { 0, 4 }, { 0xE8, 2 }, { 0xF0, 4 } }); break;
    case kAudioCueVolumeProduct:  writes(object, { { 0, 4 }, { 0x8C, 2 }, { 0x94, 4 } }); stack(); break;
    case kAudioEnvelopeEvaluate:  writes(r[4], { { 0x14, 4 } }); break;
    case kAudioEnvelopePitchStep:
    case kAudioEnvelopeVolumeStep: {
        const bool pitch = id == kAudioEnvelopePitchStep;
        const uint32_t envelope = object + (pitch ? 0x178 : 0x158);
        writes(envelope, { { 0, 1 }, { 0x14, 4 } });
        for (const uint32_t stream : { vm_read32(envelope + 4), vm_read32(object + 0x15C) })
            if (stream) writes(stream, { { pitch ? 0xB0u : 0x90u, 2 }, { pitch ? 0xBCu : 0xA0u, 4 } });
        break;
    }
    case kAudioCueFade:           writes(r[4], { { 0, 4 } }); stack(); break;
    case kAudioCueSetVariable:
        writes(object, { { 0, 4 } });
        for (const uint32_t first : { 0x1B8u, 0x1BCu, 0x1C0u })
            list(vm_read32(object + first), 0x18, [&](uint32_t variable) {
                if (vm_read32(variable) == r[4]) writes(variable, { { 4, 0xC } });
            });
        break;
    case kAudioSetAllVolume:
    case kAudioSetCategoryVolume: cues([&](uint32_t cue) { writes(cue, { { 0x8C, 2 }, { 0x90, 4 } }); }); break;
    case kAudioSetCueVolume:
    case kAudioSetCuePitch: {
        const uint32_t revision = id == kAudioSetCueVolume ? 0x8C : 0xE8, wanted = vm_read32(r[4] + 4);
        cues([&](uint32_t cue) { if (vm_read32(cue + 0x10C) == wanted) writes(cue, { { revision, 2 }, { revision + 4, 4 } }); });
        break;
    }
    case kAudioPushVolumePitch:
        writes(r[4], { { 0x14, 8 } });
        for (const uint32_t at : { 0xCu, 0x10u })
            if (const uint32_t cue = vm_read32(r[4] + at)) writes(cue, { { 0x8C, 2 }, { 0x90, 4 }, { 0xE8, 2 }, { 0xEC, 4 } });
        break;
    case kAudioStreamSet98:       writes(object, { { 0x90, 2 }, { 0x98, 4 } }); break;
    case kAudioStreamSet9C:       writes(object, { { 0x90, 2 }, { 0x9C, 4 } }); break;
    case kAudioStreamSetA0:       writes(object, { { 0x90, 2 }, { 0xA0, 4 } }); break;
    case kAudioStreamSetB4:       writes(object, { { 0xB0, 2 }, { 0xB4, 4 } }); break;
    case kAudioStreamSetB8:       writes(object, { { 0xB0, 2 }, { 0xB8, 4 } }); break;
    case kAudioStreamSetBC:       writes(object, { { 0xB0, 2 }, { 0xBC, 4 } }); break;
    case kAudioSelectRegion:
        writes(object, { { 0x88, 4 } });
        if (const uint32_t region = vm_read32(object + 0x84)) writes(region, { { 0x20, 8 } });
        break;
    case kAudioPlayPositionDelta: writes(object, { { 0xC0, 8 } }); break;
    case kAudioStreamsInStep:     writes(object, { { 0xC, 0x10 } }); break;
    case kAudioRouteClear:
    case kAudioRouteSet: {
        const uint32_t table = vm_read32(0x00834298u);
        writes(table + 0x40 * r[4] + (uint32_t)((int32_t)object >> 3), { { 0, 1 } });
        writes(table + 0x800 + 4 * r[4], { { 0, 4 } });
        break;
    }
    case kAudioSpuImageLayout:    writes(r[4], { { 0, 0x1C } }); break;
    default: break;                         /* the others only read */
    }
}

/* The memory a function may write, from its arguments. */
std::vector<Window> writes_of(Id id, const ppu_context* ctx)
{
    const Function& f = kFunction[id];
    const uint32_t r3 = (uint32_t)ctx->gpr[3], stack = (uint32_t)ctx->gpr[1];
    std::vector<Window> w;
    if (f.kind == Kind::Words) {
        for (int i = 0; i < f.words; i++) w.push_back({ r3 + f.offset[i], 4, true, {} });
    } else if (id == kMemcpy || id == kMemset) {
        w.push_back({ r3, ctx->gpr[5], true, {} });
    } else if (id == kStrncpy) {
        w.push_back({ r3, (uint32_t)ctx->gpr[5], true, {} });
    } else if (id == kStrcpy) {
        uint64_t size = 1;
        while (size < 0x100000 && vm_read8((uint32_t)ctx->gpr[4] + (uint32_t)size - 1)) size++;
        w.push_back({ r3, size, true, {} });
    } else if (id == kFrameTime) {
        w.push_back({ stack - 0xA0, 0xB8, true, {} });
        w.push_back({ r3 + 0x2B0, 0x24, true, {} });
        /* Not written, but frame_rate.cpp can change the limits during the sleep. */
        w.push_back({ 0x00474FE0u, 0x10, false, {} });
    } else if (id == kPadData) {
        w.push_back({ stack - 0x50, 0x50, true, {} });
        w.push_back({ vm_read32(vm_read32(r3 + 8) + 4 * (uint32_t)ctx->gpr[4]), 0x60, true, {} });
    } else if (id == kBarDrain || id == kBarUpdate) {
        w.push_back({ r3, 0x24, true, {} });
        w.push_back({ stack - 0x120, 0x138, true, {} });
    } else if (id == kFocusOffset || id == kCrawlFocusOffset || id == kButtonText) {
        w.push_back({ (uint32_t)ctx->gpr[4], 0xC, true, {} });
    } else if (id == kReplaceFive) {
        w.push_back({ (uint32_t)ctx->gpr[4], 4, true, {} });
    } else if (id >= kFightApplyModifier) {
        fight_writes(id, ctx, &w);
    } else if (id >= kAudioDryMatrixDiagonal) {
        audio_writes(id, ctx, &w);
    } else if (id >= kStreamingGetCheckpoint) {
        streaming_writes(id, ctx, &w);
    } else if (id >= kSkillsLoadRows) {
        skills_writes(id, ctx, &w);
    } else if (id >= kAddBinding) {
        input_writes(id, ctx, &w);
    } else {
        for (const Span& s : camera_writes(id)) w.push_back({ r3 + s.offset, s.size, true, {} });
    }
    return w;
}

/* For functions that write: the original on the game, then Rust on copies of
 * what the memory was before. */
void check_writes(Id id, ppu_context* ctx)
{
    const Function& f = kFunction[id];
    const ShatteredGuestMemory memory = shattered::guest_memory();
    Shadow s;
    s.closed = f.kind == Kind::Words;
    s.windows = writes_of(id, ctx);
    for (Window& w : s.windows) {
        /* Not all ordinary memory: reading it could do something. */
        if (w.size && (w.size > (uint64_t)memory.direct_read_span ||
                       !vm_mm_in(memory.direct_read_span, w.address, (uint32_t)w.size))) { f.recompiled(ctx); return; }
        w.copy.assign(memory.base + w.address, memory.base + w.address + w.size);
    }
    ppu_context ours;
    memcpy(&ours, ctx, sizeof ours);
    const Arguments arguments(ctx);
    const ppu_context theirs = run_original(id, ctx, &ours);   /* the only writes to the game's memory */
    if (id == kFrameTime) {
        /* The last time it saw is in the object. The first is the same unless it
         * slept: then its frame, just below the stack now, still has the ticks
         * between the two. Without a sleep the same slot has the time that was
         * missing, which is none. A lower half of 0 would be asked for again. */
        const uint64_t last = vm_read64(arguments.r3 + 0x2B8), slot = vm_read64((uint32_t)ours.gpr[1] - 0xA0 + 0x70);
        s.times[0] = (int64_t)slot > 0 ? last - slot : last;
        s.times[1] = (uint32_t)last ? last : 1;
    }
    run_on_shadow(id, &s, &ours);
    forget_scratch(id, &ours, theirs);
    char text[120];
    const char* difference = memcmp(&ours, &theirs, sizeof ours) ? differing(ours, theirs, text, sizeof text) : nullptr;
    for (const Window& w : s.windows) {
        const uint8_t* game = memory.base + w.address;
        if (!w.written || !w.size || !memcmp(w.copy.data(), game, w.size)) continue;
        uint64_t first = 0, bytes = 0;
        for (uint64_t i = w.size; i-- > 0;)
            if (w.copy[i] != game[i]) { first = i; bytes++; }
        snprintf(text, sizeof text, "%llu bytes it leaves, first at %08X (Rust %02X, recompiled %02X)", (unsigned long long)bytes,
                 w.address + (uint32_t)first, w.copy[first], game[first]);
        /* Rust copied what is there now: another thread wrote it after the original had read it. */
        if (id == kMemcpy && w.size == arguments.r5 && !memcmp(w.copy.data(), memory.base + (uint32_t)arguments.r4, w.size))
            snprintf(text, sizeof text, "%llu bytes, because the source changed meanwhile", (unsigned long long)bytes);
        difference = text;
    }
    if (s.stray) difference = "the memory it uses";
    checked(id, difference, arguments, ours, ctx);
}

/* The vblank handler counts while the game's frame end zeroes the counter on
 * another thread, so the count cannot be copied beforehand: it could change
 * before the original reads it. The original runs first, once; its reservation
 * says which count it saw, and Rust is given that one. */
void check_vblank(Id id, ppu_context* ctx)
{
    ppu_context ours;
    memcpy(&ours, ctx, sizeof ours);
    const Arguments arguments(ctx);
    kFunction[id].recompiled(ctx);          /* the only increment */
    const uint32_t seen = __builtin_bswap32((uint32_t)ctx->reserve_value);
    Shadow s;
    s.closed = true;
    s.windows.push_back({ kVblankCount, 4, true, std::vector<uint8_t>(4) });
    memcpy(s.windows[0].copy.data(), &seen, 4);
    run_on_shadow(id, &s, &ours);
    char text[120];
    const char* difference = memcmp(&ours, ctx, sizeof ours) ? differing(ours, *ctx, text, sizeof text) : nullptr;
    const uint32_t stored = __builtin_bswap32((uint32_t)ctx->gpr[5]);
    if (s.stray) difference = "the memory it uses";
    if (!difference && memcmp(s.windows[0].copy.data(), &stored, 4)) difference = "the count it stores";
    checked(id, difference, arguments, ours, ctx);
}

inline void replaced(Id id, ppu_context* ctx)
{
    const Function& f = kFunction[id];
    if (__builtin_expect(counting, 0)) count(id, ctx);
    if (__builtin_expect(mode == Mode::Rust, 1)) {
        const ShatteredGuestMemory memory = shattered::guest_memory();
        f.rust(ctx, &memory);
    } else if (mode == Mode::Recompiled || f.kind == Kind::Calls) {
        f.recompiled(ctx);
    } else if (f.kind == Kind::ReadOnly) {
        check_read_only(id, ctx);
    } else if (f.kind == Kind::Vblank) {
        check_vblank(id, ctx);
    } else {
        check_writes(id, ctx);
    }
}

/* ---- SPURS jobs --------------------------------------------------------- */

struct SpursJob {
    uint64_t hash;
    const char* does;
    bool without_neon;                    /* on by default without NEON, too */
    bool on = false;
    std::atomic<uint64_t> ran{0}, left{0}, failed{0};
    std::atomic<int> last_left{0};        /* why the recompiled job ran instead */
};
SpursJob spurs_job[] = {
    { SHATTERED_SPURS_84AB28AB, "mesh", false },
    { SHATTERED_SPURS_8BA47F48, "store a word", true },
    { SHATTERED_SPURS_1744C81F, "send an event", true },
    { SHATTERED_SPURS_659A236B, "count a guard down", true },
    { SHATTERED_SPURS_491C48D0, "copy memory", true },
    { SHATTERED_SPURS_F65B77DD, "fragment constants", true },
    { SHATTERED_SPURS_2FED1CAA, "visibility", false },
    { SHATTERED_SPURS_106D6DD6, "inflate", true },
    { SHATTERED_SPURS_52340253, "RSX state and draws", true },
    { SHATTERED_SPURS_16900ED7, "move particles", false },
    { SHATTERED_SPURS_989F9A66, "particle sprites", false },
    { SHATTERED_SPURS_9811847F, "trail", false },
    { SHATTERED_SPURS_FD5B897D, "more RSX draws", true },
    { SHATTERED_SPURS_4928F3BB, "move trails", false },
    { SHATTERED_SPURS_BE9F0B01, "blend poses", false },
    { SHATTERED_SPURS_9FDE3AD8, "play clips", true },
    { SHATTERED_SPURS_1ED5B24D, "contacts", true },
};
bool spurs_on = false, spurs_float_rz = false;
std::atomic<uint64_t> spurs_other{0};     /* jobs with no version of ours, or turned off */

/* The library's callbacks. Transfers, reservations and mailboxes are those of the
 * recompiled jobs: the same functions, the same lock, the same notifications. */
int32_t spurs_transfer(void* host, uint8_t* ls, const shattered_spurs_transfer* t)
{
    return ps3_spurs_host_transfer(host, ls, t->command, t->local, t->address, t->size, t->tag);
}
void spurs_wait(void* host, uint32_t) { ps3_spurs_host_yield(host); }

/* On the thread that would run the recompiled job. */
int spurs_dispatch(uint64_t hash, const ps3_spurs_rust_job* job, void* host)
{
    SpursJob* ours = nullptr;
    for (SpursJob& j : spurs_job)
        if (j.hash == hash) { ours = &j; break; }
    /* The library has one local store for each thread. */
    static thread_local bool inside = false;
    if (!ours || !ours->on || inside) { spurs_other.fetch_add(1, std::memory_order_relaxed); return 0; }

    shattered_spurs_job run{};
    run.vm_base = job->vm_base;
    run.vm_size = 1ull << 32;
    run.job_ea = job->job_ea;
    run.job_size = job->job_desc_size;
    run.spu_number = job->spu_number;
    run.spurs_ea = job->spurs_ea;
    run.float_rz = spurs_float_rz;
    shattered_spurs_host with{};
    with.dma.user = host;
    with.dma.transfer = spurs_transfer;
    /* ordered_put: `transfer` stores the words a waiting RSX reads last. wait and
     * acknowledge_stall: a transfer is complete when it returns. */
    with.dma.ring_full = spurs_wait;
    with.get_line = ps3_spurs_host_get_line;
    with.put_line_conditional = ps3_spurs_host_put_line_conditional;
    with.in_mbox_count = ps3_spurs_host_in_mbox_count;
    with.out_mbox = ps3_spurs_host_out_mbox;
    with.out_intr_mbox = ps3_spurs_host_out_intr_mbox;
    with.in_mbox = ps3_spurs_host_in_mbox;

    int32_t result = SHATTERED_SPURS_UNKNOWN_JOB;
    inside = true;
    const bool ran = shattered_spurs_try_run(hash, &run, &with, &result) != 0;
    inside = false;
    if (!ran && result < SHATTERED_SPURS_STARTED) {
        ours->last_left.store(result, std::memory_order_relaxed);
        ours->left.fetch_add(1, std::memory_order_relaxed);
        return 0;
    }
    ours->ran.fetch_add(1, std::memory_order_relaxed);
    if (result != SHATTERED_SPURS_OK) {
        /* It ended halfway. What it has done is done, so the recompiled job may not
         * do it again. */
        const uint64_t n = ours->failed.fetch_add(1, std::memory_order_relaxed) + 1;
        if (n <= 20 || n % 1000 == 0)
            fprintf(stderr, "[rust spurs] ERROR %d: job %08X (%s) at %08X ended halfway, #%llu. It is not run again.\n",
                    (int)result, (unsigned)(hash >> 32), ours->does, job->job_ea, (unsigned long long)n);
    }
    return 1;
}

void print_spurs()
{
    uint64_t ran = 0, left = 0, failed = 0;
    for (const SpursJob& j : spurs_job) { ran += j.ran.load(); left += j.left.load(); failed += j.failed.load(); }
    fprintf(stderr, "[rust spurs] %llu jobs in Rust, %llu fell back, %llu ended halfway, %llu without a Rust version or off\n",
            (unsigned long long)ran, (unsigned long long)left, (unsigned long long)failed, (unsigned long long)spurs_other.load());
    for (const SpursJob& j : spurs_job) {
        char why[24] = "";
        if (j.left.load()) snprintf(why, sizeof why, " (last: %d)", j.last_left.load());
        fprintf(stderr, "[rust spurs]   %08X %-19s %s hits=%llu fallbacks=%llu%s errors=%llu\n", (unsigned)(j.hash >> 32), j.does,
                j.on ? "on " : "off", (unsigned long long)j.ran.load(), (unsigned long long)j.left.load(), why,
                (unsigned long long)j.failed.load());
    }
}

void* spurs_stats_thread(void* seconds)
{
#if defined(__APPLE__)
    pthread_setname_np("port rust spurs");
#elif defined(__linux__)
    pthread_setname_np(pthread_self(), "port rust spurs");
#endif
    for (;;) { sleep((unsigned)(uintptr_t)seconds); print_spurs(); }
    return nullptr;
}

void start_spurs()
{
#if defined(__aarch64__) || defined(__ARM_NEON)
    const bool neon = true;
#else
    const bool neon = false;
#endif
    const char* const e = getenv("PORT_RUST_SPURS");
    int on = 0;
    if (e && !strncmp(e, "only:", 5)) {
        for (const char* p = e + 5; *p;) {
            char* end = nullptr;
            const unsigned long name = strtoul(p, &end, 16);
            bool known = false;
            if (end - p == 8)
                for (SpursJob& j : spurs_job)
                    if ((uint32_t)(j.hash >> 32) == name) { on += !j.on; j.on = known = true; }
            const size_t length = strcspn(p, ",");
            if (!known) fprintf(stderr, "[rust spurs] PORT_RUST_SPURS: no job %.*s\n", (int)length, p);
            p += length;
            if (*p) p++;
        }
    } else if (!e || strcmp(e, "0")) {
        const bool all = neon || (e && !strcmp(e, "all"));
        for (SpursJob& j : spurs_job) { j.on = all || j.without_neon; on += j.on; }
    }
    /* As spu_channels.c reads it. */
    const char* const rz = getenv("SPU_FLOAT_RZ");
    spurs_float_rz = rz && !strcmp(rz, "1");
    spurs_on = on > 0;
    fprintf(stderr, "[rust spurs] %d of %d SPURS jobs in Rust%s\n", on, (int)(sizeof spurs_job / sizeof *spurs_job),
            neon ? ", with NEON" : "");
    if (!spurs_on) return;
    ps3_spurs_set_rust_dispatch(spurs_dispatch);
    const char* const log = getenv("PORT_RUST_SPURS_LOG");
    const int seconds = log ? atoi(log) == 1 ? 10 : atoi(log) : 0;
    if (seconds > 0) {
        pthread_t t;
        if (!pthread_create(&t, nullptr, spurs_stats_thread, (void*)(uintptr_t)seconds)) pthread_detach(t);
    }
}

void start(const char*)
{
    if (const char* e = getenv("PORT_RUST"))
        mode = !strcmp(e, "0") ? Mode::Recompiled : !strcmp(e, "check") ? Mode::Check : Mode::Rust;
    if (const char* e = getenv("PORT_RUST_AUDIO")) rust_audio = !strcmp(e, "1");
    const char* e = getenv("PORT_RUST_STATS");
    const int seconds = e ? atoi(e) : mode == Mode::Check ? 10 : 0;
    counting = seconds > 0 || mode == Mode::Check;
    fprintf(stderr, "[rust] %d functions replaced, mode: %s\n", (int)kFunctions,
            mode == Mode::Rust ? "Rust" : mode == Mode::Recompiled ? "recompiled" : "check");
    if (seconds > 0) { pthread_t t; pthread_create(&t, nullptr, stats_thread, (void*)(uintptr_t)seconds); pthread_detach(t); }
    start_spurs();
}
void stop()
{
    if (spurs_on) print_spurs();
    if (counting) print_stats();
    else if (rust_audio) print_audio();
}
const bool registered = [] {
    PortExtensionCallbacks c{}; c.start = start; c.stop = stop; return port_extension_register(&c) == 0; }();
}  // namespace

/* EBOOT. The vblank handler is only reached through frame_rate.cpp, which
 * calls it at 30 fps and counts by itself at every other rate. */
void func_004BDE18(ppu_context* ctx) { replaced(kStrlen, ctx); }
void func_0024C718(ppu_context* ctx) { replaced(kVblank, ctx); }
void func_004BA4AC(ppu_context* ctx) { replaced(kMemcpy, ctx); }
void func_004DECCC(ppu_context* ctx) { replaced(kMemset, ctx); }
void func_004DEDA0(ppu_context* ctx) { replaced(kMemcmp, ctx); }
void func_004D522C(ppu_context* ctx) { replaced(kStrcpy, ctx); }
void func_004D5640(ppu_context* ctx) { replaced(kStrncpy, ctx); }
void func_004D50D8(ppu_context* ctx) { replaced(kStrcmp, ctx); }
void func_004D547C(ppu_context* ctx) { replaced(kStrncmp, ctx); }
void func_004BF8EC(ppu_context* ctx) { replaced(kWcslen, ctx); }
/* Reads the shortest frame from guest memory on every call: frame_rate.cpp sets it. */
void func_00474FF0(ppu_context* ctx) { replaced(kFrameTime, ctx); }
void func_002ACB48(ppu_context* ctx) { replaced(kPadData, ctx); }
/* Audio. */
void func_00094768(ppu_context* ctx) { replaced(kAudioDryMatrixDiagonal, ctx); }
void func_000947E0(ppu_context* ctx) { replaced(kAudioWetVectorFill, ctx); }
void func_00073218(ppu_context* ctx) { replaced(kAudioSpeakerPan, ctx); }
void func_000738B8(ppu_context* ctx) { replaced(kAudioCurveEvaluate, ctx); }
void func_00073848(ppu_context* ctx) { replaced(kAudioBlendPaths, ctx); }
void func_000720C0(ppu_context* ctx) { replaced(kAudioNearestPortal, ctx); }
void func_00081AA4(ppu_context* ctx) { replaced(kAudioPortalDistances, ctx); }
void func_00071F50(ppu_context* ctx) { replaced(kAudioFindListenerEnvironment, ctx); }
void func_0007E868(ppu_context* ctx) { replaced(kAudioCueAudibleGain, ctx); }
void func_0008A7C0(ppu_context* ctx) { replaced(kAudioStreamGain, ctx); }
void func_003E5130(ppu_context* ctx) { replaced(kAudioCategoryVolume, ctx); }
void func_0007CD98(ppu_context* ctx) { replaced(kAudioCueDoppler, ctx); }
void func_0007CF10(ppu_context* ctx) { replaced(kAudioCueVelocity, ctx); }
void func_0007ECC8(ppu_context* ctx) { replaced(kAudioCueSetVelocity, ctx); }
void func_0007D238(ppu_context* ctx) { replaced(kAudioCuePitchSum, ctx); }
void func_0007D2D0(ppu_context* ctx) { replaced(kAudioCueVolumeProduct, ctx); }
void func_0007D3C0(ppu_context* ctx) { replaced(kAudioEnvelopeEvaluate, ctx); }
void func_0007D470(ppu_context* ctx) { replaced(kAudioEnvelopePitchStep, ctx); }
void func_0007D500(ppu_context* ctx) { replaced(kAudioEnvelopeVolumeStep, ctx); }
void func_00077768(ppu_context* ctx) { replaced(kAudioCueFade, ctx); }
void func_0008AAD8(ppu_context* ctx) { replaced(kAudioStreamPitch, ctx); }
void func_003E519C(ppu_context* ctx) { replaced(kAudioCategoryPitch, ctx); }
void func_0007E4D8(ppu_context* ctx) { replaced(kAudioCueGetVariable, ctx); }
void func_0007E3B8(ppu_context* ctx) { replaced(kAudioCueSetVariable, ctx); }
void func_0006F5D0(ppu_context* ctx) { replaced(kAudioFindCue, ctx); }
void func_0006F4B4(ppu_context* ctx) { replaced(kAudioSetAllVolume, ctx); }
void func_0006F388(ppu_context* ctx) { replaced(kAudioSetCategoryVolume, ctx); }
void func_000709E0(ppu_context* ctx) { replaced(kAudioSetCueVolume, ctx); }
void func_00070968(ppu_context* ctx) { replaced(kAudioSetCuePitch, ctx); }
void func_00087A04(ppu_context* ctx) { replaced(kAudioPushVolumePitch, ctx); }
void func_00089C94(ppu_context* ctx) { replaced(kAudioStreamSet98, ctx); }
void func_00089CB4(ppu_context* ctx) { replaced(kAudioStreamSet9C, ctx); }
void func_00089CD4(ppu_context* ctx) { replaced(kAudioStreamSetA0, ctx); }
void func_00089CF4(ppu_context* ctx) { replaced(kAudioStreamSetB4, ctx); }
void func_00089D14(ppu_context* ctx) { replaced(kAudioStreamSetB8, ctx); }
void func_00089D34(ppu_context* ctx) { replaced(kAudioStreamSetBC, ctx); }
void func_00089E8C(ppu_context* ctx) { replaced(kAudioSelectRegion, ctx); }
void func_00096444(ppu_context* ctx) { replaced(kAudioPlayPositionDelta, ctx); }
void func_0008A02C(ppu_context* ctx) { replaced(kAudioNextSyncPoint, ctx); }
void func_00090868(ppu_context* ctx) { replaced(kAudioStreamsInStep, ctx); }
void func_0008DF60(ppu_context* ctx) { replaced(kAudioVoicePriority, ctx); }
void func_005036BC(ppu_context* ctx) { replaced(kAudioRouteClear, ctx); }
void func_00503808(ppu_context* ctx) { replaced(kAudioRouteSet, ctx); }
void func_0050A160(ppu_context* ctx) { replaced(kAudioSpuImageLayout, ctx); }
void func_00510644(ppu_context* ctx) { replaced(kAudioClampFloat, ctx); }
/* AudioMgr, and the mixer loop. Its thread stays in the second one until the end. */
void func_00090380(ppu_context* ctx) { replaced(kAudioInitialize, ctx); }
void func_00090010(ppu_context* ctx) { replaced(kAudioThreadRun, ctx); }
void func_00090194(ppu_context* ctx) { replaced(kAudioDestructor, ctx); }
void func_00090314(ppu_context* ctx) { replaced(kAudioDeletingDestructor, ctx); }
void func_00090358(ppu_context* ctx) { replaced(kAudioDestroy, ctx); }
void func_00095CF0(ppu_context* ctx) { replaced(kAudioApplyStreamGains, ctx); }
void func_004FBA78(ppu_context* ctx) { replaced(kMixerConfigurePort, ctx); }
void func_004FBC60(ppu_context* ctx) { replaced(kMixerNeededMemory, ctx); }
void func_004FDA6C(ppu_context* ctx) { replaced(kMixerSignalSpu, ctx); }
void func_004FBF40(ppu_context* ctx) { replaced(kMixerGenerateCallbacks, ctx); }
/* The sound device: cellAudio's Init, Quit, PortOpen, PortClose, PortStart, PortStop
 * and GetPortConfig. */
void func_005ACFD8(ppu_context* ctx) { audio_import(ctx, recomp_func_005ACFD8, [](auto*, uint32_t, uint32_t) { return audio_init(); }); }
void func_005AD078(ppu_context* ctx) { audio_import(ctx, recomp_func_005AD078, [](auto*, uint32_t, uint32_t) { return audio_quit(); }); }
void func_005AD098(ppu_context* ctx) { audio_import(ctx, recomp_func_005AD098, shattered_audio_port_open); }
void func_005ACFF8(ppu_context* ctx) { audio_import(ctx, recomp_func_005ACFF8, [](auto*, uint32_t port, uint32_t) { return shattered_audio_port_close(port); }); }
void func_005AD058(ppu_context* ctx) { audio_import(ctx, recomp_func_005AD058, [](auto*, uint32_t port, uint32_t) { return shattered_audio_port_start(port); }); }
void func_005AD018(ppu_context* ctx) { audio_import(ctx, recomp_func_005AD018, [](auto*, uint32_t port, uint32_t) { return shattered_audio_port_stop(port); }); }
void func_005AD038(ppu_context* ctx) { audio_import(ctx, recomp_func_005AD038, shattered_audio_port_config); }
/* GameLogic.sprx */
void gl_func_30861958(ppu_context* ctx) { replaced(kReadScalar, ctx); }
void gl_func_3075D284(ppu_context* ctx) { replaced(kReadFlag, ctx); }
void gl_func_3084EFC0(ppu_context* ctx) { replaced(kIncrementWord, ctx); }
void gl_func_3087A820(ppu_context* ctx) { replaced(kCopyScalar, ctx); }
/* HealthBar */
void gl_func_3054ADD8(ppu_context* ctx) { replaced(kBarSubtract, ctx); }
void gl_func_3054AE14(ppu_context* ctx) { replaced(kBarAdd, ctx); }
void gl_func_3054AE4C(ppu_context* ctx) { replaced(kBarSetCurrent, ctx); }
void gl_func_3054AE70(ppu_context* ctx) { replaced(kBarDrain, ctx); }
void gl_func_3054AF48(ppu_context* ctx) { replaced(kBarUpdate, ctx); }
/* Cameras. input_map.mm finds their updates in gl_function_table and wraps them:
 * it writes the mouse's angles into the camera just before one. Never register
 * these addresses: that would take the mouse off. */
void gl_func_30874D60(ppu_context* ctx) { replaced(kStepOrient, ctx); }
void gl_func_30874EB0(ppu_context* ctx) { replaced(kWrapYaw, ctx); }
void gl_func_30874EF4(ppu_context* ctx) { replaced(kClampPitch, ctx); }
void gl_func_30878E88(ppu_context* ctx) { replaced(kCombatDistance, ctx); }
void gl_func_30899F98(ppu_context* ctx) { replaced(kRubberBandDistance, ctx); }
void gl_func_3087D548(ppu_context* ctx) { replaced(kCrawlNormal, ctx); }
void gl_func_308732D4(ppu_context* ctx) { replaced(kCameraLoad, ctx); }
void gl_func_30873388(ppu_context* ctx) { replaced(kCameraReset, ctx); }
void gl_func_308750F4(ppu_context* ctx) { replaced(kCamera3rdReset, ctx); }
void gl_func_30879FC0(ppu_context* ctx) { replaced(kLooseReset, ctx); }
void gl_func_3087A634(ppu_context* ctx) { replaced(kTransitionReset, ctx); }
void gl_func_30871F10(ppu_context* ctx) { replaced(kFocusOffset, ctx); }
void gl_func_308FC858(ppu_context* ctx) { replaced(kCrawlFocusOffset, ctx); }
void gl_func_30871860(ppu_context* ctx) { replaced(kReplaceFive, ctx); }
void gl_func_30881F7C(ppu_context* ctx) { replaced(kCrawlDropStart, ctx); }
void gl_func_308FD7B8(ppu_context* ctx) { replaced(kFinisherNo, ctx); }
void gl_func_30871438(ppu_context* ctx) { replaced(kReadStick, ctx); }
void gl_func_30874FD0(ppu_context* ctx) { replaced(kYawTo, ctx); }
void gl_func_3087500C(ppu_context* ctx) { replaced(kPitchTo, ctx); }
void gl_func_30877144(ppu_context* ctx) { replaced(kOrientTo, ctx); }
void gl_func_30877364(ppu_context* ctx) { replaced(kTakeInput, ctx); }
void gl_func_30877908(ppu_context* ctx) { replaced(kSetOrientation, ctx); }
void gl_func_30878130(ppu_context* ctx) { replaced(kTrack, ctx); }
void gl_func_30876854(ppu_context* ctx) { replaced(kFollowYaw, ctx); }
void gl_func_30876A98(ppu_context* ctx) { replaced(kFollowPitch, ctx); }
void gl_func_308764A8(ppu_context* ctx) { replaced(kRoll, ctx); }
void gl_func_30876C5C(ppu_context* ctx) { replaced(kLoadThird, ctx); }
void gl_func_30877C00(ppu_context* ctx) { replaced(kThirdMessage, ctx); }
void gl_func_30878394(ppu_context* ctx) { replaced(kThirdUpdate, ctx); }
void gl_func_30878D90(ppu_context* ctx) { replaced(kCombatMessage, ctx); }
void gl_func_308793D8(ppu_context* ctx) { replaced(kCombatUpdate, ctx); }
void gl_func_3089A144(ppu_context* ctx) { replaced(kRubberBandMessage, ctx); }
void gl_func_3089A1BC(ppu_context* ctx) { replaced(kRubberBandUpdate, ctx); }
void gl_func_3089EB58(ppu_context* ctx) { replaced(kSwingLimits, ctx); }
void gl_func_3089F674(ppu_context* ctx) { replaced(kWebSwingUpdate, ctx); }
void gl_func_308FC568(ppu_context* ctx) { replaced(kSmoothNormal, ctx); }
void gl_func_3087DE98(ppu_context* ctx) { replaced(kCrawlAlign, ctx); }
void gl_func_3087E378(ppu_context* ctx) { replaced(kCrawlStart, ctx); }
void gl_func_3087D2C0(ppu_context* ctx) { replaced(kCrawlPlace, ctx); }
void gl_func_3087DC5C(ppu_context* ctx) { replaced(kCrawlAim, ctx); }
void gl_func_3087E1D0(ppu_context* ctx) { replaced(kCrawlUpdate, ctx); }
void gl_func_3088C6EC(ppu_context* ctx) { replaced(kFocusUpdate, ctx); }
/* Input managers. The port's keyboard reads the tables these fill, and wraps the
 * game's message handler the same way. */
void gl_func_30753DB8(ppu_context* ctx) { replaced(kAddBinding, ctx); }
void gl_func_307550C4(ppu_context* ctx) { replaced(kAddBindingGroup, ctx); }
void gl_func_30753E78(ppu_context* ctx) { replaced(kSetEntryMask, ctx); }
void gl_func_30755830(ppu_context* ctx) { replaced(kClearBindings, ctx); }
void gl_func_30754C40(ppu_context* ctx) { replaced(kButtonText, ctx); }
void gl_func_30754BC0(ppu_context* ctx) { replaced(kReleasePads, ctx); }
void gl_func_30754C0C(ppu_context* ctx) { replaced(kBaseBindingValue, ctx); }
void gl_func_30752760(ppu_context* ctx) { replaced(kMenuButton, ctx); }
void gl_func_30844868(ppu_context* ctx) { replaced(kGameButton, ctx); }
void gl_func_307527A4(ppu_context* ctx) { replaced(kPadHasInput, ctx); }
void gl_func_30751E58(ppu_context* ctx) { replaced(kMainMasks, ctx); }
void gl_func_308433CC(ppu_context* ctx) { replaced(kGameMasks, ctx); }
void gl_func_30844A98(ppu_context* ctx) { replaced(kMapGameplay, ctx); }
void gl_func_30754320(ppu_context* ctx) { replaced(kInputTick, ctx); }
void gl_func_30754CAC(ppu_context* ctx) { replaced(kInputBaseMessage, ctx); }
void gl_func_30753154(ppu_context* ctx) { replaced(kInputMenuMessage, ctx); }
void gl_func_30844414(ppu_context* ctx) { replaced(kInputGameMessage, ctx); }
void gl_func_30753A00(ppu_context* ctx) { replaced(kMenuBindingValue, ctx); }
void gl_func_30844890(ppu_context* ctx) { replaced(kGameBindingValue, ctx); }
/* HealthManager */
void gl_func_3054C280(ppu_context* ctx) { replaced(kHealthInit, ctx); }
void gl_func_3054C528(ppu_context* ctx) { replaced(kHealthHeal, ctx); }
void gl_func_3054C8E0(ppu_context* ctx) { replaced(kHealthUpdate, ctx); }
void gl_func_3054CEB0(ppu_context* ctx) { replaced(kHealthRegenUpgrade, ctx); }
void gl_func_3054D1BC(ppu_context* ctx) { replaced(kHealthEnterState1, ctx); }
void gl_func_3054D210(ppu_context* ctx) { replaced(kHealthSetTotal, ctx); }
void gl_func_3054D5C4(ppu_context* ctx) { replaced(kHealthDamage, ctx); }
/* cheats.mm finds this one in gl_function_table and registers God Mode around
 * it. Never register this address: that would take God Mode off again. */
void gl_func_3054DBE4(ppu_context* ctx) { replaced(kHealthMessage, ctx); }
/* SkillsManager */
void gl_func_308F4EA8(ppu_context* ctx) { replaced(kSkillsLoadRows, ctx); }
void gl_func_308F4FE4(ppu_context* ctx) { replaced(kSkillsStoreRows, ctx); }
void gl_func_308F63E8(ppu_context* ctx) { replaced(kSkillsSyncRecords, ctx); }
void gl_func_308F6C10(ppu_context* ctx) { replaced(kSkillsSetTracked, ctx); }
void gl_func_308F6DC0(ppu_context* ctx) { replaced(kSkillsResetLevel, ctx); }
void gl_func_308F6C74(ppu_context* ctx) { replaced(kSkillsIsTracked, ctx); }
void gl_func_308F6CAC(ppu_context* ctx) { replaced(kSkillsIsTrackedHere, ctx); }
void gl_func_308F62C0(ppu_context* ctx) { replaced(kSkillsIsCharacterUpgrade, ctx); }
void gl_func_308F69C4(ppu_context* ctx) { replaced(kSkillsUpgradeTier, ctx); }
void gl_func_308F73D0(ppu_context* ctx) { replaced(kSkillsSetState, ctx); }
void gl_func_308F869C(ppu_context* ctx) { replaced(kSkillsUpdate, ctx); }
void gl_func_308F7008(ppu_context* ctx) { replaced(kSkillsCommit, ctx); }
void gl_func_308F70C8(ppu_context* ctx) { replaced(kSkillsRevert, ctx); }
void gl_func_308F50D4(ppu_context* ctx) { replaced(kSkillsExport, ctx); }
void gl_func_308F7E1C(ppu_context* ctx) { replaced(kSkillsLoadSave, ctx); }
void gl_func_308F71E0(ppu_context* ctx) { replaced(kSkillsResetAll, ctx); }
void gl_func_30427608(ppu_context* ctx) { replaced(kSkillsAwardVideos, ctx); }
void gl_func_308F5430(ppu_context* ctx) { replaced(kSkillsFormatProgress, ctx); }
void gl_func_308F4E40(ppu_context* ctx) { replaced(kSkillsSendCancelAll, ctx); }
void gl_func_308F5174(ppu_context* ctx) { replaced(kSkillsSendAddProgress, ctx); }
void gl_func_308F5214(ppu_context* ctx) { replaced(kSkillsSendResetProgress, ctx); }
void gl_func_308F5310(ppu_context* ctx) { replaced(kSkillsSendSetState, ctx); }
void gl_func_308F53BC(ppu_context* ctx) { replaced(kSkillsSendEndTimer, ctx); }
void gl_func_308F6AB4(ppu_context* ctx) { replaced(kSkillsSendPauseTimer, ctx); }
void gl_func_308F6B28(ppu_context* ctx) { replaced(kSkillsSendResetTimer, ctx); }
void gl_func_308F6B9C(ppu_context* ctx) { replaced(kSkillsSendCancelTimer, ctx); }
void gl_func_308F6D20(ppu_context* ctx) { replaced(kSkillsSendStartTimer, ctx); }
/* The cheats' send wrapper may complete all challenges in the middle of any send,
 * through this one. */
void gl_func_308F88A4(ppu_context* ctx) { replaced(kSkillsMessage, ctx); }
/* cheats.mm finds these two in gl_function_table. */
void gl_func_308F56A4(ppu_context* ctx) { replaced(kSkillsSendSetUpgrade, ctx); }
void gl_func_308F97E0(ppu_context* ctx) { replaced(kSkillsAwardGallery, ctx); }
/* Checkpoints. */
void gl_func_308BBED0(ppu_context* ctx) { replaced(kStreamingGetCheckpoint, ctx); }
void gl_func_308BC664(ppu_context* ctx) { replaced(kStreamingGetCheckpointOrZero, ctx); }
void gl_func_308BBEF8(ppu_context* ctx) { replaced(kStreamingHasCheckpoint, ctx); }
void gl_func_308BBEB8(ppu_context* ctx) { replaced(kStreamingSetMainControl, ctx); }
void gl_func_308BBF44(ppu_context* ctx) { replaced(kStreamingSetHudFlag, ctx); }
void gl_func_3082FEFC(ppu_context* ctx) { replaced(kStreamingSetLevelInfo, ctx); }
void gl_func_3084C9D4(ppu_context* ctx) { replaced(kStreamingClearStats, ctx); }
void gl_func_3084D188(ppu_context* ctx) { replaced(kStreamingStoreCheckpointStats, ctx); }
void gl_func_3084D8D4(ppu_context* ctx) { replaced(kStreamingStoreBothStats, ctx); }
void gl_func_3084D048(ppu_context* ctx) { replaced(kStreamingRestoreCheckpointStats, ctx); }
void gl_func_3084CE6C(ppu_context* ctx) { replaced(kStreamingRestoreLevelStats, ctx); }
void gl_func_308BCE08(ppu_context* ctx) { replaced(kStreamingCheckpointForArea, ctx); }
void gl_func_308BBFE4(ppu_context* ctx) { replaced(kStreamingUpdateTriggers, ctx); }
void gl_func_308BC1CC(ppu_context* ctx) { replaced(kStreamingRemoveTriggers, ctx); }
void gl_func_308BC29C(ppu_context* ctx) { replaced(kStreamingUpdateRangeObjects, ctx); }
void gl_func_30830D4C(ppu_context* ctx) { replaced(kStreamingSetStart, ctx); }
void gl_func_308BC594(ppu_context* ctx) { replaced(kStreamingRestartLevel, ctx); }
void gl_func_308BC6A4(ppu_context* ctx) { replaced(kStreamingResetCheckpoints, ctx); }
void gl_func_3083428C(ppu_context* ctx) { replaced(kStreamingReloadCheckpoint, ctx); }
void gl_func_308BBCF0(ppu_context* ctx) { replaced(kStreamingSendCheckpointReached, ctx); }
void gl_func_308BBD64(ppu_context* ctx) { replaced(kStreamingBroadcastCheckpoint, ctx); }
/* LevelStreamingManager */
void gl_func_307341E8(ppu_context* ctx) { replaced(kStreamingEnterZone, ctx); }
void gl_func_3073384C(ppu_context* ctx) { replaced(kStreamingStartLoads, ctx); }
void gl_func_307347EC(ppu_context* ctx) { replaced(kStreamingOnPackageLoaded, ctx); }
/* port/testing/level_warp.cpp finds these two in gl_function_table and wraps them. */
void gl_func_307355D4(ppu_context* ctx) { replaced(kStreamingOnMessage, ctx); }
void gl_func_308BC77C(ppu_context* ctx) { replaced(kStreamingSetCheckpoint, ctx); }
/* Fights. cheats.mm wraps 307CF3C8, the Scorpion's hit, and calls what is there: this.
 * It finds 30244B70 by its address, too. */
void gl_func_3050E1B4(ppu_context* ctx) { replaced(kFightApplyModifier, ctx); }
void gl_func_304DAD04(ppu_context* ctx) { replaced(kFightScaleDamage, ctx); }
void gl_func_307CD558(ppu_context* ctx) { replaced(kFightBeginRound, ctx); }
void gl_func_304DAD34(ppu_context* ctx) { replaced(kFightRoundValue, ctx); }
void gl_func_307CCF04(ppu_context* ctx) { replaced(kFightOneShotValue, ctx); }
void gl_func_307CCEC8(ppu_context* ctx) { replaced(kFightPickAttack, ctx); }
void gl_func_3084CAF8(ppu_context* ctx) { replaced(kFightBestRank, ctx); }
void gl_func_3084CAD4(ppu_context* ctx) { replaced(kFightSetComboHandle, ctx); }
void gl_func_3084CD18(ppu_context* ctx) { replaced(kFightClearBlock, ctx); }
void gl_func_3084DAC8(ppu_context* ctx) { replaced(kFightResetStats, ctx); }
void gl_func_3084D350(ppu_context* ctx) { replaced(kFightStoreEssence, ctx); }
void gl_func_30787458(ppu_context* ctx) { replaced(kFightCurrentState, ctx); }
void gl_func_30787450(ppu_context* ctx) { replaced(kFightRequestedState, ctx); }
void gl_func_307874E0(ppu_context* ctx) { replaced(kFightRequestedStateToo, ctx); }
void gl_func_307CF3C8(ppu_context* ctx) { replaced(kFightScorpionOnHit, ctx); }
void gl_func_307CD3F0(ppu_context* ctx) { replaced(kFightCountDamage, ctx); }
void gl_func_304E8268(ppu_context* ctx) { replaced(kFightScorpionBaseOnHit, ctx); }
void gl_func_304DAEE4(ppu_context* ctx) { replaced(kFightSendAround, ctx); }
void gl_func_304679A0(ppu_context* ctx) { replaced(kFightScorerOnMessage, ctx); }
void gl_func_304678B4(ppu_context* ctx) { replaced(kFightFinishSequence, ctx); }
void gl_func_30466F08(ppu_context* ctx) { replaced(kFightPushMove, ctx); }
void gl_func_30466F74(ppu_context* ctx) { replaced(kFightClearSequence, ctx); }
void gl_func_30466FDC(ppu_context* ctx) { replaced(kFightScoreSequence, ctx); }
void gl_func_30467044(ppu_context* ctx) { replaced(kFightResetWeights, ctx); }
void gl_func_30467294(ppu_context* ctx) { replaced(kFightMarkLanded, ctx); }
void gl_func_30463DB0(ppu_context* ctx) { replaced(kFightEndCombo, ctx); }
void gl_func_30464284(ppu_context* ctx) { replaced(kFightRefreshCombo, ctx); }
void gl_func_304651E8(ppu_context* ctx) { replaced(kFightMeterOnMessage, ctx); }
void gl_func_3046455C(ppu_context* ctx) { replaced(kFightIsMoveBlocked, ctx); }
void gl_func_3084CB28(ppu_context* ctx) { replaced(kFightUpdateRank, ctx); }
void gl_func_3084DDCC(ppu_context* ctx) { replaced(kFightLandHit, ctx); }
void gl_func_3084D370(ppu_context* ctx) { replaced(kFightCollectEmblem, ctx); }
void gl_func_306B20C0(ppu_context* ctx) { replaced(kFightDamageMetro, ctx); }
void gl_func_3018C620(ppu_context* ctx) { replaced(kFightIsAttackerAllowed, ctx); }
void gl_func_30244F50(ppu_context* ctx) { replaced(kFightSandOnHit, ctx); }
void gl_func_30244B70(ppu_context* ctx) { replaced(kFightRefreshSand, ctx); }
void gl_func_3024ADD4(ppu_context* ctx) { replaced(kFightHeavySandOnHit, ctx); }
void gl_func_309569F0(ppu_context* ctx) { replaced(kFightHeroOnHit, ctx); }
void gl_func_30207618(ppu_context* ctx) { replaced(kFightWorkerOnHit, ctx); }
void gl_func_304F8364(ppu_context* ctx) { replaced(kFightSurvivorOnHit, ctx); }
void gl_func_307873F4(ppu_context* ctx) { replaced(kFightSetState, ctx); }
void gl_func_307872C4(ppu_context* ctx) { replaced(kFightStateOnMessage, ctx); }
