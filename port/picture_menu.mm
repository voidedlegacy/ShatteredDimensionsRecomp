/* picture_menu.mm -- Picture menu: the game's frame rate, generated in-between frames on or off (Cmd+G), and
 * the picture quality: texture filtering, antialiasing, upscaling, sharpness and the size the game draws at, all
 * while it runs. */
#import <AppKit/AppKit.h>
#include "port_extension.h"
#include <cstdio>
#include <cstdlib>
#include <cstring>
extern "C" { extern volatile int g_rsx_frame_gen_want; int rsx_frame_gen_available(void);
             int rsx_metal_frame_label_visible(void); void rsx_metal_toggle_frame_label(void);
             void port_set_fps(int fps); int port_get_fps(void);
             /* rsx_metal_backend.m; `what` as in kQuality below. Takes effect with the next frame. */
             void rsx_metal_quality_set(int what, int value); int rsx_metal_quality_get(int what);
             int rsx_metal_quality_from_env(int what); int rsx_metal_quality_available(int what); }

static NSString* const kRateKey = @"PortFrameRate";      /* 30, 60, 120, 0 = uncapped */

/* One submenu each, in the backend's order. An item's tag is submenu * 1000 + value. */
struct QualityItem { NSString* title; int value; };
static const struct { NSString* title; NSString* key; int preset; int count; QualityItem items[4]; } kQuality[] = {
    { @"Texture Filtering", @"PortAnisotropy", 16, 4, { {@"Original", 0}, {@"4x Anisotropic", 4}, {@"8x Anisotropic", 8}, {@"16x Anisotropic", 16} } },
    { @"Antialiasing",      @"PortAntialiasing", 2, 3, { {@"Off", 0}, {@"FXAA (Softer)", 1}, {@"SMAA (Sharper)", 2} } },
    { @"Upscaling",         @"PortUpscaling", 1, 2, { {@"Standard", 0}, {@"MetalFX", 1} } },
    { @"Sharpness",         @"PortSharpness", 25, 4, { {@"Off", 0}, {@"Subtle", 25}, {@"Medium", 50}, {@"High", 75} } },
    { @"Internal Resolution", @"PortRenderScale", 100, 3, { {@"Original (720p)", 100}, {@"1.5x (1080p)", 150}, {@"2x (1440p)", 200} } },
};
static const int kQualityCount = sizeof kQuality / sizeof kQuality[0];

@interface PortPictureMenu : NSObject <NSMenuItemValidation>
@end
@implementation PortPictureMenu
- (void)frameLabel:(id)sender { rsx_metal_toggle_frame_label(); }
- (void)smooth:(id)sender { const int old = __atomic_fetch_xor(&g_rsx_frame_gen_want, 1, __ATOMIC_RELAXED); fprintf(stderr, "[frame gen] switched %s\n", !old ? "on" : "off"); }
- (void)rate:(NSMenuItem*)sender {
    port_set_fps((int)sender.tag);
    [NSUserDefaults.standardUserDefaults setInteger:sender.tag forKey:kRateKey];
}
- (void)quality:(NSMenuItem*)sender {
    const int what = (int)(sender.tag / 1000), value = (int)(sender.tag % 1000);
    rsx_metal_quality_set(what, value);
    [NSUserDefaults.standardUserDefaults setInteger:value forKey:kQuality[what].key];
}
- (BOOL)validateMenuItem:(NSMenuItem*)m {
    if (m.action == @selector(frameLabel:)) {
        m.state = rsx_metal_frame_label_visible() ? NSControlStateValueOn : NSControlStateValueOff;
        return YES;
    }
    if (m.action == @selector(quality:)) {
        const int what = (int)(m.tag / 1000), value = (int)(m.tag % 1000);
        m.state = value == rsx_metal_quality_get(what) ? NSControlStateValueOn : NSControlStateValueOff;
        /* A PS3_* variable holds its setting for the whole run; MetalFX may not exist on this Mac. */
        return !rsx_metal_quality_from_env(what) && (!value || rsx_metal_quality_available(what));
    }
    if (m.action == @selector(rate:)) { m.state = m.tag == port_get_fps() ? NSControlStateValueOn : NSControlStateValueOff; return YES; }
    /* Generated frames only fill in at the original 30: at a higher rate every frame shown is the game's own. */
    const bool can = rsx_frame_gen_available() && port_get_fps() == 30;
    m.state = __atomic_load_n(&g_rsx_frame_gen_want, __ATOMIC_RELAXED) && can ? NSControlStateValueOn : NSControlStateValueOff; return can;
}
@end

namespace {
void poll()
{
    static bool done = false;
    /* TEST: a menu script in a headless run: the same menu with no window, no Dock icon and nothing on the screen. */
    static const bool headless_test = [] { const char* h = getenv("PS3RECOMP_METAL_HEADLESS"); return getenv("PORT_MENU_SCRIPT") && h && !strcmp(h, "1"); }();
    if (headless_test) {
        if (!done) { [NSApplication sharedApplication]; [NSApp setActivationPolicy:NSApplicationActivationPolicyProhibited]; }
        CFRunLoopRunInMode(kCFRunLoopDefaultMode, 0, true);
    }
    if (done || !NSApp || (!NSApp.windows.count && !headless_test)) return;
    done = true;
    dispatch_async(dispatch_get_main_queue(), ^{
        static PortPictureMenu* target = [PortPictureMenu new];
        NSMenu* menu = [[NSMenu alloc] initWithTitle:@"Picture"];
        NSMenuItem* head = [menu addItemWithTitle:@"Frame Rate" action:nil keyEquivalent:@""]; head.enabled = NO;
        struct { NSString* title; int fps; } rates[] = { {@"30 (Original)", 30}, {@"60", 60}, {@"120", 120}, {@"Uncapped", 0} };
        for (auto& r : rates) {
            NSMenuItem* it = [menu addItemWithTitle:r.title action:@selector(rate:) keyEquivalent:@""];
            it.target = target; it.tag = r.fps; it.indentationLevel = 1;
        }
        [menu addItem:[NSMenuItem separatorItem]];
        [menu addItemWithTitle:@"Smooth Motion (Generated Frames, at 30 only)" action:@selector(smooth:) keyEquivalent:@"g"].target = target;
        [menu addItem:[NSMenuItem separatorItem]];
        for (int q = 0; q < kQualityCount; q++) {
            NSMenu* sub = [[NSMenu alloc] initWithTitle:kQuality[q].title];
            for (int i = 0; i < kQuality[q].count; i++) {
                NSMenuItem* it = [sub addItemWithTitle:kQuality[q].items[i].title action:@selector(quality:) keyEquivalent:@""];
                it.target = target; it.tag = q * 1000 + kQuality[q].items[i].value;
            }
            [menu addItemWithTitle:kQuality[q].title action:nil keyEquivalent:@""].submenu = sub;
            /* The player's choice, or the preset; the backend ignores it where a PS3_* variable is set. */
            NSUserDefaults* const d = NSUserDefaults.standardUserDefaults;
            int v = kQuality[q].preset;
            if ([d objectForKey:kQuality[q].key]) {
                const int saved = (int)[d integerForKey:kQuality[q].key];
                for (int i = 0; i < kQuality[q].count; i++) if (kQuality[q].items[i].value == saved) v = saved;
            }
            rsx_metal_quality_set(q, v);
        }
        [menu addItem:[NSMenuItem separatorItem]];
        [menu addItemWithTitle:@"Show FPS and Slowest Frame" action:@selector(frameLabel:) keyEquivalent:@""].target = target;
        NSMenuItem* top = [[NSMenuItem alloc] initWithTitle:@"Picture" action:nil keyEquivalent:@""];
        top.submenu = menu; [NSApp.mainMenu addItem:top];
        /* The rate chosen last time; 30 until the player picks another. PORT_FPS (tests) wins. */
        if (!getenv("PORT_FPS") && [NSUserDefaults.standardUserDefaults objectForKey:kRateKey])
            port_set_fps((int)[NSUserDefaults.standardUserDefaults integerForKey:kRateKey]);
        /* TEST: PORT_MENU_SCRIPT="5:2,10:8.3,..." chooses the menu's item with that index (or item 3 of the
         * submenu at 8) at that second, through the menu itself (so a greyed-out item stays unchosen), and logs
         * every item's state. */
        if (const char* e = getenv("PORT_MENU_SCRIPT")) {
            for (const char* q = e; q && *q; q = strchr(q, ',') ? strchr(q, ',') + 1 : nullptr) {
                double at = 0; int idx = 0, subidx = -1; if (sscanf(q, "%lf:%d.%d", &at, &idx, &subidx) < 2) break;
                if (idx < 0 || idx >= menu.numberOfItems) continue;
                dispatch_after(dispatch_time(DISPATCH_TIME_NOW, (int64_t)(at * 1e9)), dispatch_get_main_queue(), ^{
                    NSMenu* const in = subidx >= 0 ? [menu itemAtIndex:idx].submenu : menu;
                    const int i = subidx >= 0 ? subidx : idx;
                    if (!in || i >= in.numberOfItems) return;
                    [in update];
                    const BOOL was = [in itemAtIndex:i].enabled;
                    if (was) [in performActionForItemAtIndex:i];
                    [menu update];
                    fprintf(stderr, "[menu-test] chose %d \"%s\" (%s):", idx, [in itemAtIndex:i].title.UTF8String, was ? "enabled" : "greyed out, not chosen");
                    for (NSMenuItem* it in menu.itemArray) {
                        if (it.submenu) {
                            [it.submenu update];
                            fprintf(stderr, " | %s:", it.title.UTF8String);
                            for (NSMenuItem* k in it.submenu.itemArray) if (k.state == NSControlStateValueOn) fprintf(stderr, " %s%s", k.title.UTF8String, k.enabled ? "" : " (fixed)");
                        } else if (it.action) fprintf(stderr, " [%s%s]%s", it.state == NSControlStateValueOn ? "x" : " ", it.enabled ? "" : " grey", it.title.UTF8String);
                    }
                    fprintf(stderr, " | rate %d smooth %d saved %ld\n", port_get_fps(), __atomic_load_n(&g_rsx_frame_gen_want, __ATOMIC_RELAXED), (long)[NSUserDefaults.standardUserDefaults integerForKey:kRateKey]);
                });
            }
        }
    });
}
const bool registered = [] { PortExtensionCallbacks c{}; c.frame_poll = poll; return port_extension_register(&c) == 0; }();
}
