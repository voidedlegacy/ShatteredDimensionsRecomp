/* platform_apple.mm -- macOS behind shattered_platform.h: folders, input and
 * menus. The window belongs to the Metal backend and the sound to the runtime.
 *
 * Nothing uses this file yet. app_setup.mm, input_map.mm, picture_menu.mm and
 * cheats.mm do the same work for the app of today, and this file shares no
 * symbol and no class name with them. Needs -fobjc-arc.
 *
 * Call shattered_apple_* on the main thread, input() after [NSApplication
 * sharedApplication]. Without an application, as in a test, everything answers
 * and nothing appears. */
#import <AppKit/AppKit.h>
#import <ApplicationServices/ApplicationServices.h>
#import <Carbon/Carbon.h>
#include "shattered_platform.h"
#include <atomic>
#include <cstdlib>
#include <cstring>
#include <mutex>
#include <string>

extern "C" {
/* The tables stay valid until the program ends. */
const shattered_paths_vtable*   shattered_apple_paths(void);
const shattered_input_vtable*   shattered_apple_input(void);
const shattered_overlay_vtable* shattered_apple_overlay(void);
/* picked: the player chose this menu item. open_controls: show the controls; if
 * NULL, controls.json opens in the player's editor. Both on the main thread. */
void shattered_apple_set_handlers(void* ctx, void (*picked)(void* ctx, uint32_t id),
                                  void (*open_controls)(void* ctx));
}

namespace {
struct Handlers {
    void* ctx = nullptr;
    void (*picked)(void*, uint32_t) = nullptr;
    void (*open_controls)(void*) = nullptr;
};
Handlers g_handlers;
}

@interface ShatteredPlatformMenuTarget : NSObject
- (void)pick:(NSMenuItem*)item;
@end
@implementation ShatteredPlatformMenuTarget
- (void)pick:(NSMenuItem*)item
{
    if (g_handlers.picked) g_handlers.picked(g_handlers.ctx, static_cast<uint32_t>(item.tag));
}
@end

namespace {

/* The rule for texts of shattered_platform.h. */
size_t put(NSString* text, char* buf, size_t cap)
{
    const char* utf8 = text.UTF8String;
    const size_t n = utf8 ? std::strlen(utf8) : 0;
    if (buf && n < cap) std::memcpy(buf, utf8 ? utf8 : "", n + 1);
    return n;
}

/* One set of rules for C and Rust: StandardPaths in platform.rs. */
NSString* standard_path(uint32_t which)
{
    std::string text(shattered_standard_path(which, nullptr, 0), '\0');
    if (text.empty()) return @"";
    shattered_standard_path(which, &text[0], text.size() + 1);
    return [NSString stringWithUTF8String:text.c_str()] ?: @"";
}

/* ---- folders ---------------------------------------------------------------- */

NSString* const kDiscFolder = @"PS3_GAME";

/* The same test as find_game in platform.rs: `folder` or its PS3_GAME. */
NSString* find_game(NSString* folder)
{
    if (!folder.length) return nil;
    NSFileManager* fm = NSFileManager.defaultManager;
    for (NSString* dir in @[folder, [folder stringByAppendingPathComponent:kDiscFolder]]) {
        NSString* file = [dir stringByAppendingPathComponent:@"PARAM.SFO"].stringByResolvingSymlinksInPath;
        NSDictionary* about = [fm attributesOfItemAtPath:file error:nil];
        if (![about.fileType isEqualToString:NSFileTypeRegular] || about.fileSize > (1u << 20)) continue;
        NSData* sfo = [NSData dataWithContentsOfFile:file];
        NSData* title = [@"BLUS30499" dataUsingEncoding:NSASCIIStringEncoding];
        if (sfo && [sfo rangeOfData:title options:0 range:NSMakeRange(0, sfo.length)].location != NSNotFound &&
            [fm fileExistsAtPath:[dir stringByAppendingPathComponent:@"USRDIR/Data"]]) return dir;
    }
    return nil;
}

NSString* game_link(void) { return [standard_path(SHATTERED_PATH_SAVES) stringByAppendingPathComponent:kDiscFolder]; }

/* SHATTERED_GAME_DIR as on the other systems, then the app's link, then the
 * folder that a private build names in its Info.plist. */
size_t apple_game_dir(void*, char* buf, size_t cap)
{
    @autoreleasepool {
        const char* e = std::getenv("SHATTERED_GAME_DIR");
        NSString* found = find_game(e ? [NSString stringWithUTF8String:e] : nil);
        if (!found) found = find_game(game_link());
        if (!found) {
            id named = [NSBundle.mainBundle objectForInfoDictionaryKey:@"PortGameFolder"];
            if ([named isKindOfClass:NSString.class]) found = find_game(named);
        }
        return put(found, buf, cap);
    }
}

/* The app finds the game through a link in its own folder. Only a link is ever
 * replaced, never a folder. */
void remember_game(NSString* found)
{
    NSFileManager* fm = NSFileManager.defaultManager;
    NSString* link = game_link();
    if (!link.isAbsolutePath) return;
    [fm createDirectoryAtPath:link.stringByDeletingLastPathComponent withIntermediateDirectories:YES attributes:nil error:nil];
    if ([[fm attributesOfItemAtPath:link error:nil].fileType isEqualToString:NSFileTypeSymbolicLink]) [fm removeItemAtPath:link error:nil];
    NSError* error = nil;
    if (![fm createSymbolicLinkAtPath:link withDestinationPath:found error:&error])
        NSLog(@"[apple] the game folder was not saved: %@", error.localizedDescription);
}

size_t apple_pick_game_dir(void*, char* buf, size_t cap)
{
    if (!NSApp || !NSThread.isMainThread) return put(nil, buf, cap);
    @autoreleasepool {
        for (;;) {
            NSOpenPanel* panel = [NSOpenPanel openPanel];
            panel.canChooseDirectories = YES;
            panel.canChooseFiles = NO;
            panel.message = @"Choose the PS3_GAME folder of your Spider-Man: Shattered Dimensions disc (BLUS30499).";
            panel.prompt = @"Use This Folder";
            [NSApp activateIgnoringOtherApps:YES];
            if ([panel runModal] != NSModalResponseOK) return put(nil, buf, cap);
            if (NSString* found = find_game(panel.URL.path)) { remember_game(found); return put(found, buf, cap); }
            NSAlert* alert = [NSAlert new];
            alert.messageText = @"That folder doesn't hold the game";
            alert.informativeText = @"It needs a PARAM.SFO for BLUS30499 and a USRDIR/Data folder.";
            [alert runModal];
        }
    }
}

size_t apple_resources(void*, char* buf, size_t cap) { return shattered_standard_path(SHATTERED_PATH_RESOURCES, buf, cap); }
size_t apple_saves(void*, char* buf, size_t cap) { return shattered_standard_path(SHATTERED_PATH_SAVES, buf, cap); }
size_t apple_cache(void*, char* buf, size_t cap) { return shattered_standard_path(SHATTERED_PATH_CACHE, buf, cap); }
/* A folder of its own. The app of today writes its two logs beside it, as
 * SHATTERED_PATH_LOG_FILE and SHATTERED_PATH_PREVIOUS_LOG_FILE say. */
size_t apple_logs(void*, char* buf, size_t cap)
{
    @autoreleasepool {
        NSString* logs = standard_path(SHATTERED_PATH_LOGS);
        return put(logs.length ? [logs stringByAppendingPathComponent:@"Shattered Dimensions"] : nil, buf, cap);
    }
}

/* ---- input -------------------------------------------------------------------- */

constexpr unsigned kUsages = 0xE8;       /* the end of page 7 */

std::atomic<bool> g_active{false};       /* the app is in front */
std::atomic<bool> g_captured{false};     /* wanted by the game */
bool              g_pointer_held = false;       /* main thread: what the system was told */
std::mutex        g_motion_mutex;
double            g_motion_x = 0, g_motion_y = 0;
std::mutex        g_name_mutex;
std::string       g_names[kUsages];

/* CGEventSource knows the keyboard of the whole system. What is typed into other
 * apps is none of the game's business. */
int apple_key_down(void*, uint16_t usage)
{
    if (!g_active.load(std::memory_order_relaxed)) return 0;
    const uint16_t code = shattered_key_usb_to_mac(usage);
    return code != 0xFFFF && CGEventSourceKeyState(kCGEventSourceStateCombinedSessionState, code);
}

int apple_button_down(void*, uint8_t button)
{
    if (button > 4 || !g_active.load(std::memory_order_relaxed)) return 0;
    return CGEventSourceButtonState(kCGEventSourceStateCombinedSessionState, static_cast<CGMouseButton>(button));
}

/* Whoever asks first gets the motion and nobody gets it twice. */
void apple_take_mouse_delta(void*, float* dx, float* dy)
{
    std::lock_guard<std::mutex> lock(g_motion_mutex);
    *dx = static_cast<float>(g_motion_x);
    *dy = static_cast<float>(g_motion_y);
    g_motion_x = g_motion_y = 0;
}

void apply_pointer(void)                 /* main thread */
{
    const bool hold = g_captured.load() && g_active.load();
    if (hold == g_pointer_held) return;
    g_pointer_held = hold;
    CGAssociateMouseAndMouseCursorPosition(!hold);
    if (hold) [NSCursor hide]; else [NSCursor unhide];
    std::lock_guard<std::mutex> lock(g_motion_mutex);
    g_motion_x = g_motion_y = 0;
}

void apple_set_pointer_captured(void*, int on)
{
    g_captured = on != 0;
    if (!NSApp) return;
    if (NSThread.isMainThread) apply_pointer();
    else dispatch_async(dispatch_get_main_queue(), ^{ apply_pointer(); });
}

/* The character on the key in the user's own layout, "" for a key without one. */
NSString* layout_name(const UCKeyboardLayout* layout, uint16_t code)
{
    UInt32 dead = 0;
    UniChar chars[8] = {};
    UniCharCount count = 0;
    if (UCKeyTranslate(layout, code, kUCKeyActionDisplay, 0, LMGetKbdType(), kUCKeyTranslateNoDeadKeysBit, &dead, 8, &count, chars) != noErr) return @"";
    NSMutableCharacterSet* unseen = [NSMutableCharacterSet whitespaceAndNewlineCharacterSet];
    [unseen formUnionWithCharacterSet:NSCharacterSet.controlCharacterSet];
    NSString* text = [[NSString stringWithCharacters:chars length:count] stringByTrimmingCharactersInSet:unseen];
    /* Function and arrow keys come as private characters. */
    if (text.length && [text characterAtIndex:0] >= 0xF700 && [text characterAtIndex:0] <= 0xF8FF) return @"";
    return [text uppercaseStringWithLocale:NSLocale.currentLocale];
}

/* macOS ends an app that asks for the layout off the main thread, so the names
 * are kept, and read again when the layout changes. */
void refresh_names(void)
{
    std::string names[kUsages];
    if (TISInputSourceRef source = TISCopyCurrentKeyboardLayoutInputSource()) {
        CFDataRef data = static_cast<CFDataRef>(TISGetInputSourceProperty(source, kTISPropertyUnicodeKeyLayoutData));
        const UCKeyboardLayout* layout = data ? reinterpret_cast<const UCKeyboardLayout*>(CFDataGetBytePtr(data)) : nullptr;
        for (unsigned usage = 4; layout && usage < kUsages; usage++) {
            /* A keypad 7 and the 7 above the letters have the same character. */
            if (usage >= 0x53 && usage <= 0x63) continue;
            const uint16_t code = shattered_key_usb_to_mac(static_cast<uint16_t>(usage));
            if (code != 0xFFFF) names[usage] = layout_name(layout, code).UTF8String ?: "";
        }
        CFRelease(source);
    }
    std::lock_guard<std::mutex> lock(g_name_mutex);
    std::swap(g_names, names);
}

/* Empty for Space, the arrows and other keys without a character: the caller
 * then takes the common name of the usage, as CInput::key_name does. */
size_t apple_key_name(void*, uint16_t usage, char* buf, size_t cap)
{
    std::lock_guard<std::mutex> lock(g_name_mutex);
    const std::string& name = usage < kUsages ? g_names[usage] : g_names[0];
    if (buf && name.size() < cap) std::memcpy(buf, name.c_str(), name.size() + 1);
    return name.size();
}

void start_input(void)                   /* main thread, once */
{
    refresh_names();
    [NSDistributedNotificationCenter.defaultCenter
        addObserverForName:(__bridge NSString*)kTISNotifySelectedKeyboardInputSourceChanged object:nil
                     queue:NSOperationQueue.mainQueue usingBlock:^(NSNotification*) { refresh_names(); }];
    if (!NSApp) return;
    g_active = NSApp.active;
    NSNotificationCenter* center = NSNotificationCenter.defaultCenter;
    [center addObserverForName:NSApplicationDidBecomeActiveNotification object:nil queue:nil
                    usingBlock:^(NSNotification*) { g_active = true; apply_pointer(); }];
    [center addObserverForName:NSApplicationDidResignActiveNotification object:nil queue:nil
                    usingBlock:^(NSNotification*) { g_active = false; apply_pointer(); }];
    const NSEventMask moves = NSEventMaskMouseMoved | NSEventMaskLeftMouseDragged | NSEventMaskRightMouseDragged | NSEventMaskOtherMouseDragged;
    [NSEvent addLocalMonitorForEventsMatchingMask:moves handler:^NSEvent*(NSEvent* event) {
        if (g_pointer_held) {
            std::lock_guard<std::mutex> lock(g_motion_mutex);
            g_motion_x += event.deltaX;
            g_motion_y += event.deltaY;
        }
        return event;
    }];
}

/* ---- menus --------------------------------------------------------------------- */

/* Our entries of the menu bar by title. Other files' menus are not touched. */
NSMutableDictionary<NSString*, NSMenuItem*>* our_menus(void)
{
    static NSMutableDictionary<NSString*, NSMenuItem*>* menus = [NSMutableDictionary new];
    return menus;
}

NSString* key_equivalent(uint16_t usage)
{
    std::lock_guard<std::mutex> lock(g_name_mutex);
    if (!usage || usage >= kUsages) return @"";
    NSString* name = [NSString stringWithUTF8String:g_names[usage].c_str()];
    return name.length == 1 ? name.lowercaseString : @"";
}

void apple_set_items(void*, const shattered_menu_item* items, size_t count)
{
    if (!NSApp) return;
    @autoreleasepool {
        static ShatteredPlatformMenuTarget* target = [ShatteredPlatformMenuTarget new];
        if (!NSApp.mainMenu) NSApp.mainMenu = [NSMenu new];
        NSMutableDictionary<NSString*, NSMenuItem*>* menus = our_menus();
        for (NSMenuItem* top in menus.allValues) [top.submenu removeAllItems];
        bool indent = false;
        for (size_t n = 0; n < count; n++) {
            const shattered_menu_item& i = items[n];
            NSString* title = [NSString stringWithUTF8String:i.menu ?: ""] ?: @"";
            NSString* label = [NSString stringWithUTF8String:i.label ?: ""] ?: @"";
            NSMenuItem* top = menus[title];
            if (!top) {
                top = [[NSMenuItem alloc] initWithTitle:title action:nil keyEquivalent:@""];
                top.submenu = [[NSMenu alloc] initWithTitle:title];
                top.submenu.autoenablesItems = NO;
                [NSApp.mainMenu addItem:top];
                menus[title] = top;
            }
            if (!top.submenu.numberOfItems) indent = false;
            if (i.kind == SHATTERED_ITEM_SEPARATOR) { [top.submenu addItem:[NSMenuItem separatorItem]]; indent = false; continue; }
            const bool active = i.kind >= SHATTERED_ITEM_ACTION;
            NSMenuItem* item = [top.submenu addItemWithTitle:label action:active ? @selector(pick:) : nil keyEquivalent:key_equivalent(i.shortcut)];
            item.enabled = active && i.enabled;
            item.indentationLevel = active && indent;
            if (!active) { indent = true; continue; }        /* a heading */
            item.target = target;
            item.tag = i.id;
            item.state = i.checked ? NSControlStateValueOn : NSControlStateValueOff;
        }
        for (NSString* title in menus.allKeys) {
            if (menus[title].submenu.numberOfItems) continue;
            if (menus[title].menu) [menus[title].menu removeItem:menus[title]];
            [menus removeObjectForKey:title];
        }
    }
}

void apple_open_controls(void*)
{
    if (g_handlers.open_controls) { g_handlers.open_controls(g_handlers.ctx); return; }
    if (!NSApp) return;
    @autoreleasepool {
        NSString* path = standard_path(SHATTERED_PATH_CONTROLS_FILE);
        if ([NSFileManager.defaultManager fileExistsAtPath:path]) [NSWorkspace.sharedWorkspace openURL:[NSURL fileURLWithPath:path]];
    }
}

void apple_play_cue(void*, int on)
{
    if (NSApp) [[NSSound soundNamed:on ? @"Glass" : @"Pop"] play];
}

const shattered_paths_vtable   kPaths   = {sizeof kPaths, nullptr, apple_game_dir, apple_pick_game_dir, apple_resources, apple_saves, apple_cache, apple_logs};
const shattered_input_vtable   kInput   = {sizeof kInput, nullptr, apple_key_down, apple_button_down, apple_take_mouse_delta, apple_set_pointer_captured, apple_key_name};
const shattered_overlay_vtable kOverlay = {sizeof kOverlay, nullptr, apple_set_items, apple_open_controls, apple_play_cue};

}  // namespace

const shattered_paths_vtable* shattered_apple_paths(void) { return &kPaths; }
const shattered_overlay_vtable* shattered_apple_overlay(void) { return &kOverlay; }
const shattered_input_vtable* shattered_apple_input(void)
{
    static bool started = false;
    if (!started && NSThread.isMainThread) { started = true; @autoreleasepool { start_input(); } }
    return &kInput;
}

void shattered_apple_set_handlers(void* ctx, void (*picked)(void*, uint32_t), void (*controls)(void*))
{
    g_handlers.ctx = ctx;
    g_handlers.picked = picked;
    g_handlers.open_controls = controls;
}
