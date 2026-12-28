/* cheats.mm -- the Cheats menu and its number keys on the Mac. The cheats
 * themselves are in cheats.cpp. */
#import <AppKit/AppKit.h>
#include "cheats.h"
#include "port_extension.h"
#include <cstdlib>

extern "C" bool port_kbm_busy(void);                /* input_map.mm: the Controls window is open */

using namespace port_cheats;

void port_cheats::host_cue(bool on)
{
    if (NSApp) dispatch_async(dispatch_get_main_queue(), ^{ [[NSSound soundNamed:on ? @"Glass" : @"Pop"] play]; });
}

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
    static bool menu = false;
    static uint32_t n = 0;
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
}

const bool registered = [] {
    PortExtensionCallbacks c{}; c.frame_poll = poll;
    return port_extension_register(&c) == 0;
}();
}  // namespace
