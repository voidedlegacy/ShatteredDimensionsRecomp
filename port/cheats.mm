/* cheats.mm -- testing cheats: a Cheats menu, number keys and PORT_CHEATS.
 *
 * The recompiled code reaches the engine through tables of guest pointers, and
 * those calls are dispatched by address. Registering a wrapper at an address
 * therefore intercepts it without touching the generated code. Everything the
 * guest must run itself happens inside a wrapper, on the game's own thread;
 * the menu and the keys only set flags. */
#import <AppKit/AppKit.h>
#include "recompiled_gamelogic2/ppu_recomp.h"
#include "port_extension.h"
#include <algorithm>
#include <atomic>
#include <cctype>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <unistd.h>

extern "C" uint8_t* vm_base;
extern "C" bool port_kbm_busy(void);                /* input_map.mm: the Controls window is open */
extern "C" void ppu_register_function(uint64_t addr, void (*fn)(ppu_context*));
extern "C" const func_entry function_table[];      /* EBOOT */
extern "C" const uint64_t function_table_count;

namespace {
/* GameLogic (BLUS30499) */
constexpr uint32_t kMsgApi    = 0x30AA5120;   /* -> engine message functions */
constexpr uint32_t kTimeApi   = 0x30AA5140;   /* -> engine clock functions */
constexpr uint32_t kHealthFn  = 0x3054DBE4;   /* HealthManager message handler */
constexpr uint32_t kUnlockFn  = 0x308F56A4;   /* unlock upgrade (id, quiet) */
constexpr uint32_t kSandFn    = 0x30246A94;   /* SandZombie message handler */
constexpr uint32_t kSandBigFn = 0x3024B270;   /* SandZombieHeavy message handler */
constexpr uint32_t kScorpFn   = 0x307CF3C8;   /* final Scorpion: does this hit count? (object, hit) */
constexpr uint32_t kSandLook  = 0x30244B70;   /* SandZombie: show the wet or dry look */
constexpr uint32_t kGlToc     = 0x30A8C7B0;
constexpr uint32_t kPlayer    = 0x30A2AF54;   /* the hero's object handle */
constexpr uint32_t kEssence     = 0x30AB0424;   /* spider essence to spend */
constexpr uint32_t kCostumes    = 0x30AA6C54;   /* unlocked-costume bits */
constexpr uint32_t kComboSum    = 0x30AAFD24;   /* f32 combo variety sum (HUDLevelRating divides by count) */
constexpr uint32_t kComboCount  = 0x30AAFD28;   /* f32 scored combo move count */
constexpr uint32_t kEmblems     = 0x30AAFCD0;   /* 200-bit (25-byte) collected Spider Emblem bitset */
constexpr uint32_t kEmblemTotal = 0x30AB0474;   /* total Spider Emblems in current level */
constexpr uint32_t kDamage      = 0x3EC;        /* to HealthManager: {u32 amount, u8 died} */
constexpr uint32_t kHit         = 0x43CB755E;   /* to anything hittable: damage at +0x18 */

std::atomic<bool> god{false}, onehit{false}, max_combo{false}, max_emblems{false}, want_upgrades{false};
std::atomic<int> speed{0};                    /* 0 normal, 1 slow, 2 fast */
std::atomic<uint32_t> want_essence{0};
std::atomic<bool> want_costumes{false}, want_all{false};
int trace = 0;

typedef void (*Fn)(ppu_context*);
uint32_t rd(uint32_t a) { return vm_read32(a); }

Fn find(uint32_t a)
{
    for (uint64_t i = 0; i < gl_function_table_count; i++) if (gl_function_table[i].addr == a) return gl_function_table[i].func;
    for (uint64_t i = 0; i < function_table_count; i++) if (function_table[i].addr == a) return function_table[i].func;
    return nullptr;
}

Fn real_send[2], real_sand[2], real_scorp, real_health, real_set, real_get;

/* The scale the game last asked for; it is told this one, never ours. */
std::atomic<double> asked{1.0};
double factor() { const int s = speed; return s == 1 ? 0.4 : s == 2 ? 2.0 : 1.0; }

/* A scratch context below the caller's frame, so a call leaves no trace. */
ppu_context below(const ppu_context* ctx) { ppu_context c = *ctx; c.gpr[1] -= 0x400; return c; }

constexpr uint32_t kSkills = 0x30AB4BB8, kSkillsHandle = 0x30A2B3CC;
constexpr uint32_t kGalleryFn = 0x308F97E0;  /* level index, difficulty */
constexpr uint32_t kChallenges = 180;
static_assert(kChallenges * 0x40 + 0x870 == 0x3570);

void complete_challenges(ppu_context* ctx)
{
    for (uint32_t id = 0; id < kChallenges; ++id) {
        const uint32_t row = kSkills + 0x870 + id * 0x40;
        if (rd(row + 8) == 2) continue;
        // Only counters have a target. Timed rows use -1 as the unused counter limit.
        if (rd(row) == 0) vm_write32(row + 0x34, rd(row + 0x30));
        /* SkillsManager 0x308F9028. State 2 awards rewards, flag 2 updates both
           save records without queuing a separate HUD banner for each challenge. */
        ppu_context c = below(ctx);
        const uint32_t data = (uint32_t)c.gpr[1] + 0x100;
        vm_write32(data, id);
        vm_write32(data + 4, 2);
        vm_write8(data + 8, 2);
        c.gpr[3] = rd(kSkillsHandle); c.gpr[4] = 0; c.gpr[5] = 0x3EF;
        c.gpr[6] = data; c.gpr[7] = 12; c.gpr[8] = 0;
        real_send[0](&c);
    }
}

/* Runs on the game's thread, between two of its own calls. */
void service(ppu_context* ctx)
{
    static bool busy = false;
    if (busy) return;
    busy = true;
    static int applied = 0;
    if (const int s = speed; s != applied && real_set) {
        applied = s;
        ppu_context c = below(ctx);
        c.fpr[1] = (float)(asked * factor());
        real_set(&c);
    }
    if (uint32_t n = want_essence.exchange(0)) vm_write32(kEssence, rd(kEssence) + n);
    if (max_combo) {
        const uint32_t sb = rd(kComboSum), cb = rd(kComboCount);
        float sum = 0.0f, cnt = 0.0f; memcpy(&sum, &sb, 4); memcpy(&cnt, &cb, 4);
        if (!(cnt > 0.0f) || !(sum / cnt >= 10000.0f)) {
            const float hi = 100000.0f, one = 1.0f; uint32_t hb, ob; memcpy(&hb, &hi, 4); memcpy(&ob, &one, 4);
            vm_write32(kComboSum, hb);
            vm_write32(kComboCount, ob);
            if (trace) fprintf(stderr, "[cheat] combo rating set to 100000/1\n");
        }
    }
    if (max_emblems) {
        const uint32_t total = rd(kEmblemTotal);
        if (total > 0) {
            const uint32_t goal = std::min(total, 200u);
            uint32_t have = 0;
            for (uint32_t b = 0; b < 25; b++) have += (uint32_t)__builtin_popcount((unsigned)vm_read8(kEmblems + b));
            const uint32_t before = have;
            /* Fill/trim from the top bits so real low-ID pickups don't push the count past total (e.g. 158/150). */
            for (int i = 199; have < goal && i >= 0; i--) {
                const uint8_t cur = vm_read8(kEmblems + (i >> 3));
                const uint8_t bit = (uint8_t)(1u << (i & 7));
                if (!(cur & bit)) { vm_write8(kEmblems + (i >> 3), cur | bit); have++; }
            }
            for (int i = 199; have > goal && i >= 0; i--) {
                const uint8_t cur = vm_read8(kEmblems + (i >> 3));
                const uint8_t bit = (uint8_t)(1u << (i & 7));
                if (cur & bit) { vm_write8(kEmblems + (i >> 3), cur & (uint8_t)~bit); have--; }
            }
            if (trace && have != before) fprintf(stderr, "[cheat] emblems %u -> %u / %u\n", before, have, total);
        }
    }
    static Fn gallery = find(kGalleryFn);
    static Fn unlock = find(kUnlockFn);
    const bool all = want_all && gallery && unlock && real_send[0] && rd(kSkillsHandle) &&
                     rd(kSkillsHandle) != ~0u && rd(kSkills + 0x4A24) == kChallenges &&
                     want_all.exchange(false);
    if (all) {
        complete_challenges(ctx);
        for (uint32_t level = 0; level < 14; ++level) {
            ppu_context c = below(ctx);
            c.gpr[2] = kGlToc; c.gpr[3] = level; c.gpr[4] = 2; c.gpr[5] = 0;
            gallery(&c);
        }
        /* 0x30427608 awards video IDs 0..18 across the 14 levels and endings. */
        constexpr uint32_t videos = 0x30AA6C24;
        vm_write16(videos, 0xFFFF);
        vm_write8(videos + 2, vm_read8(videos + 2) | 7);
    }
    if (want_costumes.exchange(false) || all) {
        /* the bits CheatsManager and the challenge rewards set, no others */
        vm_write8(kCostumes, vm_read8(kCostumes) | 0xAE);
        vm_write8(kCostumes + 1, vm_read8(kCostumes + 1) | 0x39);
        vm_write8(kCostumes + 2, vm_read8(kCostumes + 2) | 0x0D);
    }
    if (want_upgrades.exchange(false) || all) {
        for (uint32_t id = 1; unlock && id <= 0x6C; id++) {
            ppu_context c = below(ctx);
            c.gpr[2] = kGlToc; c.gpr[3] = id; c.gpr[4] = 1;
            unlock(&c);
        }
    }
    if (all) fprintf(stderr, "[cheat] Web of Destiny %u/%u, essence %u\n",
                     rd(kSkills + 0x4A28), kChallenges, rd(kEssence));
    busy = false;
}

constexpr bool player_attack(uint32_t player, uint32_t attacker)
{
    return player && player != 0xFFFFFFFFu && attacker == player;
}
static_assert(player_attack(0x022B0001, 0x022B0001));
static_assert(!player_attack(0x02610001, 0x06C50002) && !player_attack(~0u, ~0u));

int test_scorp = 0;
void scorp_test(ppu_context* ctx);
uint32_t scorp_me = 0, scorp_handle = 0;     /* tests only */

template <int N> void send_hook(ppu_context* ctx)
{
    const uint32_t to = (uint32_t)ctx->gpr[3], msg = (uint32_t)ctx->gpr[5], data = (uint32_t)ctx->gpr[6];
    if (trace && (msg == kHit || msg == kDamage) && data) {
        fprintf(stderr, "[cheat] send%d to=%08X msg=%08X player=%08X :", N, to, msg, rd(kPlayer));
        for (int i = 0; i < (msg == kHit ? 39 : 2); i++) fprintf(stderr, " %X", rd(data + 4 * i));
        fprintf(stderr, "\n");
    }
    service(ctx);
    if (test_scorp) {
        if (msg == kHit && data && rd(data) == 0x17 && rd(data + 0x44) == to) scorp_handle = to;   /* his ground slam */
        scorp_test(ctx);
    }
    // The hit's attacker handle is at +0x44. Enemies use this same message against civilians.
    if (msg == kHit && data && onehit && to != rd(kPlayer) && player_attack(rd(kPlayer), rd(data + 0x44)))
        vm_write32(data + 0x18, 100000);
    real_send[N](ctx);
}

void health_hook(ppu_context* ctx)
{
    const uint32_t msg = (uint32_t)ctx->gpr[4], data = (uint32_t)ctx->gpr[5];
    if (msg == kDamage && data) {
        if (trace) fprintf(stderr, "[cheat] player damage %u\n", rd(data));
        /* All ones is "kill", sent by a fatal fall: without it he never lands. */
        if (god && rd(data) != 0xFFFFFFFFu) vm_write32(data, 0);
    }
    real_health(ctx);
    if (trace && msg == kDamage) {
        const uint32_t h = 0x30A95F70;
        fprintf(stderr, "[cheat] health:"); for (int i = 0; i < 22; i++) fprintf(stderr, " %X", rd(h + 4 * i)); fprintf(stderr, "\n");
    }
}

/* Sandman's creatures take damage only while wet: a hit on a dry one plays its
 * fall-apart animation and is dropped before its damage is read, however large.
 * With one-hit kills on, a hit wets the creature first, with the fields the
 * game's own water hit sets, and the same hit then takes the normal path. */
template <int BIG> void sand_hook(ppu_context* ctx)
{
    const uint32_t me = (uint32_t)ctx->gpr[3], msg = (uint32_t)ctx->gpr[4], data = (uint32_t)ctx->gpr[5];
    if (msg == kHit && data) {
        const uint32_t kind = rd(data), state = vm_read16(me + 0x18);
        const bool wet = BIG ? vm_read8(me + 0xA38) != 0 : (rd(me + 0xF1C) >> 31) != 0;
        if (trace) fprintf(stderr, "[cheat] sand%s %08X hit kind=%X damage=%u state=%X %s\n", BIG ? " big" : "", me, kind, rd(data + 0x18), state, wet ? "wet" : "dry");
        const bool kill = onehit && rd(data + 0x18) && player_attack(rd(kPlayer), rd(data + 0x44));
        if (kill) vm_write32(data + 0x18, 1000000);   /* some hits count for 5%, and the big one has 14,000 health */
        if (kill && !wet) {
            const float secs = 25.0f; uint32_t bits; memcpy(&bits, &secs, 4);   /* wet for as long as the game's water */
            if (BIG) {
                vm_write32(me + 0xA34, bits);
                vm_write8(me + 0xA38, 1);
                vm_write32(me + 0x550, rd(me + 0x550) | 0x2000);
            } else {
                vm_write32(me + 0xEAC, bits);
                vm_write32(me + 0xF1C, rd(me + 0xF1C) | 0x80000000u);
                static Fn look = find(kSandLook);
                if (look) { ppu_context c = below(ctx); c.gpr[2] = kGlToc; c.gpr[3] = me; look(&c); }
            }
        }
    }
    static struct { uint32_t me, state; } known[32]; static unsigned used = 0;   /* trace only */
    if (trace) {
        unsigned k = 0; while (k < 32 && known[k].me != me) k++;
        const uint32_t st = vm_read16(me + 0x18);
        if (k == 32) { k = used++ % 32; known[k] = { me, 0xFFFFFFFF }; }
        if (known[k].state != st) { fprintf(stderr, "[cheat] sand%s %08X state %X -> %X (msg %08X)\n", BIG ? " big" : "", me, known[k].state, st, msg); known[k].state = st; }
    }
    real_sand[BIG](ctx);
    if (trace && msg == kDamage) fprintf(stderr, "[cheat] sand%s %08X health message, state=%X\n", BIG ? " big" : "", me, vm_read16(me + 0x18));
}

/* The final Scorpion loses his health in three rounds, and the game counts them
 * by the health he has left: half-way through a round he floods the floor, at
 * its end he climbs to the ceiling until an egg hits him. A hit worth all his
 * health skips that count and leaves him at 0 in round one, where every later
 * hit is refused. So a one-hit kill takes him to the next of those steps. */
uint32_t scorp_step(uint32_t me, uint32_t kind)
{
    const uint32_t health = rd(me + 0x564), flags = rd(me + 0x1334), round = rd(me + 0x1298), used = rd(me + 0x12AC);
    const uint32_t full = rd(rd(rd(me + 0x1294)) + 0x14);
    const bool uncounted = rd(me + 0x1290) & 0x80000000u;      /* takes health now, but not towards the round */
    if (!health || kind == 0x26 || (flags & 0x00400000) || (uncounted && health > 1)) return health > 1 ? 1 : 0;   /* 0x26: an egg; 0x400000: he takes no hits now */
    if (!(flags & 0x10000000)) { const uint32_t half = full / 6 + 1; return std::min(half > used ? half - used : 1, round >= 2 ? health : health - 1); }
    if (round >= 2) return health;
    const uint32_t left = (uint32_t)((uint64_t)full * (2 - round) / 3);
    return health > left ? health - left : 1;
}

void scorp_hook(ppu_context* ctx)
{
    const uint32_t me = (uint32_t)ctx->gpr[3], data = (uint32_t)ctx->gpr[4], kind = rd(data);
    static const bool plain = getenv("CHEAT_TEST_OLD") != nullptr;      /* tests only: as it was before */
    if (onehit && !plain && player_attack(rd(kPlayer), rd(data + 0x44))) {
        const uint32_t part = (rd(me + 0x1290) & 0x01000000) ? 1 : std::max(1u, rd(rd(rd(me + 0x528)) + 0xA0));
        vm_write32(data + 0x18, scorp_step(me, kind) * part);
    }
    scorp_me = me;
    const uint32_t before = rd(me + 0x564), damage = rd(data + 0x18);
    real_scorp(ctx);
    if (trace) fprintf(stderr, "[cheat] scorpion hit kind=%X damage=%u health %u -> %u of %u round=%u flags=%08X result=%u\n", kind, damage, before, rd(me + 0x564),
                       rd(rd(rd(me + 0x1294)) + 0x14), rd(me + 0x1298), rd(me + 0x1334), rd(data + 0x5C));
}

/* Tests only (CHEAT_TEST_SCORPION): the test player cannot aim, so the final Scorpion gets one
 * punch after 1.5 s in which he can be hurt, and one egg after 3 s in which he hangs
 * (2: only where an egg is the one way on, not while he floods the floor). */
void scorp_test(ppu_context* ctx)
{
    static bool busy = false; static uint32_t old = ~0u; static double since = 0, said = 0;
    if (busy || !scorp_me || !scorp_handle) return;
    const uint32_t me = scorp_me, flags = rd(me + 0x1334), kind = flags & 0x08000000 ? (test_scorp == 2 && rd(me + 0x570) != 3 ? 0 : 2) : flags & 0x00400000 ? 0 : 1;
    const double now = CFAbsoluteTimeGetCurrent();
    if ((flags ^ old) & 0xFFC00000u || now - said > 3) {
        said = now;
        fprintf(stderr, "[cheat] scorpion flags=%08X next=%u round=%u health=%u\n", flags, rd(me + 0x570), rd(me + 0x1298), rd(me + 0x564));
    }
    if ((flags ^ old) & 0x08400000 || !kind) since = now;
    old = flags;
    if (now - since < (kind == 2 ? 3 : 1.5)) return;
    since = now; busy = true;
    ppu_context c = below(ctx);
    const bool egg = kind == 2;
    const uint32_t hit = (uint32_t)c.gpr[1] + 0x100;
    const uint32_t words[39] = { egg ? 0x26u : 1u, 0xA, 7, 0, egg ? 0x7FFFFFFFu : 1u, 0, egg ? 0x7D0u : 0x1F4u, 0, 0x43EAAB62, 0x420BE7B9, 0x44836995, 0x3F4536F6, 0x80000000, 0x3F233993,
                                 0, 0, 0, rd(kPlayer), ~0u, egg ? 0x1Eu : 0x402u, 0, 0, 0, 0, ~0u, ~0u, ~0u, ~0u, 0x43EAAB62, 0x420BE7B9, 0x44836995, 0x10000, 0, 0, 0, 0x1000000, 0, 0, 0 };
    for (int i = 0; i < 39; i++) vm_write32(hit + 4 * i, words[i]);
    fprintf(stderr, "[cheat] test %s\n", egg ? "egg" : "punch");
    c.gpr[3] = scorp_handle; c.gpr[4] = 0; c.gpr[5] = kHit; c.gpr[6] = hit; c.gpr[7] = 0x9C; c.gpr[8] = 0;
    send_hook<1>(&c);
    busy = false;
}

void set_hook(ppu_context* ctx) { if (trace) fprintf(stderr, "[cheat] scale asked %g x %g\n", ctx->fpr[1], factor()); asked = ctx->fpr[1]; ctx->fpr[1] = (float)(ctx->fpr[1] * factor()); real_set(ctx); }
void get_hook(ppu_context* ctx) { real_get(ctx); ctx->fpr[1] = asked.load(); }

/* The original is stored first: the game may call the wrapper at once. */
void hook(uint32_t api, uint32_t slot, Fn with, Fn& real)
{
    const uint32_t opd = rd(api + slot), addr = opd ? rd(opd) : 0;
    Fn f = addr ? find(addr) : nullptr;
    fprintf(stderr, "[cheat] hook %08X+%02X -> %08X %s\n", api, slot, addr, f ? "ok" : "MISSING");
    if (f) { real = f; std::atomic_thread_fence(std::memory_order_seq_cst); ppu_register_function(addr, with); }
}

/* ---- choosing cheats: any thread ---------------------------------------- */
enum { GOD, ONEHIT, SLOW, FAST, COMBO, EMBLEMS, ESSENCE, COSTUMES, UPGRADES, ALL, COUNT };
struct Item { const char *name, *title; uint16_t key; const char* cap; };
const Item kItems[COUNT] = {                  /* keys the pad layout leaves free */
    { "god",        "God Mode",                                   23, "5" },
    { "onehit",     "One-Hit Kills",                              22, "6" },
    { "slow",       "Slow Motion (0.4x)",                         26, "7" },
    { "fast",       "Fast Forward (2x)",                          28, "8" },
    { "combo",      "Max Combo Rating",                           0xFFFF, "" },
    { "emblems",    "Max Emblems Collected",                      0xFFFF, "" },
    { "essence",    "Add 5,000 Spider Essence",                   25, "9" },
    { "costumes",   "Unlock All Costumes",                        0xFFFF, "" },
    { "upgrades",   "Unlock All Upgrades",                        0xFFFF, "" },
    { "everything", "Complete Web of Destiny & Unlock All Extras", 0xFFFF, "" },
};

bool is_on(int i)
{
    return i == GOD ? god.load() : i == ONEHIT ? onehit.load() : i == SLOW ? speed == 1 :
           i == FAST ? speed == 2 : i == COMBO ? max_combo.load() : i == EMBLEMS ? max_emblems.load() : false;
}

void use(int i)
{
    switch (i) {
    case GOD:      god = !god; break;
    case ONEHIT:   onehit = !onehit; break;
    case SLOW:     speed = speed == 1 ? 0 : 1; break;
    case FAST:     speed = speed == 2 ? 0 : 2; break;
    case COMBO:    max_combo = !max_combo; break;
    case EMBLEMS:  max_emblems = !max_emblems; break;
    case ESSENCE:  want_essence += 5000; break;
    case COSTUMES: want_costumes = true; break;
    case ALL:      want_all = true; break;
    case UPGRADES: want_upgrades = true; break;
    }
    const bool on = i >= ESSENCE || is_on(i);
    fprintf(stderr, "[cheat] %s: %s\n", kItems[i].title, i >= ESSENCE ? "done" : on ? "on" : "off");
    if (NSApp) dispatch_async(dispatch_get_main_queue(), ^{ [[NSSound soundNamed:on ? @"Glass" : @"Pop"] play]; });
}

void use_named(const char* list)              /* "god,onehit" */
{
    for (int i = 0; i < COUNT; i++) {
        const char* at = strstr(list, kItems[i].name);
        const size_t n = strlen(kItems[i].name);
        if (at && (at == list || !isalpha((unsigned char)at[-1])) && !isalpha((unsigned char)at[n])) use(i);
    }
}
}  // namespace

@interface PortCheatMenu : NSObject <NSMenuItemValidation>
@end
@implementation PortCheatMenu
- (void)pick:(NSMenuItem*)m { use((int)m.tag); }
- (BOOL)validateMenuItem:(NSMenuItem*)m { m.state = is_on((int)m.tag) ? NSControlStateValueOn : NSControlStateValueOff; return YES; }
@end

namespace {
void add_menu()
{
    static PortCheatMenu* target = [PortCheatMenu new];
    NSMenu* menu = [[NSMenu alloc] initWithTitle:@"Cheats"];
    for (int i = 0; i < COUNT; i++) {
        if (i == SLOW || i == COMBO || i == ESSENCE) [menu addItem:NSMenuItem.separatorItem];
        NSString* t = *kItems[i].cap ? [NSString stringWithFormat:@"%s   [%s]", kItems[i].title, kItems[i].cap] : @(kItems[i].title);
        NSMenuItem* m = [menu addItemWithTitle:t action:@selector(pick:) keyEquivalent:@""];
        m.target = target; m.tag = i;
    }
    NSMenuItem* top = [[NSMenuItem alloc] initWithTitle:@"Cheats" action:nil keyEquivalent:@""];
    top.submenu = menu;
    [NSApp.mainMenu addItem:top];
}

void poll()                                   /* the host frame clock's thread */
{
    static bool hooked = false, menu = false;
    static uint32_t n = 0;
    static const char* file = getenv("CHEAT_FILE");
    if (!hooked && rd(kMsgApi) && rd(kTimeApi) && rd(rd(kMsgApi)) && rd(rd(kTimeApi) + 0x38)) {
        hooked = true;
        real_health = find(kHealthFn);
        if (real_health) ppu_register_function(kHealthFn, health_hook);
        if ((real_sand[0] = find(kSandFn))) ppu_register_function(kSandFn, sand_hook<0>);
        if ((real_sand[1] = find(kSandBigFn))) ppu_register_function(kSandBigFn, sand_hook<1>);
        if ((real_scorp = find(kScorpFn))) ppu_register_function(kScorpFn, scorp_hook);
        if (const char* e = getenv("CHEAT_TEST_SCORPION")) test_scorp = atoi(e);
        hook(rd(kMsgApi), 0x00, send_hook<0>, real_send[0]);
        hook(rd(kMsgApi), 0x28, send_hook<1>, real_send[1]);
        hook(rd(kTimeApi), 0x38, set_hook, real_set);
        hook(rd(kTimeApi), 0x3C, get_hook, real_get);
    }
    if (n++ % 8) return;
    if (!menu && NSApp && NSApp.windows.count) {
        menu = true;
        dispatch_async(dispatch_get_main_queue(), ^{ add_menu(); });
    }
    if (NSApp && NSApp.active && !getenv("PS3RECOMP_METAL_HEADLESS")) {
        static bool was[COUNT];
        const bool mod = CGEventSourceFlagsState(kCGEventSourceStateCombinedSessionState) & (kCGEventFlagMaskCommand | kCGEventFlagMaskControl | kCGEventFlagMaskAlternate);
        for (int i = 0; i < COUNT; i++) {
            if (kItems[i].key == 0xFFFF) continue;
            const bool down = CGEventSourceKeyState(kCGEventSourceStateCombinedSessionState, kItems[i].key);
            if (down && !was[i] && !mod && !port_kbm_busy()) use(i);
            was[i] = down;
        }
    }
    if (file) if (FILE* f = fopen(file, "r+")) {
        char b[128] = {}; if (fread(b, 1, sizeof b - 1, f)) { use_named(b);
            ftruncate(fileno(f), 0); }
        fclose(f);
    }
}

void start(const char*)
{
    trace = getenv("CHEAT_TRACE") != nullptr;
    if (const char* e = getenv("PORT_CHEATS")) use_named(e);
}

const bool registered = [] {
    PortExtensionCallbacks c{}; c.start = start; c.frame_poll = poll;
    return port_extension_register(&c) == 0;
}();
}  // namespace
